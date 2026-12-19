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

use super::actions::{ProjectLocks, check_empty_hooks, safe_path, with_project, write_git_in};
use super::changes::{
    ChangedFile, ChangesError, Located, MAX_TEXT, Status, gather, git_out, locate,
};
use super::versions::{Version, base_version, current_version, valid_rel};
use crate::hooks::HooksState;
use crate::projects::data_dir;
use serde::Serialize;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::Arc;
use tauri::{AppHandle, State};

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

/// Diff de un archivo ya ubicado y validado (`info` y `untracked` salen de `gather`).
/// `None` si el archivo es de un solo bloque: nuevo, sin seguimiento, borrado, binario o
/// sin bloques de texto (solo cambió el modo).
fn diff_for(
    loc: &Located,
    file: &str,
    info: &ChangedFile,
    untracked: bool,
    max_bytes: u64,
) -> Result<Option<RawDiff>, ChangesError> {
    if untracked || info.binary || info.status != Status::Modified {
        return Ok(None);
    }
    // Antes de correr `git diff`: un lado de más de 1 MB no se carga en memoria.
    for v in [base_version(loc, file)?, current_version(loc, file)?] {
        if v == Version::TooLarge {
            return Err(ChangesError::TooLarge);
        }
    }
    let diff = parse_diff(file, &diff_of(loc, file, max_bytes)?)?;
    Ok(diff.filter(|d| !d.hunks.is_empty()))
}

/// Bloques de `file`, con el tope de bytes como parámetro para poder probarlo. Mismo
/// orden de chequeos que `file_versions`.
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
    diff_for(&loc, file, info, *untracked, max_bytes)
}

/// Parche de UN bloque: solo `diff --git`, `---` y `+++` de la cabecera (sin `old mode`,
/// `new mode` ni `index`: así `apply` toca el contenido y deja el modo como está) más el
/// texto crudo del bloque, byte a byte.
fn patch_of(diff: &RawDiff, hunk: &RawHunk) -> Vec<u8> {
    let mut patch = Vec::new();
    for line in diff.header.split_inclusive(|b| *b == b'\n') {
        if [&b"diff --git "[..], b"--- ", b"+++ "]
            .iter()
            .any(|p| line.starts_with(p))
        {
            patch.extend_from_slice(line);
        }
    }
    patch.extend_from_slice(&hunk.text);
    patch
}

/// Revierte en el worktree el bloque `hunk_id` de `file`: `git apply -R` de un parche con
/// ese solo bloque. Mismo orden de chequeos que `reject_file`. Un archivo de un solo
/// bloque (nuevo, sin seguimiento, borrado, binario o solo de modo) no tiene bloques que
/// rechazar: es `Hunk` y no se toca nada (para esos el front usa `changes_reject`; si
/// se delegara acá, un id repetido por un doble clic revertiría también el modo). Si el
/// id no está, o el parche ya no encaja (`--check`), también es `Hunk`. Solo el worktree: sin `--index` ni
/// `--cached`; el índice no cambia y "Aplicar" lo vuelve a armar.
pub(super) fn reject_hunk(
    busy: &dyn Fn(&Path) -> bool,
    hooks: &Path,
    path: &str,
    slug: &str,
    file: &str,
    hunk_id: &str,
) -> Result<(), ChangesError> {
    if !valid_rel(file) {
        return Err(ChangesError::File);
    }
    let loc = locate(path, slug)?;
    if busy(&loc.worktree) {
        return Err(ChangesError::Busy);
    }
    let all = gather(&loc)?;
    let Some((info, untracked)) = all.get(file) else {
        return Err(ChangesError::File);
    };
    safe_path(&loc.worktree, file)?;
    check_empty_hooks(hooks)?;
    let Some(diff) = diff_for(&loc, file, info, *untracked, MAX_TEXT)? else {
        return Err(ChangesError::Hunk);
    };
    let hunk = diff
        .hunks
        .iter()
        .find(|h| h.id == hunk_id)
        .ok_or(ChangesError::Hunk)?;
    let patch = patch_of(&diff, hunk);
    let apply = |extra: &[&str]| {
        // `apply.ignoreWhitespace` de la config local aflojaría el `--check`.
        let mut args = vec![
            "-c",
            "apply.ignoreWhitespace=no",
            "apply",
            "-R",
            "--whitespace=nowarn",
        ];
        args.extend_from_slice(extra);
        args.push("-");
        write_git_in(&loc.worktree, hooks, &args, Some(&patch))
    };
    apply(&["--check"]).map_err(|e| match e {
        ChangesError::GitError => ChangesError::Hunk,
        e => e,
    })?;
    apply(&[])
}

/// Rechaza un bloque de la tarea (sin confirmación, como `changes_reject`). Solo con la
/// tarea terminada; una acción a la vez por proyecto.
#[tauri::command]
pub async fn changes_reject_hunk(
    app: AppHandle,
    hooks: State<'_, HooksState>,
    locks: State<'_, Arc<ProjectLocks>>,
    path: String,
    slug: String,
    file: String,
    hunk_id: String,
) -> Result<(), ChangesError> {
    let hooks_dir = data_dir(&app)?.join("empty-hooks");
    let live = hooks.0.clone();
    let locks = locks.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let busy = |dir: &Path| live.as_ref().is_some_and(|h| h.worktree_busy(dir));
        // El diff se lee dentro del lock: sin ventana entre leer y aplicar.
        with_project(&locks, &path, || {
            reject_hunk(&busy, &hooks_dir, &path, &slug, &file, &hunk_id)
        })
    })
    .await
    .map_err(|_| ChangesError::GitError)?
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
    use std::path::{Path, PathBuf};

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
        assert_eq!(
            hunks_of(r.to_str().unwrap(), "tarea", "mod.txt", u64::MAX),
            Err(ChangesError::TooLarge)
        );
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

    // ---- changes_reject_hunk ----

    fn rej(t: &TempDir, r: &Path, file: &str, id: &str) -> Result<(), ChangesError> {
        let hooks = t.path().join("hooks-vacios");
        reject_hunk(&|_| false, &hooks, r.to_str().unwrap(), "tarea", file, id)
    }

    fn ids(r: &Path, file: &str) -> Vec<String> {
        hunks(r, file)
            .unwrap()
            .hunks
            .into_iter()
            .map(|h| h.id)
            .collect()
    }

    /// Repo con `big.txt` de 40 líneas commiteado y worktree.
    fn con_big(t: &TempDir) -> (PathBuf, PathBuf) {
        setup_with(t, |r| {
            g(r, &["config", "core.autocrlf", "false"]);
            put(r, "big.txt", &lines(40, &[]));
            commit_all(r, "big");
        })
    }

    #[test]
    fn rechazar_el_segundo_de_tres_deja_los_otros_intactos() {
        let t = TempDir::new();
        let (r, wt) = con_big(&t);
        put(
            &wt,
            "big.txt",
            &lines(40, &[(4, "A"), (20, "B"), (36, "C")]),
        );
        let antes = ids(&r, "big.txt");
        assert_eq!(antes.len(), 3);
        rej(&t, &r, "big.txt", &antes[1]).unwrap();
        assert_eq!(
            std::fs::read(wt.join("big.txt")).unwrap(),
            lines(40, &[(4, "A"), (36, "C")])
        );
        let despues = ids(&r, "big.txt");
        assert_eq!(despues, vec![antes[0].clone(), antes[2].clone()]);
    }

    #[test]
    fn id_inexistente_es_hunk_y_no_toca_nada() {
        let t = TempDir::new();
        let (r, wt) = con_big(&t);
        let cambiado = lines(40, &[(4, "A"), (36, "C")]);
        put(&wt, "big.txt", &cambiado);
        for id in ["", "no-existe", "0000000000000000-0"] {
            assert_eq!(rej(&t, &r, "big.txt", id), Err(ChangesError::Hunk), "{id}");
        }
        assert_eq!(std::fs::read(wt.join("big.txt")).unwrap(), cambiado);
        // Un id de otro archivo tampoco vale.
        put(&wt, "mod.txt", b"1\nDOS\n3\n");
        let otro = ids(&r, "mod.txt").remove(0);
        assert_eq!(rej(&t, &r, "big.txt", &otro), Err(ChangesError::Hunk));
    }

    #[test]
    fn tarea_viva_no_toca_nada() {
        let t = TempDir::new();
        let (r, wt) = con_big(&t);
        let cambiado = lines(40, &[(4, "A")]);
        put(&wt, "big.txt", &cambiado);
        let id = ids(&r, "big.txt").remove(0);
        let hooks = t.path().join("hooks-vacios");
        let res = reject_hunk(
            &|_| true,
            &hooks,
            r.to_str().unwrap(),
            "tarea",
            "big.txt",
            &id,
        );
        assert_eq!(res, Err(ChangesError::Busy));
        assert_eq!(std::fs::read(wt.join("big.txt")).unwrap(), cambiado);
    }

    #[test]
    fn proyecto_ocupado() {
        let t = TempDir::new();
        let (r, wt) = con_big(&t);
        put(&wt, "big.txt", &lines(40, &[(4, "A")]));
        let id = ids(&r, "big.txt").remove(0);
        let l = Arc::new(ProjectLocks::default());
        let p = r.to_str().unwrap();
        let common = crate::projects::git_common_dir(&r).unwrap();
        let _g = l.try_acquire(common.to_str().unwrap()).unwrap();
        let hooks = t.path().join("hooks-vacios");
        let res = with_project(&l, p, || {
            reject_hunk(&|_| false, &hooks, p, "tarea", "big.txt", &id)
        });
        assert_eq!(res, Err(ChangesError::ProjectBusy));
        assert_eq!(
            std::fs::read(wt.join("big.txt")).unwrap(),
            lines(40, &[(4, "A")])
        );
    }

    #[test]
    fn archivo_de_un_solo_bloque_no_se_toca() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        g(&wt, &["config", "core.autocrlf", "false"]);
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "nuevo");
        put(&wt, "suelto.txt", b"s\n");
        std::fs::remove_file(wt.join("borrar.txt")).unwrap();
        let indice = git_out(&wt, &["ls-files", "-s"]).unwrap();
        for f in ["nuevo.txt", "suelto.txt", "borrar.txt"] {
            for id in ["cualquiera", ""] {
                assert_eq!(rej(&t, &r, f, id), Err(ChangesError::Hunk), "{f}");
            }
        }
        assert_eq!(std::fs::read(wt.join("nuevo.txt")).unwrap(), b"n\n");
        assert_eq!(std::fs::read(wt.join("suelto.txt")).unwrap(), b"s\n");
        assert!(!wt.join("borrar.txt").exists());
        assert_eq!(git_out(&wt, &["ls-files", "-s"]).unwrap(), indice);
    }

    #[test]
    fn chmod_mas_bloque_repetir_el_id_no_toca_el_modo() {
        let t = TempDir::new();
        let (r, wt) = con_big(&t);
        g(&wt, &["update-index", "--chmod=+x", "big.txt"]);
        g(&wt, &["commit", "-q", "-m", "modo"]);
        put(&wt, "big.txt", &lines(40, &[(4, "A")]));
        let id = ids(&r, "big.txt").remove(0);
        rej(&t, &r, "big.txt", &id).unwrap();
        // Ahora solo difiere el modo: es de un solo bloque. El mismo id (doble clic) no
        // revierte nada, ni el modo ni el índice.
        let indice = git_out(&wt, &["ls-files", "-s", "big.txt"]).unwrap();
        assert!(String::from_utf8_lossy(&indice).starts_with("100755"));
        assert_eq!(rej(&t, &r, "big.txt", &id), Err(ChangesError::Hunk));
        assert_eq!(
            git_out(&wt, &["ls-files", "-s", "big.txt"]).unwrap(),
            indice
        );
        assert_eq!(std::fs::read(wt.join("big.txt")).unwrap(), lines(40, &[]));
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        let d = git_out(&wt, &["diff", "--summary", &loc.base]).unwrap();
        assert!(String::from_utf8_lossy(&d).contains("mode change 100644 => 100755"));
    }

    #[test]
    fn el_parche_lleva_solo_la_cabecera_minima() {
        let diff = RawDiff {
            header: b"diff --git a/f b/f\nold mode 100644\nnew mode 100755\nindex 1..2\n--- a/f\n+++ b/f\n".to_vec(),
            hunks: Vec::new(),
        };
        let hunk = RawHunk {
            id: "x-0".into(),
            old_start: 1,
            old_lines: 1,
            new_start: 1,
            new_lines: 1,
            section: String::new(),
            text: b"@@ -1 +1 @@\r\n-a\r\n+b\r\n".to_vec(),
        };
        assert_eq!(
            patch_of(&diff, &hunk),
            b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\r\n-a\r\n+b\r\n".to_vec()
        );
    }

    #[test]
    fn la_config_de_apply_no_cambia_el_resultado() {
        // El parche sale del propio disco, así que no se puede fabricar de forma
        // determinista un bloque que difiera solo en espacios (haría falta una carrera
        // entre leer el diff y aplicar). Se prueba que la config local de `apply` no
        // altera el caso feliz con líneas llenas de espacios y tabulaciones.
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            g(r, &["config", "core.autocrlf", "false"]);
            put(r, "ws.txt", &lines(40, &[(4, "  a \t b  ")]));
            commit_all(r, "ws");
        });
        g(&wt, &["config", "apply.ignoreWhitespace", "change"]);
        g(&wt, &["config", "apply.whitespace", "error"]);
        let cambiado = lines(40, &[(4, "  a   b"), (36, "x \t")]);
        put(&wt, "ws.txt", &cambiado);
        let h = ids(&r, "ws.txt");
        assert_eq!(h.len(), 2);
        rej(&t, &r, "ws.txt", &h[0]).unwrap();
        assert_eq!(
            std::fs::read(wt.join("ws.txt")).unwrap(),
            lines(40, &[(4, "  a \t b  "), (36, "x \t")])
        );
    }

    #[test]
    fn ruta_fuera_de_la_lista_o_slug_ajeno() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        for f in ["", "../x", "a.txt", "no-existe.txt", "con"] {
            assert_eq!(rej(&t, &r, f, "x"), Err(ChangesError::File), "{f:?}");
        }
        let hooks = t.path().join("hooks-vacios");
        let p = r.to_str().unwrap();
        let go = |slug| reject_hunk(&|_| false, &hooks, p, slug, "a.txt", "x");
        assert_eq!(go("con"), Err(ChangesError::Slug));
        assert_eq!(go("otra"), Err(ChangesError::NoWorktree));
    }

    #[test]
    fn cambio_de_modo_mas_contenido_revierte_solo_el_contenido() {
        let t = TempDir::new();
        let (r, wt) = con_big(&t);
        // Commit en la rama con el bit ejecutable: contra la base hay cambio de modo.
        g(&wt, &["update-index", "--chmod=+x", "big.txt"]);
        g(&wt, &["commit", "-q", "-m", "modo"]);
        put(&wt, "big.txt", &lines(40, &[(4, "A")]));
        let id = ids(&r, "big.txt").remove(0);
        rej(&t, &r, "big.txt", &id).unwrap();
        assert_eq!(std::fs::read(wt.join("big.txt")).unwrap(), lines(40, &[]));
        // El modo sigue siendo 100755 en la rama y el diff contra la base lo sigue viendo.
        let ls = git_out(&wt, &["ls-files", "-s", "big.txt"]).unwrap();
        assert!(String::from_utf8_lossy(&ls).starts_with("100755"));
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        let d = git_out(&wt, &["diff", "--summary", &loc.base]).unwrap();
        assert!(String::from_utf8_lossy(&d).contains("mode change 100644 => 100755"));
    }

    fn crlf(n: u32, cambios: &[(u32, &str)]) -> Vec<u8> {
        String::from_utf8(lines(n, cambios))
            .unwrap()
            .replace('\n', "\r\n")
            .into_bytes()
    }

    #[test]
    fn crlf_con_autocrlf_true_y_false() {
        for autocrlf in ["true", "false"] {
            let t = TempDir::new();
            let (r, wt) = setup_with(&t, |r| {
                g(r, &["config", "core.autocrlf", autocrlf]);
                put(r, "w.txt", &crlf(40, &[]));
                commit_all(r, "w");
            });
            put(&wt, "w.txt", &crlf(40, &[(4, "A"), (36, "C")]));
            let h = ids(&r, "w.txt");
            assert_eq!(h.len(), 2, "{autocrlf}");
            rej(&t, &r, "w.txt", &h[0]).unwrap();
            assert_eq!(
                std::fs::read(wt.join("w.txt")).unwrap(),
                crlf(40, &[(36, "C")]),
                "{autocrlf}"
            );
        }
    }

    #[test]
    fn archivo_lf_con_autocrlf_true_conserva_el_contenido_normalizado() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            g(r, &["config", "core.autocrlf", "true"]);
            put(r, "w.txt", &lines(40, &[]));
            commit_all(r, "w");
        });
        put(&wt, "w.txt", &lines(40, &[(4, "A"), (20, "B"), (36, "C")]));
        let h = ids(&r, "w.txt");
        assert_eq!(h.len(), 3);
        rej(&t, &r, "w.txt", &h[1]).unwrap();
        // Como con `restore`, git puede reescribir el archivo entero en CRLF; sin los
        // `\r` el contenido es el esperado, y los ids de los otros bloques no cambian.
        let leido = String::from_utf8(std::fs::read(wt.join("w.txt")).unwrap()).unwrap();
        assert_eq!(
            leido.replace("\r\n", "\n").into_bytes(),
            lines(40, &[(4, "A"), (36, "C")])
        );
        assert_eq!(ids(&r, "w.txt"), vec![h[0].clone(), h[2].clone()]);
    }

    #[test]
    fn archivo_con_cambios_staged_a_medias() {
        let t = TempDir::new();
        let (r, wt) = con_big(&t);
        put(&wt, "big.txt", &lines(40, &[(4, "A")]));
        g(&wt, &["add", "big.txt"]);
        put(&wt, "big.txt", &lines(40, &[(4, "A"), (36, "C")]));
        let h = ids(&r, "big.txt");
        assert_eq!(h.len(), 2);
        let indice = git_out(&wt, &["ls-files", "-s", "big.txt"]).unwrap();
        // El bloque staged y el que no: se revierten en el disco y el índice no cambia.
        rej(&t, &r, "big.txt", &h[0]).unwrap();
        assert_eq!(
            std::fs::read(wt.join("big.txt")).unwrap(),
            lines(40, &[(36, "C")])
        );
        rej(&t, &r, "big.txt", &h[1]).unwrap();
        assert_eq!(std::fs::read(wt.join("big.txt")).unwrap(), lines(40, &[]));
        assert_eq!(
            git_out(&wt, &["ls-files", "-s", "big.txt"]).unwrap(),
            indice
        );
    }

    #[test]
    fn bloque_ya_commiteado_en_la_rama_queda_como_cambio_pendiente() {
        let t = TempDir::new();
        let (r, wt) = con_big(&t);
        put(&wt, "big.txt", &lines(40, &[(4, "A")]));
        commit_all(&wt, "cambio");
        put(&wt, "big.txt", &lines(40, &[(4, "A"), (36, "C")]));
        let h = ids(&r, "big.txt");
        assert_eq!(h.len(), 2);
        rej(&t, &r, "big.txt", &h[0]).unwrap();
        assert_eq!(
            std::fs::read(wt.join("big.txt")).unwrap(),
            lines(40, &[(36, "C")])
        );
        // Respecto de la rama es un cambio sin commitear.
        let st = git_out(&wt, &["status", "--porcelain"]).unwrap();
        assert!(String::from_utf8_lossy(&st).contains("big.txt"));
    }

    #[test]
    fn nombres_con_corchetes_y_espacios() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            g(r, &["config", "core.autocrlf", "false"]);
            for f in ["a[1].txt", "a1.txt", "mi carpeta/a b.txt"] {
                put(r, f, &lines(40, &[]));
            }
            commit_all(r, "n");
        });
        for f in ["a[1].txt", "a1.txt", "mi carpeta/a b.txt"] {
            put(&wt, f, &lines(40, &[(4, "A"), (36, "C")]));
        }
        let h = ids(&r, "a[1].txt");
        rej(&t, &r, "a[1].txt", &h[1]).unwrap();
        assert_eq!(
            std::fs::read(wt.join("a[1].txt")).unwrap(),
            lines(40, &[(4, "A")])
        );
        // El archivo "hermano" que un glob habría alcanzado no se toca.
        assert_eq!(
            std::fs::read(wt.join("a1.txt")).unwrap(),
            lines(40, &[(4, "A"), (36, "C")])
        );
        let h = ids(&r, "mi carpeta/a b.txt");
        rej(&t, &r, "mi carpeta/a b.txt", &h[0]).unwrap();
        assert_eq!(
            std::fs::read(wt.join("mi carpeta/a b.txt")).unwrap(),
            lines(40, &[(36, "C")])
        );
    }

    #[test]
    fn bloques_identicos_se_revierte_exactamente_el_pedido() {
        let t = TempDir::new();
        let base = "a\nb\nc\nd\nx\ne\nf\ng\nh\n".repeat(3);
        let (r, wt) = setup_with(&t, |r| {
            g(r, &["config", "core.autocrlf", "false"]);
            put(r, "rep.txt", base.as_bytes());
            commit_all(r, "rep");
        });
        put(&wt, "rep.txt", base.replace('x', "Y").as_bytes());
        let h = ids(&r, "rep.txt");
        rej(&t, &r, "rep.txt", &h[1]).unwrap();
        let esperado = {
            // Y en la 1.ª y la 3.ª repetición, x en la 2.ª.
            let rep = "a\nb\nc\nd\nx\ne\nf\ng\nh\n";
            let y = rep.replace('x', "Y");
            format!("{y}{rep}{y}")
        };
        assert_eq!(
            std::fs::read(wt.join("rep.txt")).unwrap(),
            esperado.as_bytes()
        );
        assert_eq!(ids(&r, "rep.txt"), vec![h[0].clone(), h[2].clone()]);
    }

    #[test]
    fn json_del_kind_hunk() {
        assert_eq!(
            serde_json::to_value(ChangesError::Hunk).unwrap(),
            json!({"kind": "hunk"})
        );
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
