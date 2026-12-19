//! Bloques (hunks) del diff de un archivo cambiado, de la base al disco del worktree.
//! Solo lectura: no escribe en el repo, en el índice ni en el worktree. Sin contenido de
//! archivos en logs ni en errores.
//!
//! Un diff unificado se compone de una cabecera del archivo (`diff --git`, `---`, `+++`)
//! y uno o más bloques. Cada bloque abre con `@@ -a,b +c,d @@ fn`: `a,b` = línea inicial
//! y cantidad de líneas en la versión vieja, `c,d` lo mismo en la nueva, y `fn` = texto
//! de contexto que git saca de una línea anterior (suele ser el nombre de la función).
//! Sin `,n` el conteo es 1. Siguen las líneas del bloque: ` ` contexto, `-` borrada,
//! `+` agregada y `\` ("No newline at end of file").

use super::changes::{ChangesError, Located, MAX_TEXT, Status, gather, git_out, locate};
use super::versions::{Version, base_version, current_version, valid_rel};
use serde::Serialize;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Tope de bloques por archivo.
const MAX_HUNKS: usize = 500;

/// Un bloque con su texto crudo. Lo reutiliza T6.3b para armar el parche a revertir.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RawHunk {
    pub id: String,
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    /// Texto tras el segundo `@@` (vacío si no hay).
    pub section: String,
    /// Del `@@` inicial a la última línea del bloque, con sus fines de línea.
    pub text: Vec<u8>,
}

/// Diff de un archivo partido: `header` (de `diff --git` a `+++`) y sus bloques.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RawDiff {
    pub header: Vec<u8>,
    pub hunks: Vec<RawHunk>,
}

/// Lo que ve el front de cada bloque.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HunkInfo {
    pub id: String,
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    #[serde(rename = "fn")]
    pub section: Option<String>,
}

/// Respuesta de `changes_hunks`. `whole`: el archivo es un solo bloque (todo o nada) y
/// `hunks` va vacía.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileHunks {
    pub whole: bool,
    pub hunks: Vec<HunkInfo>,
}

/// `-a,b` o `+a,b` (sin `,b` vale 1).
fn range(s: &str, sign: char) -> Option<(u32, u32)> {
    let s = s.strip_prefix(sign)?;
    match s.split_once(',') {
        Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
        None => Some((s.parse().ok()?, 1)),
    }
}

/// `@@ -a,b +c,d @@ fn` a `(a, b, c, d, fn)`.
fn parse_header(line: &[u8]) -> Option<(u32, u32, u32, u32, String)> {
    let line = String::from_utf8_lossy(line);
    let rest = line.trim_end_matches(['\r', '\n']).strip_prefix("@@ ")?;
    let (nums, section) = rest.split_once(" @@")?;
    let (old, new) = nums.split_once(' ')?;
    let (os, ol) = range(old, '-')?;
    let (ns, nl) = range(new, '+')?;
    Some((os, ol, ns, nl, section.trim().to_string()))
}

/// Parte la salida de `git diff` de UN archivo. `None` = el archivo es de un solo bloque:
/// la cabecera dice archivo nuevo, borrado o binario, o la salida trae otro `diff --git`
/// (cambio de tipo: archivo común a enlace o submódulo, git emite borrado + creación).
///
/// El `id` es el hash de la ruta, de `old_start` (la coordenada de la base: no cambia al
/// revertir otro bloque ni cuando se edita en otra parte; los `new_*` sí cambian y no
/// entran) y de las líneas del bloque, más el ordinal entre bloques con el mismo hash en
/// este archivo, como respaldo. Nunca depende solo de la posición.
pub(super) fn parse_diff(file: &str, out: &[u8]) -> Result<Option<RawDiff>, ChangesError> {
    let mut header = Vec::new();
    let mut hunks: Vec<RawHunk> = Vec::new();
    let mut seen: HashMap<u64, u32> = HashMap::new();
    let mut hasher: Option<DefaultHasher> = None;
    let mut diffs = 0;
    for line in out.split_inclusive(|b| *b == b'\n') {
        if line.starts_with(b"diff ") {
            diffs += 1;
            if diffs > 1 {
                return Ok(None);
            }
        }
        if line.starts_with(b"@@ ") {
            if hunks.len() >= MAX_HUNKS {
                return Err(ChangesError::TooLarge);
            }
            close(&mut hunks, &mut seen, hasher.take());
            let (old_start, old_lines, new_start, new_lines, section) =
                parse_header(line).ok_or(ChangesError::GitError)?;
            let mut h = DefaultHasher::new();
            file.hash(&mut h);
            old_start.hash(&mut h);
            hasher = Some(h);
            hunks.push(RawHunk {
                id: String::new(),
                old_start,
                old_lines,
                new_start,
                new_lines,
                section,
                text: line.to_vec(),
            });
        } else if let Some(last) = hunks.last_mut() {
            // Dentro de un bloque toda línea es contexto, `+`, `-` o `\`.
            if !matches!(line.first(), Some(b' ' | b'+' | b'-' | b'\\')) {
                return Err(ChangesError::GitError);
            }
            last.text.extend_from_slice(line);
            if let Some(h) = hasher.as_mut() {
                line.hash(h);
            }
        } else {
            if [
                &b"new file mode"[..],
                b"deleted file mode",
                b"Binary files",
                b"GIT binary patch",
            ]
            .iter()
            .any(|p| line.starts_with(p))
            {
                return Ok(None);
            }
            header.extend_from_slice(line);
        }
    }
    close(&mut hunks, &mut seen, hasher);
    Ok(Some(RawDiff { header, hunks }))
}

/// Cierra el hash del último bloque abierto y le pone su id.
fn close(hunks: &mut [RawHunk], seen: &mut HashMap<u64, u32>, h: Option<DefaultHasher>) {
    if let (Some(h), Some(last)) = (h, hunks.last_mut()) {
        let hash = h.finish();
        let n = seen.entry(hash).or_insert(0);
        last.id = format!("{hash:016x}-{n}");
        *n += 1;
    }
}

/// Diff del archivo contra la base. `--literal-pathspecs`: `[`, `?` y `*` del nombre no
/// son comodines. Prefijos fijos para no depender de `diff.noprefix` del usuario.
fn diff_of(loc: &Located, file: &str, max_bytes: u64) -> Result<Vec<u8>, ChangesError> {
    let out = git_out(
        &loc.worktree,
        &[
            "--literal-pathspecs",
            "-c",
            "diff.suppressBlankEmpty=false",
            "diff",
            "-U3",
            "--inter-hunk-context=0",
            "--diff-algorithm=myers",
            "--indent-heuristic",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--no-color",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            &loc.base,
            "--",
            file,
        ],
    )?;
    if out.len() as u64 > max_bytes {
        return Err(ChangesError::TooLarge);
    }
    Ok(out)
}

/// Bloques de `file`, con el tope de bytes como parámetro para poder probarlo. `None` si
/// el archivo es de un solo bloque: nuevo, sin seguimiento, borrado, binario o sin
/// bloques de texto (solo cambió el modo). Mismo orden de chequeos que `file_versions`.
pub(super) fn file_diff(
    path: &str,
    slug: &str,
    file: &str,
    max_bytes: u64,
) -> Result<Option<RawDiff>, ChangesError> {
    if !valid_rel(file) {
        return Err(ChangesError::File);
    }
    let loc = locate(path, slug)?;
    let all = gather(&loc)?;
    let Some((info, untracked)) = all.get(file) else {
        return Err(ChangesError::File);
    };
    if *untracked || info.binary || info.status != Status::Modified {
        return Ok(None);
    }
    // Antes de correr `git diff`: un lado de más de 1 MB no se carga en memoria.
    for v in [base_version(&loc, file)?, current_version(&loc, file)?] {
        if v == Version::TooLarge {
            return Err(ChangesError::TooLarge);
        }
    }
    let diff = parse_diff(file, &diff_of(&loc, file, max_bytes)?)?;
    Ok(diff.filter(|d| !d.hunks.is_empty()))
}

fn hunks_of(path: &str, slug: &str, file: &str, max_bytes: u64) -> Result<FileHunks, ChangesError> {
    Ok(match file_diff(path, slug, file, max_bytes)? {
        None => FileHunks {
            whole: true,
            hunks: Vec::new(),
        },
        Some(d) => FileHunks {
            whole: false,
            hunks: d
                .hunks
                .into_iter()
                .map(|h| HunkInfo {
                    id: h.id,
                    old_start: h.old_start,
                    old_lines: h.old_lines,
                    new_start: h.new_start,
                    new_lines: h.new_lines,
                    section: Some(h.section).filter(|s| !s.is_empty()),
                })
                .collect(),
        },
    })
}

/// Bloques de `file` (ruta relativa de las que devuelve `changes_list`).
#[tauri::command]
pub async fn changes_hunks(
    path: String,
    slug: String,
    file: String,
) -> Result<FileHunks, ChangesError> {
    tauri::async_runtime::spawn_blocking(move || hunks_of(&path, &slug, &file, MAX_TEXT))
        .await
        .map_err(|_| ChangesError::GitError)?
}

#[cfg(test)]
mod tests {
    use super::super::changes::tests::{commit_all, g, put, setup, setup_with};
    use super::*;
    use crate::projects::testutil::TempDir;
    use serde_json::json;
    use std::path::Path;

    fn hunks(r: &Path, file: &str) -> Result<FileHunks, ChangesError> {
        hunks_of(r.to_str().unwrap(), "tarea", file, MAX_TEXT)
    }

    fn raw(r: &Path, file: &str) -> RawDiff {
        file_diff(r.to_str().unwrap(), "tarea", file, MAX_TEXT)
            .unwrap()
            .unwrap()
    }

    /// `n` líneas `l1..ln`; las de `cambios` se reemplazan por su texto.
    fn lines(n: u32, cambios: &[(u32, &str)]) -> Vec<u8> {
        (1..=n)
            .map(|i| match cambios.iter().find(|(l, _)| *l == i) {
                Some((_, t)) => format!("{t}\n"),
                None => format!("l{i}\n"),
            })
            .collect::<String>()
            .into_bytes()
    }

    #[test]
    fn dos_bloques_con_rangos_y_fn() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, "big.txt", &lines(40, &[(1, "fn uno() {")]));
            commit_all(r, "big");
        });
        put(
            &wt,
            "big.txt",
            &lines(40, &[(1, "fn uno() {"), (5, "CINCO"), (30, "TREINTA")]),
        );
        let h = hunks(&r, "big.txt").unwrap();
        assert!(!h.whole);
        assert_eq!(h.hunks.len(), 2);
        let (a, b) = (&h.hunks[0], &h.hunks[1]);
        assert_eq!(
            (a.old_start, a.old_lines, a.new_start, a.new_lines),
            (2, 7, 2, 7)
        );
        assert_eq!(a.section.as_deref(), Some("fn uno() {"));
        assert_eq!(
            (b.old_start, b.old_lines, b.new_start, b.new_lines),
            (27, 7, 27, 7)
        );
        assert_ne!(a.id, b.id);
    }

    #[test]
    fn fn_con_texto_de_contexto() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, "c.txt", b"fn uno() {\n1\n2\n3\n4\n5\n6\n7\n8\n");
            commit_all(r, "c");
        });
        put(&wt, "c.txt", b"fn uno() {\n1\n2\n3\n4\n5\n6\n7\nOCHO\n");
        let h = hunks(&r, "c.txt").unwrap();
        assert_eq!(h.hunks[0].section.as_deref(), Some("fn uno() {"));
    }

    #[test]
    fn ids_estables_entre_llamadas() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, "big.txt", &lines(40, &[]));
            commit_all(r, "big");
        });
        put(&wt, "big.txt", &lines(40, &[(5, "A"), (30, "B")]));
        assert_eq!(hunks(&r, "big.txt").unwrap(), hunks(&r, "big.txt").unwrap());
    }

    #[test]
    fn id_sobrevive_a_que_se_corran_las_lineas() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, "big.txt", &lines(40, &[]));
            commit_all(r, "big");
        });
        // El primer bloque agrega 3 líneas: los `new_*` del segundo van corridos.
        put(
            &wt,
            "big.txt",
            &lines(40, &[(5, "A\nA2\nA3\nA4"), (30, "B")]),
        );
        let antes = hunks(&r, "big.txt").unwrap().hunks;
        assert_eq!(antes.len(), 2);
        // Se quita el primer bloque (revertido): el segundo cambia de `new_start`, no de id.
        put(&wt, "big.txt", &lines(40, &[(30, "B")]));
        let despues = hunks(&r, "big.txt").unwrap().hunks;
        assert_eq!(despues.len(), 1);
        assert_ne!(antes[1].new_start, despues[0].new_start);
        assert_eq!(despues[0].id, antes[1].id);
    }

    #[test]
    fn identicos_conservan_su_id_al_revertir_el_primero() {
        let t = TempDir::new();
        let base = "a\nb\nc\nd\nx\ne\nf\ng\nh\n".repeat(3);
        let (r, wt) = setup_with(&t, |r| {
            put(r, "rep.txt", base.as_bytes());
            commit_all(r, "rep");
        });
        let todo = base.replace('x', "Y");
        put(&wt, "rep.txt", todo.as_bytes());
        let antes = hunks(&r, "rep.txt").unwrap().hunks;
        // Revierte a mano el primero: queda "x" en la primera repetición.
        put(&wt, "rep.txt", todo.replacen('Y', "x", 1).as_bytes());
        let despues = hunks(&r, "rep.txt").unwrap().hunks;
        assert_eq!(despues.len(), 2);
        assert_eq!(despues[0].id, antes[1].id);
        assert_eq!(despues[1].id, antes[2].id);
    }

    #[test]
    fn bloques_identicos_tienen_ids_distintos() {
        let t = TempDir::new();
        let base = "a\nb\nc\nd\nx\ne\nf\ng\nh\n".repeat(3);
        let (r, wt) = setup_with(&t, |r| {
            put(r, "rep.txt", base.as_bytes());
            commit_all(r, "rep");
        });
        // Mismo cambio y mismo contexto, tres veces.
        put(&wt, "rep.txt", base.replace('x', "Y").as_bytes());
        let h = hunks(&r, "rep.txt").unwrap().hunks;
        assert_eq!(h.len(), 3);
        let ids: std::collections::HashSet<_> = h.iter().map(|x| x.id.clone()).collect();
        assert_eq!(ids.len(), 3);
        // El `old_start` ya los distingue; el ordinal es solo respaldo.
        assert!(h.iter().all(|x| x.id.ends_with("-0")));
        // Mismo texto y mismo `old_start` (salida sintética): lo distingue el ordinal.
        let igual = "@@ -1 +1 @@
-a
+b
"
        .repeat(2);
        let d = parse_diff("f", igual.as_bytes()).unwrap().unwrap();
        assert!(d.hunks[0].id.ends_with("-0") && d.hunks[1].id.ends_with("-1"));
        assert_eq!(d.hunks[0].id[..16], d.hunks[1].id[..16]);
    }

    #[test]
    fn nuevo_sin_seguimiento_borrado_y_binario_son_un_bloque() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, "img.bin", b"a\0b");
            commit_all(r, "bin");
        });
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "nuevo");
        put(&wt, "suelto.txt", b"s\n");
        std::fs::remove_file(wt.join("borrar.txt")).unwrap();
        put(&wt, "img.bin", b"a\0c");
        for f in ["nuevo.txt", "suelto.txt", "borrar.txt", "img.bin"] {
            let h = hunks(&r, f).unwrap();
            assert_eq!((h.whole, h.hunks.len()), (true, 0), "{f}");
        }
    }

    #[test]
    fn solo_cambia_el_modo_es_un_bloque() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        g(&wt, &["update-index", "--chmod=+x", "mod.txt"]);
        g(&wt, &["commit", "-q", "-m", "modo"]);
        let h = hunks(&r, "mod.txt").unwrap();
        assert_eq!((h.whole, h.hunks.len()), (true, 0));
    }

    #[test]
    fn nombres_con_corchetes_no_son_comodines() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, "a[1].txt", b"1\n2\n3\n");
            put(r, "a1.txt", b"1\n2\n3\n");
            commit_all(r, "n");
        });
        put(&wt, "a[1].txt", b"1\nDOS\n3\n");
        put(&wt, "a1.txt", b"1\nOTRO\n3\n");
        // Con glob, `a[1].txt` también habría traído a `a1.txt`.
        let d = raw(&r, "a[1].txt");
        assert_eq!(d.hunks.len(), 1);
        assert!(!String::from_utf8_lossy(&d.hunks[0].text).contains("OTRO"));
        // `?` no es un nombre válido en Windows: se rechaza antes de llegar a git.
        assert_eq!(hunks(&r, "a?.txt"), Err(ChangesError::File));
    }

    #[test]
    fn texto_crudo_y_cabecera_para_t63b() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mod.txt", b"1\nDOS\n3\n");
        let d = raw(&r, "mod.txt");
        let head = String::from_utf8(d.header).unwrap();
        assert!(head.starts_with("diff --git a/mod.txt b/mod.txt"));
        assert!(head.ends_with("+++ b/mod.txt\n"));
        assert_eq!(
            String::from_utf8(d.hunks[0].text.clone()).unwrap(),
            "@@ -1,3 +1,3 @@\n 1\n-2\n+DOS\n 3\n"
        );
    }

    #[test]
    fn crlf_se_conserva_en_el_texto() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            g(r, &["config", "core.autocrlf", "false"]);
            put(r, "w.txt", b"1\r\n2\r\n");
            commit_all(r, "w");
        });
        put(&wt, "w.txt", b"1\r\nDOS\r\n");
        assert!(raw(&r, "w.txt").hunks[0].text.ends_with(b"+DOS\r\n"));
    }

    #[test]
    fn ruta_invalida_o_fuera_de_la_lista() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        for f in [
            "",
            "../x",
            "a\\b",
            "x.txt/",
            "con",
            "a.txt",
            "no-existe.txt",
        ] {
            assert_eq!(hunks(&r, f), Err(ChangesError::File), "{f:?}");
        }
    }

    #[test]
    fn proyecto_o_slug_que_la_app_no_creo() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        let p = r.to_str().unwrap();
        assert_eq!(
            hunks_of(p, "con", "a.txt", MAX_TEXT),
            Err(ChangesError::Slug)
        );
        assert_eq!(
            hunks_of(p, "otra", "a.txt", MAX_TEXT),
            Err(ChangesError::NoWorktree)
        );
        assert!(matches!(
            hunks_of("relativa", "tarea", "a.txt", MAX_TEXT),
            Err(ChangesError::Project { .. })
        ));
    }

    #[test]
    fn topes_de_bytes_y_de_bloques() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, "big.txt", &lines(1200, &[]));
            commit_all(r, "big");
        });
        let cambios: Vec<(u32, &str)> = (0..120).map(|i| (i * 10 + 5, "X")).collect();
        put(&wt, "big.txt", &lines(1200, &cambios));
        assert_eq!(hunks(&r, "big.txt").unwrap().hunks.len(), 120);
        assert_eq!(
            hunks_of(r.to_str().unwrap(), "tarea", "big.txt", 100),
            Err(ChangesError::TooLarge)
        );
        let sobra = "@@ -1 +1 @@\n-a\n+b\n".repeat(MAX_HUNKS + 1);
        assert_eq!(
            parse_diff("f", sobra.as_bytes()),
            Err(ChangesError::TooLarge)
        );
        let justo = "@@ -1 +1 @@\n-a\n+b\n".repeat(MAX_HUNKS);
        let d = parse_diff("f", justo.as_bytes()).unwrap().unwrap();
        assert_eq!(d.hunks.len(), MAX_HUNKS);
    }

    #[test]
    fn cabecera_de_bloque() {
        for malo in ["@@ -x +1 @@\n", "@@ -1,2 @@\n", "@@ -1,2 +3,4\n"] {
            assert_eq!(
                parse_diff("f", malo.as_bytes()),
                Err(ChangesError::GitError),
                "{malo}"
            );
        }
        let d = parse_diff("f", b"@@ -3 +4,0 @@ fn x()\n-a\n")
            .unwrap()
            .unwrap();
        let h = &d.hunks[0];
        assert_eq!(
            (h.old_start, h.old_lines, h.new_start, h.new_lines),
            (3, 1, 4, 0)
        );
        assert_eq!(h.section, "fn x()");
    }

    #[test]
    fn dos_diff_git_o_cabecera_de_archivo_nuevo_son_un_bloque() {
        let dos = b"diff --git a/f b/f\ndeleted file mode 120000\n--- a/f\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\ndiff --git a/f b/f\nnew file mode 160000\n--- /dev/null\n+++ b/f\n@@ -0,0 +1 @@\n+Subproject commit abc\n";
        assert_eq!(parse_diff("f", dos), Ok(None));
        let bin = b"diff --git a/f b/f\nindex 1..2 100644\nBinary files a/f and b/f differ\n";
        assert_eq!(parse_diff("f", bin), Ok(None));
        let nuevo = b"diff --git a/f b/f\nnew file mode 100644\n@@ -0,0 +1 @@\n+x\n";
        assert_eq!(parse_diff("f", nuevo), Ok(None));
    }

    #[test]
    fn linea_invalida_dentro_de_un_bloque_es_error() {
        let malo = b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\nxyz\n+b\n";
        assert_eq!(parse_diff("f", malo), Err(ChangesError::GitError));
        let vacia = b"@@ -1,2 +1,2 @@\n-a\n\n+b\n";
        assert_eq!(parse_diff("f", vacia), Err(ChangesError::GitError));
    }

    #[test]
    fn archivo_de_mas_de_1_mb_es_too_large_sin_correr_diff() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mod.txt", &vec![b'a'; MAX_TEXT as usize + 1]);
        assert_eq!(hunks(&r, "mod.txt"), Err(ChangesError::TooLarge));
    }

    #[test]
    fn la_config_de_diff_del_repo_no_cambia_los_bloques() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, "big.txt", &lines(40, &[]));
            commit_all(r, "big");
        });
        // Dos cambios a 8 líneas: con -U3 son dos bloques; `interHunkContext=10` los uniría.
        put(&wt, "big.txt", &lines(40, &[(10, "A"), (18, "B")]));
        let sin = hunks(&r, "big.txt").unwrap();
        assert_eq!(sin.hunks.len(), 2);
        g(&r, &["config", "diff.interHunkContext", "10"]);
        g(&r, &["config", "diff.algorithm", "histogram"]);
        g(&r, &["config", "diff.suppressBlankEmpty", "true"]);
        assert_eq!(hunks(&r, "big.txt").unwrap(), sin);
    }

    #[test]
    fn json_exacto() {
        let info = |id: &str, section: Option<&str>| HunkInfo {
            id: id.into(),
            old_start: 1,
            old_lines: 2,
            new_start: 3,
            new_lines: 4,
            section: section.map(Into::into),
        };
        let v = FileHunks {
            whole: false,
            hunks: vec![info("ab-0", Some("fn x()")), info("ab-1", None)],
        };
        assert_eq!(
            serde_json::to_value(&v).unwrap(),
            json!({"whole": false, "hunks": [
                {"id": "ab-0", "old_start": 1, "old_lines": 2, "new_start": 3, "new_lines": 4, "fn": "fn x()"},
                {"id": "ab-1", "old_start": 1, "old_lines": 2, "new_start": 3, "new_lines": 4, "fn": null}
            ]})
        );
        assert_eq!(
            serde_json::to_value(ChangesError::TooLarge).unwrap(),
            json!({"kind": "too_large"})
        );
    }
}
