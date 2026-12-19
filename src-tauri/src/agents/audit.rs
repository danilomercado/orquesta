//! Diff de la tarea para el auditor: se escribe en `<datos>/audits/<task_id>/cambios.diff`.
//! Nada del contenido del diff ni de rutas del cliente se loguea ni se devuelve en
//! los errores. El índice real del worktree no se toca (se usa uno temporal).

// Se usa desde T5.1c (audit_start).
#![cfg_attr(not(test), allow(dead_code))]

use super::command::DIFF_FILE;
use crate::git::changes::Located;
use crate::projects::{ProjectError, canonical, git_command, same_path};
use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Tope del diff en bytes; si se pasa se corta y se agrega `TRUNCATED`.
pub const MAX_DIFF: usize = 2 * 1024 * 1024;
const TRUNCATED: &str = "\n[DIFF TRUNCADO: se superó el tope de tamaño; faltan cambios]\n";
const MAX_ID: usize = 64;
const AUDITS: &str = "audits";
const TMP_INDEX: &str = "index.tmp";

/// Errores con código fijo (`kind`), sin eco de rutas ni de contenido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuditError {
    /// El `task_id` no es `[a-z0-9-]` de 1 a 64 caracteres.
    InvalidTaskId,
    GitMissing,
    GitError,
    /// La carpeta de auditoría no es la esperada (junction, symlink o fuera de `audits`).
    UnsafeDir,
    Io,
}

fn valid_task_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `<datos>/audits` canónica, o `None` si no existe. Falla si no cuelga de los datos
/// (junction o symlink en `audits`).
fn audits_root(data_dir: &Path, create: bool) -> Result<Option<PathBuf>, AuditError> {
    let data = canonical(data_dir).map_err(|_| AuditError::Io)?;
    let audits = data.join(AUDITS);
    if create {
        std::fs::create_dir_all(&audits).map_err(|_| AuditError::Io)?;
    }
    match canonical(&audits) {
        Ok(c) if same_path(&c, &audits) => Ok(Some(c)),
        Ok(_) => Err(AuditError::UnsafeDir),
        Err(ProjectError::NotFound) => Ok(None),
        Err(_) => Err(AuditError::Io),
    }
}

/// Corre git con el índice temporal y devuelve a lo sumo `max + 1` bytes de stdout.
fn git_capture(wt: &Path, index: &Path, args: &[&str], max: usize) -> Result<Vec<u8>, AuditError> {
    let mut cmd = git_command(wt);
    cmd.env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_INDEX_FILE", index)
        .arg("--no-optional-locks")
        .arg("--no-pager")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = spawn(&mut cmd)?;
    let mut buf = Vec::new();
    let mut out = child.stdout.take().ok_or(AuditError::GitError)?;
    let read = (&mut out).take(max as u64 + 1).read_to_end(&mut buf);
    // Si ya hay de más, se corta el proceso: no hace falta el resto.
    let cut = buf.len() > max;
    drop(out);
    if cut {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|_| AuditError::GitError)?;
    read.map_err(|_| AuditError::GitError)?;
    if cut || status.success() {
        Ok(buf)
    } else {
        Err(AuditError::GitError)
    }
}

fn spawn(cmd: &mut Command) -> Result<std::process::Child, AuditError> {
    cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => AuditError::GitMissing,
        _ => AuditError::GitError,
    })
}

/// Diff de todo lo que la tarea cambió contra su base. Truco: un índice temporal
/// (`GIT_INDEX_FILE`) que parte de la base; `add -A` le suma el estado actual del
/// árbol (commiteado, sin commitear y archivos nuevos, respetando `.gitignore`);
/// `diff --cached <base>` compara ambos. El índice real nunca se lee ni se escribe.
fn make_diff(loc: &Located, index: &Path, max: usize) -> Result<Vec<u8>, AuditError> {
    let wt = &loc.worktree;
    git_capture(wt, index, &["read-tree", &loc.base], max)?;
    git_capture(wt, index, &["add", "-A"], max)?;
    let mut diff = git_capture(
        wt,
        index,
        &[
            "diff",
            "--cached",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            &loc.base,
            "--",
        ],
        max,
    )?;
    if diff.len() > max {
        diff.truncate(max);
        // Se corta en un fin de línea para no dejar una línea a medias.
        if let Some(p) = diff.iter().rposition(|b| *b == b'\n') {
            diff.truncate(p);
        }
        diff.extend_from_slice(TRUNCATED.as_bytes());
    }
    Ok(diff)
}

/// Genera `<datos>/audits/<task_id>/cambios.diff` y devuelve la carpeta canónica
/// (sin `\\?\`), lista para `build_audit_args`. Si la carpeta existe se reemplaza.
pub fn prepare_diff(data_dir: &Path, loc: &Located, task_id: &str) -> Result<PathBuf, AuditError> {
    prepare_with(data_dir, loc, task_id, MAX_DIFF)
}

fn prepare_with(
    data_dir: &Path,
    loc: &Located,
    task_id: &str,
    max: usize,
) -> Result<PathBuf, AuditError> {
    if !valid_task_id(task_id) {
        return Err(AuditError::InvalidTaskId);
    }
    let audits = audits_root(data_dir, true)?.ok_or(AuditError::Io)?;
    let dir = audits.join(task_id);
    remove_dir(&audits, &dir)?;
    std::fs::create_dir(&dir).map_err(|_| AuditError::Io)?;
    let real = canonical(&dir).map_err(|_| AuditError::Io)?;
    if !same_path(&real, &dir) {
        return Err(AuditError::UnsafeDir);
    }
    let index = real.join(TMP_INDEX);
    let diff = make_diff(loc, &index, max);
    // El índice temporal (y su lock, si quedó) no es parte de lo que ve el auditor.
    let _ = std::fs::remove_file(&index);
    let _ = std::fs::remove_file(real.join(format!("{TMP_INDEX}.lock")));
    std::fs::write(real.join(DIFF_FILE), diff?).map_err(|_| AuditError::Io)?;
    Ok(real)
}

/// Borra `dir` solo si es exactamente `<audits>/<id>` (sin junction ni symlink).
fn remove_dir(audits: &Path, dir: &Path) -> Result<(), AuditError> {
    match dir.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(AuditError::Io),
        Ok(m) if m.file_type().is_symlink() => return Err(AuditError::UnsafeDir),
        Ok(_) => {}
    }
    let real = canonical(dir).map_err(|_| AuditError::Io)?;
    if !same_path(&real, dir) || !real.parent().is_some_and(|p| same_path(p, audits)) {
        return Err(AuditError::UnsafeDir);
    }
    std::fs::remove_dir_all(&real).map_err(|_| AuditError::Io)
}

/// Borra la carpeta de la auditoría. Idempotente: si no existe, no falla.
pub fn remove_diff(data_dir: &Path, task_id: &str) -> Result<(), AuditError> {
    if !valid_task_id(task_id) {
        return Err(AuditError::InvalidTaskId);
    }
    let Some(audits) = audits_root(data_dir, false)? else {
        return Ok(());
    };
    remove_dir(&audits, &audits.join(task_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::command::{CommandError, build_audit_args};
    use crate::git::changes::locate;
    use crate::git::changes::tests::{commit_all, g, put, setup};
    use crate::projects::team::{Color, Kind, Model, TeamMember};
    use crate::projects::testutil::TempDir;

    fn status(wt: &Path) -> String {
        let o = git_command(wt)
            .args(["status", "--porcelain=v1", "-uall"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    /// (temp, datos, loc, worktree)
    fn entorno() -> (TempDir, PathBuf, Located, PathBuf) {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let data = t.path().join("datos");
        std::fs::create_dir_all(&data).unwrap();
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        (t, data, loc, wt)
    }

    fn texto(dir: &Path) -> String {
        String::from_utf8_lossy(&std::fs::read(dir.join(DIFF_FILE)).unwrap()).into_owned()
    }

    #[test]
    fn modificado_agregado_nuevo_borrado_y_binario() {
        let (_t, data, loc, wt) = entorno();
        put(&wt, "mod.txt", b"1\nDOS\n3\n");
        put(&wt, "nuevo_c.txt", b"commiteado\n");
        commit_all(&wt, "tarea");
        put(&wt, "sin_seg.txt", b"sin seguimiento\n");
        put(&wt, "bin.dat", &[0, 1, 2, 0xff, 0, 7, 8, 9]);
        std::fs::remove_file(wt.join("borrar.txt")).unwrap();
        let dir = prepare_diff(&data, &loc, "t-1").unwrap();
        let d = texto(&dir);
        assert!(d.contains("+DOS") && d.contains("-2"));
        assert!(d.contains("+++ b/nuevo_c.txt") && d.contains("+commiteado"));
        assert!(d.contains("+++ b/sin_seg.txt") && d.contains("+sin seguimiento"));
        assert!(d.contains("--- a/borrar.txt") && d.contains("-x"));
        assert!(d.contains("Binary files") && d.contains("bin.dat"));
        assert!(!d.contains('\u{0}') && !d.contains("GIT binary patch"));
        assert!(!dir.join(TMP_INDEX).exists());
    }

    #[test]
    fn no_toca_el_indice_ni_el_estado() {
        let (_t, data, loc, wt) = entorno();
        put(&wt, "mod.txt", b"cambiado\n");
        put(&wt, "nuevo.txt", b"n\n");
        g(&wt, &["add", "mod.txt"]);
        put(&wt, "otro.txt", b"o\n");
        let antes = status(&wt);
        prepare_diff(&data, &loc, "t-2").unwrap();
        assert_eq!(antes, status(&wt));
        assert!(!antes.is_empty());
    }

    #[test]
    fn sin_cambios_diff_vacio() {
        let (_t, data, loc, _wt) = entorno();
        let dir = prepare_diff(&data, &loc, "t-3").unwrap();
        assert_eq!(texto(&dir), "");
    }

    #[test]
    fn tope_corta_y_avisa() {
        let (_t, data, loc, wt) = entorno();
        let grande: String = (0..500).map(|i| format!("linea {i}\n")).collect();
        put(&wt, "grande.txt", grande.as_bytes());
        let dir = prepare_with(&data, &loc, "t-4", 1000).unwrap();
        let d = texto(&dir);
        assert!(d.ends_with(TRUNCATED));
        assert!(d.len() <= 1000 + TRUNCATED.len());
        // Con el tope normal no se avisa.
        let dir = prepare_diff(&data, &loc, "t-4").unwrap();
        assert!(!texto(&dir).contains("DIFF TRUNCADO"));
    }

    #[test]
    fn reauditar_reemplaza() {
        let (_t, data, loc, wt) = entorno();
        put(&wt, "uno.txt", b"1\n");
        let dir = prepare_diff(&data, &loc, "t-5").unwrap();
        std::fs::write(dir.join("resto.txt"), "x").unwrap();
        std::fs::remove_file(wt.join("uno.txt")).unwrap();
        put(&wt, "dos.txt", b"2\n");
        let dir2 = prepare_diff(&data, &loc, "t-5").unwrap();
        assert_eq!(dir, dir2);
        let d = texto(&dir2);
        assert!(d.contains("dos.txt") && !d.contains("uno.txt"));
        assert!(!dir2.join("resto.txt").exists());
    }

    #[test]
    fn remove_dos_veces_y_solo_la_carpeta() {
        let (_t, data, loc, _wt) = entorno();
        let dir = prepare_diff(&data, &loc, "t-6").unwrap();
        let otra = prepare_diff(&data, &loc, "t-7").unwrap();
        remove_diff(&data, "t-6").unwrap();
        assert!(!dir.exists());
        remove_diff(&data, "t-6").unwrap();
        assert!(otra.exists());
        // Sin carpeta `audits` tampoco falla.
        let vacio = TempDir::new();
        remove_diff(vacio.path(), "t-1").unwrap();
    }

    #[test]
    fn task_id_invalido_no_crea_nada() {
        let (_t, data, loc, _wt) = entorno();
        let largo = "a".repeat(65);
        for id in ["", "..", "../x", "a/b", "a\\b", "T-1", "t_1", "t 1", &largo] {
            assert_eq!(
                prepare_diff(&data, &loc, id),
                Err(AuditError::InvalidTaskId),
                "{id}"
            );
            assert_eq!(remove_diff(&data, id), Err(AuditError::InvalidTaskId));
        }
        assert!(!data.join(AUDITS).exists());
    }

    #[test]
    fn carpeta_bajo_audits_y_build_audit_args_la_acepta() {
        let (_t, data, loc, _wt) = entorno();
        let dir = prepare_diff(&data, &loc, "t-8").unwrap();
        let esperada = canonical(&data).unwrap().join(AUDITS).join("t-8");
        assert!(same_path(&dir, &esperada));
        assert!(!dir.to_string_lossy().starts_with(r"\\?\"));
        let m = TeamMember {
            id: "a1".into(),
            name: "Aud".into(),
            model: Model::Sonnet,
            kind: Kind::Audita,
            role: String::new(),
            color: Color::Naranja,
        };
        let ajustes = data.join("s.json");
        assert!(build_audit_args(&m, &ajustes, &dir).is_ok());
        let fuera = data.join("no-existe");
        assert_eq!(
            build_audit_args(&m, &ajustes, &fuera).unwrap_err(),
            CommandError::InvalidDiffDir
        );
    }

    #[cfg(windows)]
    #[test]
    fn junction_en_audits_se_rechaza() {
        let (t, data, loc, _wt) = entorno();
        let afuera = t.path().join("afuera");
        std::fs::create_dir_all(afuera.join("t-9")).unwrap();
        std::fs::write(afuera.join("t-9").join("dato.txt"), "x").unwrap();
        let o = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(data.join(AUDITS))
            .arg(&afuera)
            .output()
            .unwrap();
        assert!(o.status.success());
        assert_eq!(prepare_diff(&data, &loc, "t-9"), Err(AuditError::UnsafeDir));
        assert_eq!(remove_diff(&data, "t-9"), Err(AuditError::UnsafeDir));
        assert!(afuera.join("t-9").join("dato.txt").exists());
    }
}
