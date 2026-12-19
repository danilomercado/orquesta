//! Las dos versiones de un archivo cambiado: la de la base (un blob de git) y la
//! actual (el disco del worktree). Solo lectura, sin contenido en logs ni errores.

use super::changes::{
    ChangesError, Located, MAX_TEXT, SNIFF, fields, gather, git_out, is_sha, locate, utf8,
};
use crate::agents::command::is_reserved;
use crate::projects::{canonical, same_path};
use serde::Serialize;
use std::io::Read;

/// Una versión del archivo. `missing`: no existe de ese lado (la base de un
/// archivo agregado o el actual de uno borrado).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Version {
    Text { text: String },
    Binary,
    TooLarge,
    Missing,
}

/// Respuesta de `changes_file`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileVersions {
    pub base: Version,
    pub current: Version,
}

/// Forma de la ruta (relativa, con `/`, sin `..`, `.`, vacíos, `\`, `:` ni NUL) y
/// sin nombres que Windows normaliza a otro: `a.` y `a ` abren `a`, `PROGRA~1`
/// (nombre corto 8.3) abre `Program Files`, y `con`, `nul.txt`, `com1`... abren
/// dispositivos. Es una defensa extra: la lista blanca de `gather` es el filtro real.
const BS: char = '\\';
const NUL: char = '\0';

pub(super) fn valid_rel(file: &str) -> bool {
    !file.is_empty() && !file.contains([BS, ':', NUL]) && file.split('/').all(valid_component)
}

fn valid_component(c: &str) -> bool {
    let stem = c.split('.').next().unwrap_or("").to_ascii_lowercase();
    !c.is_empty()
        && c != "."
        && c != ".."
        && !c.ends_with(['.', ' '])
        && !c
            .as_bytes()
            .windows(2)
            .any(|w| w[0] == b'~' && w[1].is_ascii_digit())
        && !is_reserved(&stem)
}

/// Bytes (hasta 1 MB + 1) a versión. Más de 1 MB = `too_large`; un NUL en los
/// primeros 8 KB o texto que no es UTF-8 = `binary`. El texto va tal cual (CRLF
/// incluido) salvo el BOM UTF-8 inicial, que se quita: es una marca invisible que
/// Monaco mostraría como un carácter raro al inicio y haría distintas dos
/// versiones que difieren solo en eso. Contra: un cambio de solo-BOM no se ve.
fn decode(bytes: Vec<u8>) -> Version {
    if bytes.len() as u64 > MAX_TEXT {
        return Version::TooLarge;
    }
    if bytes[..bytes.len().min(SNIFF)].contains(&0) {
        return Version::Binary;
    }
    match String::from_utf8(bytes) {
        Ok(t) => Version::Text {
            text: t.strip_prefix('\u{feff}').map_or(t.clone(), str::to_string),
        },
        Err(_) => Version::Binary,
    }
}

/// Versión de la base: `ls-tree -z <base> -- <ruta>` da `modo tipo sha<TAB>ruta`.
/// Solo un blob `100644`/`100755` se lee; enlace (`120000`) o submódulo (`160000`)
/// = `binary`; sin entrada (o una carpeta) = `missing`. Se lee por sha con
/// `cat-file blob` (sin filtros ni textconv), nunca con la sintaxis `<rev>:<ruta>`.
pub(super) fn base_version(loc: &Located, file: &str) -> Result<Version, ChangesError> {
    let out = git_out(&loc.worktree, &["ls-tree", "-z", &loc.base, "--", file])?;
    let entry = fields(&out)
        .into_iter()
        .filter_map(utf8)
        .filter_map(|e| e.split_once('\t'))
        .find(|(_, p)| *p == file);
    let Some((meta, _)) = entry else {
        return Ok(Version::Missing);
    };
    let parts: Vec<&str> = meta.split(' ').collect();
    let [mode, kind, sha] = parts[..] else {
        return Err(ChangesError::GitError);
    };
    match (kind, mode) {
        ("tree", _) => return Ok(Version::Missing),
        ("blob", "100644" | "100755") => {}
        _ => return Ok(Version::Binary),
    }
    if !is_sha(sha) {
        return Err(ChangesError::GitError);
    }
    let size = git_out(&loc.worktree, &["cat-file", "-s", sha])?;
    let size: u64 = String::from_utf8_lossy(&size)
        .trim()
        .parse()
        .map_err(|_| ChangesError::GitError)?;
    if size > MAX_TEXT {
        return Ok(Version::TooLarge);
    }
    Ok(decode(git_out(&loc.worktree, &["cat-file", "blob", sha])?))
}

/// Abre sin seguir enlaces finales: `FILE_FLAG_OPEN_REPARSE_POINT` abre el enlace
/// mismo (un punto de reanálisis: symlink o junction) y no su destino.
fn open_no_follow(p: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.custom_flags(0x0020_0000);
    }
    o.open(p)
}

/// Versión del disco. Se parte la ruta por `/` sobre el worktree canónico; la
/// carpeta que contiene al archivo, canonicalizada, tiene que seguir dentro del
/// worktree (una junction intermedia llevaría afuera). Lo que no es un archivo
/// común (enlace, carpeta) es `binary`.
pub(super) fn current_version(loc: &Located, file: &str) -> Result<Version, ChangesError> {
    let mut full = loc.worktree.clone();
    full.extend(file.split('/'));
    let meta = match std::fs::symlink_metadata(&full) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Version::Missing),
        Err(_) => return Err(ChangesError::File),
    };
    let parent = full
        .parent()
        .and_then(|p| canonical(p).ok())
        .ok_or(ChangesError::File)?;
    if !parent.ancestors().any(|a| same_path(a, &loc.worktree)) {
        return Err(ChangesError::File);
    }
    if !meta.is_file() {
        return Ok(Version::Binary);
    }
    // El canónico completo tiene que ser exactamente la ruta pedida: descarta
    // nombres que Windows normaliza y un enlace final que apunte a otro lado.
    if !canonical(&full).is_ok_and(|c| same_path(&c, &full)) {
        return Err(ChangesError::File);
    }
    let Ok(file) = open_no_follow(&full) else {
        return Err(ChangesError::File);
    };
    // Con el handle abierto se revalida (la ruta pudo cambiar tras los chequeos).
    match file.metadata() {
        Ok(m) if m.is_file() && !m.is_symlink() => {}
        _ => return Ok(Version::Binary),
    }
    let mut buf = Vec::new();
    file.take(MAX_TEXT + 1)
        .read_to_end(&mut buf)
        .map_err(|_| ChangesError::File)?;
    Ok(decode(buf))
}

/// `file` tiene que ser exactamente una de las rutas que lista `gather` para
/// este proyecto y slug (mismas validaciones que `changes_list`).
fn file_versions(path: &str, slug: &str, file: &str) -> Result<FileVersions, ChangesError> {
    if !valid_rel(file) {
        return Err(ChangesError::File);
    }
    let loc = locate(path, slug)?;
    // Lista completa, sin tope y sin leer el disco.
    if !gather(&loc)?.contains_key(file) {
        return Err(ChangesError::File);
    }
    Ok(FileVersions {
        base: base_version(&loc, file)?,
        current: current_version(&loc, file)?,
    })
}

/// Las dos versiones de `file` (ruta relativa de las que devuelve `changes_list`).
#[tauri::command]
pub async fn changes_file(
    path: String,
    slug: String,
    file: String,
) -> Result<FileVersions, ChangesError> {
    tauri::async_runtime::spawn_blocking(move || file_versions(&path, &slug, &file))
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

    fn text(s: &str) -> Version {
        Version::Text { text: s.into() }
    }

    fn vers(r: &Path, file: &str) -> Result<FileVersions, ChangesError> {
        file_versions(r.to_str().unwrap(), "tarea", file)
    }

    #[test]
    fn modificado_agregado_borrado_y_sin_seguimiento() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mod.txt", b"1\nDOS\n3\n4\n");
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "nuevo");
        put(&wt, "suelto.txt", b"s\n");
        std::fs::remove_file(wt.join("borrar.txt")).unwrap();
        let v = vers(&r, "mod.txt").unwrap();
        assert_eq!(
            (v.base, v.current),
            (text("1\n2\n3\n"), text("1\nDOS\n3\n4\n"))
        );
        let v = vers(&r, "nuevo.txt").unwrap();
        assert_eq!((v.base, v.current), (Version::Missing, text("n\n")));
        let v = vers(&r, "suelto.txt").unwrap();
        assert_eq!((v.base, v.current), (Version::Missing, text("s\n")));
        let v = vers(&r, "borrar.txt").unwrap();
        assert_eq!((v.base, v.current), (text("x\ny\n"), Version::Missing));
    }

    #[test]
    fn ruta_con_espacio_y_tilde() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mi carpeta/año.txt", b"hola\n");
        let v = vers(&r, "mi carpeta/año.txt").unwrap();
        assert_eq!(v.current, text("hola\n"));
    }

    #[test]
    fn binario_y_no_utf8() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, "img.bin", b"a\0b");
            commit_all(r, "bin");
        });
        put(&wt, "img.bin", b"a\0c");
        put(&wt, "latin.txt", b"caf\xe9\n");
        let v = vers(&r, "img.bin").unwrap();
        assert_eq!((v.base, v.current), (Version::Binary, Version::Binary));
        assert_eq!(vers(&r, "latin.txt").unwrap().current, Version::Binary);
    }

    #[test]
    fn crlf_se_conserva_y_bom_se_quita() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "w.txt", b"\xef\xbb\xbfhola\r\nmundo\r\n");
        assert_eq!(
            vers(&r, "w.txt").unwrap().current,
            text("hola\r\nmundo\r\n")
        );
    }

    #[test]
    fn mas_de_1_mb_en_base_y_actual() {
        let t = TempDir::new();
        let big = vec![b'a'; MAX_TEXT as usize + 1];
        let (r, wt) = setup_with(&t, |r| {
            put(r, "big.txt", &big);
            commit_all(r, "big");
        });
        put(&wt, "big.txt", &big[1..]); // justo 1 MB: entra
        put(&wt, "big2.txt", &big);
        let v = vers(&r, "big.txt").unwrap();
        assert_eq!(v.base, Version::TooLarge);
        assert!(matches!(v.current, Version::Text { .. }));
        assert_eq!(vers(&r, "big2.txt").unwrap().current, Version::TooLarge);
    }

    #[test]
    fn symlink_y_submodulo_en_la_base_son_binarios() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            let tmp = r.parent().unwrap().join("blob.tmp");
            std::fs::write(&tmp, b"destino").unwrap();
            let out = git_out(r, &["hash-object", "-w", tmp.to_str().unwrap()]).unwrap();
            let sha = String::from_utf8(out).unwrap().trim().to_string();
            g(
                r,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("120000,{sha},link"),
                ],
            );
            g(
                r,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("160000,{sha},sub"),
                ],
            );
            g(r, &["commit", "-q", "-m", "enlaces"]);
        });
        g(&wt, &["rm", "-q", "-f", "link", "sub"]);
        for f in ["link", "sub"] {
            let v = vers(&r, f).unwrap();
            assert_eq!(
                (v.base, v.current),
                (Version::Binary, Version::Missing),
                "{f}"
            );
        }
    }

    #[test]
    fn ruta_fuera_de_la_lista() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        assert_eq!(vers(&r, "a.txt"), Err(ChangesError::File)); // sin cambios
        assert_eq!(vers(&r, "no-existe.txt"), Err(ChangesError::File));
    }

    #[test]
    fn rutas_mal_formadas() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "x.txt", b"x");
        for f in [
            "",
            "../x",
            "a/../x.txt",
            "./x.txt",
            "a\\b",
            "C:/x",
            "/x.txt",
            "a//b",
            "x.txt:s",
            "x\0",
            "x.txt/",
        ] {
            assert_eq!(vers(&r, f), Err(ChangesError::File), "{f:?}");
        }
    }

    #[test]
    fn errores_de_proyecto_slug_y_worktree() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        let p = r.to_str().unwrap();
        assert_eq!(file_versions(p, "con", "a.txt"), Err(ChangesError::Slug));
        assert_eq!(
            file_versions(p, "otra", "a.txt"),
            Err(ChangesError::NoWorktree)
        );
        assert!(matches!(
            file_versions("relativa", "tarea", "a.txt"),
            Err(ChangesError::Project { .. })
        ));
    }

    #[test]
    fn junction_intermedia_hacia_afuera() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, "dir/x.txt", b"base\n");
            commit_all(r, "dir");
        });
        let fuera = t.path().join("fuera");
        put(&fuera, "x.txt", b"SECRETO\n");
        std::fs::remove_dir_all(wt.join("dir")).unwrap();
        let st = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(wt.join("dir"))
            .arg(&fuera)
            .output();
        if !st.is_ok_and(|o| o.status.success()) {
            eprintln!("no se pudo crear la junction: test omitido");
            return;
        }
        // La ruta pasa la lista blanca (git la ve borrada o cambiada) pero el
        // disco queda afuera: nunca se devuelve el contenido de `fuera`.
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        assert_eq!(current_version(&loc, "dir/x.txt"), Err(ChangesError::File));
        assert_ne!(
            vers(&r, "dir/x.txt").map(|v| v.current),
            Ok(text("SECRETO\n"))
        );
    }

    #[test]
    fn valid_rel_casos() {
        for f in [
            "a.txt",
            "dir/a.txt",
            ".gitignore",
            "a.b",
            "consola.txt",
            "com10",
            "a~b",
            "~a",
            "a~",
            "x/.hidden/y",
        ] {
            assert!(valid_rel(f), "{f:?} debería valer");
        }
        for f in [
            "",
            "../x",
            "a/../x.txt",
            "./x.txt",
            "a\\b",
            "C:/x",
            "/x.txt",
            "a//b",
            "x.txt:s",
            "x\0",
            "x.txt/",
            "a.",
            "a ",
            "dir./x",
            "dir/a.",
            "PROGRA~1/x",
            "a~1.txt",
            "con",
            "NUL.txt",
            "com1",
            "lpt9.log",
            "com0",
            "LPT0.txt",
            "COM²",
            "x/lpt¹.log",
            "conin$",
            "CONOUT$.txt",
            "dir/Aux",
            "x/prn.tar.gz",
        ] {
            assert!(!valid_rel(f), "{f:?} no debería valer");
        }
    }

    #[test]
    fn archivo_mas_alla_del_tope_se_puede_abrir() {
        // Con el tope real (2000): falla si `file_versions` vuelve a validar con
        // `list_at` (que corta la lista).
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        for i in 0..2005 {
            put(&wt, &format!("f{i:04}.txt"), format!("c{i}\n").as_bytes());
        }
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        let con_tope = super::super::changes::list_at(&loc, 2000).unwrap();
        assert!(con_tope.truncated && !con_tope.files.iter().any(|f| f.path == "f2004.txt"));
        assert_eq!(vers(&r, "f2004.txt").unwrap().current, text("c2004\n"));
    }

    #[test]
    fn nombre_normalizado_por_windows_no_abre_otro_archivo() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "notas", b"otro archivo\n");
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        // En Windows `notas.` abre `notas`: el canónico no coincide con lo pedido.
        assert_eq!(current_version(&loc, "notas."), Err(ChangesError::File));
    }

    // Crear symlinks en Windows pide modo desarrollador: se corre a mano con
    // `cargo test symlink_final -- --ignored`. Ignorado = visible en el resumen.
    #[test]
    #[ignore = "requiere permiso para crear symlinks"]
    fn symlink_final_hacia_afuera() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let fuera = t.path().join("secreto.txt");
        std::fs::write(&fuera, b"SECRETO\n").unwrap();
        // Crear symlinks en Windows pide modo desarrollador o privilegios: si no
        // se puede, el test falla a propósito en vez de pasar en silencio.
        #[cfg(windows)]
        let creado = std::os::windows::fs::symlink_file(&fuera, wt.join("ln.txt"));
        #[cfg(not(windows))]
        let creado = std::os::unix::fs::symlink(&fuera, wt.join("ln.txt"));
        if let Err(e) = creado {
            panic!("SYMLINK NO CREADO ({e}): activar modo desarrollador para este test");
        }
        let cur = vers(&r, "ln.txt").map(|v| v.current);
        assert_ne!(cur, Ok(text("SECRETO\n")));
        assert!(matches!(cur, Ok(Version::Binary) | Err(ChangesError::File)));
    }

    #[test]
    fn json_exacto() {
        let v = FileVersions {
            base: text("a"),
            current: Version::Missing,
        };
        assert_eq!(
            serde_json::to_value(&v).unwrap(),
            json!({"base": {"kind": "text", "text": "a"}, "current": {"kind": "missing"}})
        );
        for (v, k) in [
            (Version::Binary, "binary"),
            (Version::TooLarge, "too_large"),
            (Version::Missing, "missing"),
        ] {
            assert_eq!(serde_json::to_value(v).unwrap(), json!({ "kind": k }));
        }
        assert_eq!(
            serde_json::to_value(ChangesError::File).unwrap(),
            json!({"kind": "file"})
        );
    }
}
