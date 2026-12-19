//! Diff de la tarea para el auditor: se escribe en `<datos>/audits/<task_id>/cambios.diff`.
//! Nada del contenido del diff ni de rutas del cliente se loguea ni se devuelve en
//! los errores. El índice real del worktree no se toca (se usa uno temporal).

use super::command::DIFF_FILE;
use crate::git::actions::check_empty_hooks;
use crate::git::changes::{ChangesError, Located};
use crate::git::guard::check_programs;
use crate::projects::{ProjectError, canonical, git_command, same_path};
use crate::pty::job::Job;
use serde::Serialize;
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Tope del diff en bytes; si se pasa se corta y se agrega `TRUNCATED`.
pub const MAX_DIFF: usize = 2 * 1024 * 1024;
const TRUNCATED: &str = "\n[DIFF TRUNCADO: se superó el tope de tamaño; faltan cambios]\n";
const MAX_ID: usize = 64;
/// Tiempo máximo de cada comando git.
const GIT_TIMEOUT: Duration = Duration::from_secs(60);
/// Tope de la lista de archivos nuevos.
const MAX_LIST: usize = 16 * 1024 * 1024;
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
    /// Un comando git pasó el tiempo máximo y se mató.
    GitTimeout,
    /// La config local de git define programas que se ejecutarían (filtros, etc.).
    GitPrograms,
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

/// Límites de una corrida de git: bytes de stdout y tiempo total.
#[derive(Clone, Copy)]
struct Limits {
    max: usize,
    timeout: Duration,
}

/// Dónde y con qué corre cada git: worktree, índice temporal y carpeta de hooks vacía.
#[derive(Clone, Copy)]
struct Run<'a> {
    wt: &'a Path,
    index: &'a Path,
    hooks: &'a str,
}

/// Espera máxima a que el hilo lector termine tras matar el árbol de procesos.
const READER_GRACE: Duration = Duration::from_secs(3);

/// Corre git con el índice temporal y devuelve a lo sumo `max + 1` bytes de stdout.
/// `input` va por stdin (escrito en un hilo). Corre sin hooks (`core.hooksPath` vacío)
/// y dentro de un Job Object: al terminar o vencer el plazo (`git_timeout`) se suelta
/// el job y mueren git y todos sus descendientes.
fn git_capture(
    run: Run,
    args: &[&str],
    input: Option<&[u8]>,
    lim: Limits,
) -> Result<Vec<u8>, AuditError> {
    let mut cmd = git_command(run.wt);
    cmd.env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_INDEX_FILE", run.index)
        .arg("--no-optional-locks")
        .arg("--no-pager")
        .arg("-c")
        .arg(format!("core.hooksPath={}", run.hooks))
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let deadline = Instant::now() + lim.timeout;
    let mut child = spawn(&mut cmd)?;
    let job = match Job::new().and_then(|j| j.assign_handle(child.as_raw_handle()).map(|()| j)) {
        Ok(j) => j,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AuditError::GitError);
        }
    };
    if let (Some(data), Some(mut stdin)) = (input, child.stdin.take()) {
        // En un hilo: así la escritura también queda dentro del plazo. Si git ya salió,
        // el error de escritura se ve en su código de salida; al matarlo se rompe la pipe.
        let data = data.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&data);
        });
    }
    let Some(mut out) = child.stdout.take() else {
        drop(job);
        let _ = child.wait();
        return Err(AuditError::GitError);
    };
    let (tx, rx) = mpsc::channel();
    let max = lim.max;
    // Hilo lector: así el tiempo máximo se vigila desde acá sin quedar bloqueado.
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let r = (&mut out).take(max as u64 + 1).read_to_end(&mut buf);
        let _ = tx.send(r.map(|_| buf));
    });
    let res = collect(&mut child, &rx, deadline, max);
    // Suelta el job: mata a git y a sus nietos (que podrían retener la pipe).
    drop(job);
    let _ = child.kill();
    let _ = child.wait();
    if res == Err(AuditError::GitTimeout) {
        // Con el árbol muerto la pipe se cierra y el lector termina enseguida.
        let _ = rx.recv_timeout(READER_GRACE);
    }
    res
}

type Captured = Result<Vec<u8>, std::io::Error>;

/// Espera la salida y el fin de git dentro del plazo.
fn collect(
    child: &mut std::process::Child,
    rx: &mpsc::Receiver<Captured>,
    deadline: Instant,
    max: usize,
) -> Result<Vec<u8>, AuditError> {
    let left = deadline.saturating_duration_since(Instant::now());
    let Ok(read) = rx.recv_timeout(left) else {
        return Err(AuditError::GitTimeout);
    };
    // Si ya hay de más, se corta el proceso: no hace falta el resto.
    let cut = read.as_ref().is_ok_and(|b| b.len() > max);
    if cut {
        let _ = child.kill();
    }
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => return Err(AuditError::GitTimeout),
            Err(_) => return Err(AuditError::GitError),
        }
    };
    let buf = read.map_err(|_| AuditError::GitError)?;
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

/// Rutas (cada una terminada en NUL) de los archivos que el índice temporal no conoce:
/// los sin seguimiento y los que la rama de la tarea agregó respecto de la base. Además,
/// cuántos agregados se omitieron por tener un nombre que no es UTF-8.
fn new_paths(loc: &Located, run: Run, lim: Limits) -> Result<(Vec<u8>, usize), AuditError> {
    let big = Limits {
        max: MAX_LIST,
        ..lim
    };
    let wt = &loc.worktree;
    // Contra el índice temporal (= base), todo lo que no está en la base es "sin
    // seguimiento", también lo commiteado en la rama (salvo si lo tapa `.gitignore`).
    let others = git_capture(
        run,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        None,
        big,
    )?;
    // Agregados en la rama aunque estén ignorados: se piden aparte.
    let added = git_capture(
        run,
        &[
            "diff",
            "--name-only",
            "-z",
            "--diff-filter=A",
            "--no-renames",
            "--no-ext-diff",
            &loc.base,
            "HEAD",
            "--",
        ],
        None,
        big,
    )?;
    if others.len() > MAX_LIST || added.len() > MAX_LIST {
        return Err(AuditError::GitError);
    }
    let split = |v: &'_ [u8]| -> Vec<Vec<u8>> {
        v.split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(<[u8]>::to_vec)
            .collect()
    };
    let mut set: BTreeSet<Vec<u8>> = split(&others).into_iter().collect();
    let mut omitidos = 0;
    for p in split(&added) {
        let Ok(name) = std::str::from_utf8(&p) else {
            omitidos += 1;
            continue;
        };
        // Solo si existe y no es carpeta: si el archivo agregado fue reemplazado por una
        // carpeta, `add --force` la recorrería entera e incluiría lo ignorado de adentro.
        // Un symlink o junction a una carpeta cuenta como carpeta (`symlink_metadata` no la
        // sigue y `is_dir` da falso): se mira a dónde apunta.
        let path = wt.join(name);
        let es_carpeta = |m: &std::fs::Metadata| {
            m.is_dir()
                || (m.file_type().is_symlink()
                    && std::fs::metadata(&path).is_ok_and(|d| d.is_dir()))
        };
        if path.symlink_metadata().is_ok_and(|m| !es_carpeta(&m)) {
            set.insert(p);
        }
    }
    let mut out = Vec::new();
    for p in set {
        out.extend_from_slice(&p);
        out.push(0);
    }
    Ok((out, omitidos))
}

/// Diff de todo lo que la tarea cambió contra su base, sin escribir objetos en el `.git`
/// del cliente. Índice temporal (`GIT_INDEX_FILE`) con el árbol de la base; los archivos
/// nuevos se marcan con `add --intent-to-add` (entrada vacía en el índice, "voy a
/// agregarlo": no guarda el contenido); y `git diff <base>` compara el árbol de trabajo
/// contra la base calculando los hashes en memoria. El índice real no se toca.
fn make_diff(loc: &Located, run: Run, lim: Limits) -> Result<Vec<u8>, AuditError> {
    // Justo antes de usar git: la config local pudo cambiar desde `locate`.
    check_programs(&[&loc.root, &loc.worktree]).map_err(|e| match e {
        ChangesError::GitPrograms { .. } => AuditError::GitPrograms,
        ChangesError::GitMissing => AuditError::GitMissing,
        _ => AuditError::GitError,
    })?;
    let max = lim.max;
    git_capture(run, &["read-tree", &loc.base], None, lim)?;
    let (paths, omitidos) = new_paths(loc, run, lim)?;
    if !paths.is_empty() {
        git_capture(
            run,
            &[
                "--literal-pathspecs",
                "add",
                "--intent-to-add",
                "--force",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ],
            Some(&paths),
            lim,
        )?;
    }
    let mut diff = git_capture(
        run,
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            &loc.base,
            "--",
        ],
        None,
        lim,
    )?;
    if diff.len() > max {
        diff.truncate(max);
        // Se corta en un fin de línea para no dejar una línea a medias.
        if let Some(p) = diff.iter().rposition(|b| *b == b'\n') {
            diff.truncate(p);
        }
        diff.extend_from_slice(TRUNCATED.as_bytes());
    }
    if omitidos > 0 {
        // Sin el nombre: solo se avisa que faltan.
        let aviso = format!("\n[AVISO: {omitidos} archivo(s) con nombre no UTF-8 omitidos]\n");
        diff.extend_from_slice(aviso.as_bytes());
    }
    Ok(diff)
}

/// Genera `<datos>/audits/<task_id>/cambios.diff` y devuelve la carpeta canónica
/// (sin `\\?\`), lista para `build_audit_args`. Si la carpeta existe se reemplaza.
/// `hooks_dir` es la carpeta vacía de la app (`<datos>/empty-hooks`) para `core.hooksPath`.
pub fn prepare_diff(
    data_dir: &Path,
    hooks_dir: &Path,
    loc: &Located,
    task_id: &str,
) -> Result<PathBuf, AuditError> {
    let lim = Limits {
        max: MAX_DIFF,
        timeout: GIT_TIMEOUT,
    };
    prepare_with(data_dir, hooks_dir, loc, task_id, lim)
}

fn prepare_with(
    data_dir: &Path,
    hooks_dir: &Path,
    loc: &Located,
    task_id: &str,
    lim: Limits,
) -> Result<PathBuf, AuditError> {
    if !valid_task_id(task_id) {
        return Err(AuditError::InvalidTaskId);
    }
    // Los hooks del repo serían código ajeno: la carpeta tiene que ser absoluta y vacía.
    check_empty_hooks(hooks_dir).map_err(|_| AuditError::GitError)?;
    let hooks = hooks_dir.to_str().ok_or(AuditError::GitError)?;
    let audits = audits_root(data_dir, true)?.ok_or(AuditError::Io)?;
    let dir = audits.join(task_id);
    remove_dir(&audits, &dir)?;
    std::fs::create_dir(&dir).map_err(|_| AuditError::Io)?;
    let real = canonical(&dir).map_err(|_| AuditError::Io)?;
    if !same_path(&real, &dir) {
        return Err(AuditError::UnsafeDir);
    }
    let index = real.join(TMP_INDEX);
    let run = Run {
        wt: &loc.worktree,
        index: &index,
        hooks,
    };
    let res = make_diff(loc, run, lim)
        .and_then(|d| std::fs::write(real.join(DIFF_FILE), d).map_err(|_| AuditError::Io));
    // El índice temporal (y su lock, si quedó) no es parte de lo que ve el auditor.
    let _ = std::fs::remove_file(&index);
    let _ = std::fs::remove_file(real.join(format!("{TMP_INDEX}.lock")));
    if let Err(e) = res {
        // Sin carpeta parcial: se borra con el mismo borrado seguro.
        let _ = remove_dir(&audits, &dir);
        return Err(e);
    }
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

    fn hk(data: &Path) -> PathBuf {
        data.join("empty-hooks")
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
        let dir = prepare_diff(&data, &hk(&data), &loc, "t-1").unwrap();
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
        prepare_diff(&data, &hk(&data), &loc, "t-2").unwrap();
        assert_eq!(antes, status(&wt));
        assert!(!antes.is_empty());
    }

    #[test]
    fn sin_cambios_diff_vacio() {
        let (_t, data, loc, _wt) = entorno();
        let dir = prepare_diff(&data, &hk(&data), &loc, "t-3").unwrap();
        assert_eq!(texto(&dir), "");
    }

    #[test]
    fn tope_corta_y_avisa() {
        let (_t, data, loc, wt) = entorno();
        let grande: String = (0..500).map(|i| format!("linea {i}\n")).collect();
        put(&wt, "grande.txt", grande.as_bytes());
        let dir = prepare_with(&data, &hk(&data), &loc, "t-4", limites(1000)).unwrap();
        let d = texto(&dir);
        assert!(d.ends_with(TRUNCATED));
        assert!(d.len() <= 1000 + TRUNCATED.len());
        // Con el tope normal no se avisa.
        let dir = prepare_diff(&data, &hk(&data), &loc, "t-4").unwrap();
        assert!(!texto(&dir).contains("DIFF TRUNCADO"));
    }

    #[test]
    fn reauditar_reemplaza() {
        let (_t, data, loc, wt) = entorno();
        put(&wt, "uno.txt", b"1\n");
        let dir = prepare_diff(&data, &hk(&data), &loc, "t-5").unwrap();
        std::fs::write(dir.join("resto.txt"), "x").unwrap();
        std::fs::remove_file(wt.join("uno.txt")).unwrap();
        put(&wt, "dos.txt", b"2\n");
        let dir2 = prepare_diff(&data, &hk(&data), &loc, "t-5").unwrap();
        assert_eq!(dir, dir2);
        let d = texto(&dir2);
        assert!(d.contains("dos.txt") && !d.contains("uno.txt"));
        assert!(!dir2.join("resto.txt").exists());
    }

    #[test]
    fn remove_dos_veces_y_solo_la_carpeta() {
        let (_t, data, loc, _wt) = entorno();
        let dir = prepare_diff(&data, &hk(&data), &loc, "t-6").unwrap();
        let otra = prepare_diff(&data, &hk(&data), &loc, "t-7").unwrap();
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
                prepare_diff(&data, &hk(&data), &loc, id),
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
        let dir = prepare_diff(&data, &hk(&data), &loc, "t-8").unwrap();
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
        assert_eq!(
            prepare_diff(&data, &hk(&data), &loc, "t-9"),
            Err(AuditError::UnsafeDir)
        );
        assert_eq!(remove_diff(&data, "t-9"), Err(AuditError::UnsafeDir));
        assert!(afuera.join("t-9").join("dato.txt").exists());
    }

    fn limites(max: usize) -> Limits {
        Limits {
            max,
            timeout: GIT_TIMEOUT,
        }
    }

    fn sueltos(root: &Path) -> u32 {
        let o = git_command(root)
            .args(["count-objects", "-v"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .find_map(|l| l.strip_prefix("count: "))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    #[test]
    fn no_escribe_objetos_en_el_git_del_cliente() {
        let (_t, data, loc, wt) = entorno();
        put(&wt, "mod.txt", b"cambiado\n");
        put(&wt, "nuevo_c.txt", b"commiteado\n");
        commit_all(&wt, "tarea");
        put(&wt, "sin_seg.txt", b"sin seguimiento\n");
        put(&wt, "otro/hondo.txt", b"hondo\n");
        let antes = sueltos(&loc.root);
        let dir = prepare_diff(&data, &hk(&data), &loc, "t-10").unwrap();
        let d = texto(&dir);
        assert!(d.contains("+++ b/sin_seg.txt") && d.contains("+++ b/otro/hondo.txt"));
        assert!(d.contains("+++ b/nuevo_c.txt"));
        // A lo sumo el blob vacío de `--intent-to-add`.
        assert!(sueltos(&loc.root) <= antes + 1, "se escribieron blobs");
    }

    #[test]
    fn agregado_en_la_rama_e_ignorado_aparece() {
        let (_t, data, loc, wt) = entorno();
        put(&wt, ".gitignore", b"*.log\n");
        put(&wt, "forzado.log", b"forzado\n");
        g(&wt, &["add", "-f", ".gitignore", "forzado.log"]);
        g(&wt, &["commit", "-q", "-m", "tarea"]);
        put(&wt, "ruido.log", b"ruido\n");
        let d = texto(&prepare_diff(&data, &hk(&data), &loc, "t-11").unwrap());
        assert!(d.contains("+++ b/forzado.log"));
        assert!(!d.contains("ruido.log"));
    }

    #[test]
    fn un_filtro_agregado_despues_de_locate_frena_y_no_corre() {
        let (t, data, loc, wt) = entorno();
        put(&wt, ".gitattributes", b"* filter=x\n");
        put(&wt, "nuevo.txt", b"n\n");
        let marca = t.path().join("marca.txt");
        let ruta = marca
            .to_str()
            .unwrap()
            .replace(std::path::MAIN_SEPARATOR, "/");
        let clean = format!("echo corrio > '{ruta}' && cat");
        g(&loc.root, &["config", "filter.x.clean", &clean]);
        assert_eq!(
            prepare_diff(&data, &hk(&data), &loc, "t-12"),
            Err(AuditError::GitPrograms)
        );
        assert!(!marca.exists(), "el filtro corrió");
        assert!(!data.join(AUDITS).join("t-12").exists());
    }

    #[test]
    fn git_que_se_cuelga_se_mata_con_git_timeout() {
        let (_t, data, loc, _wt) = entorno();
        let lim = Limits {
            max: 100,
            timeout: Duration::from_millis(300),
        };
        let idx = data.join("i.tmp");
        let hooks = hk(&data);
        std::fs::create_dir_all(&hooks).unwrap();
        let run = Run {
            wt: &loc.worktree,
            index: &idx,
            hooks: hooks.to_str().unwrap(),
        };
        let t0 = Instant::now();
        let r = git_capture(
            run,
            &["-c", "alias.dormir=!sh -c \"sleep 20\"", "dormir"],
            None,
            lim,
        );
        assert_eq!(r, Err(AuditError::GitTimeout));
        // `sleep` es nieto de git: sin el Job Object retendría la pipe y `git_capture`
        // esperaría el máximo (`READER_GRACE`) a un lector que sigue vivo.
        assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
        // Con el tiempo normal el mismo helper anda.
        let ok = git_capture(run, &["--version"], None, limites(100));
        assert!(ok.is_ok());
    }

    #[test]
    fn git_que_falla_no_deja_carpeta_ni_restos() {
        let (_t, data, mut loc, _wt) = entorno();
        loc.base = "1".repeat(40);
        assert_eq!(
            prepare_diff(&data, &hk(&data), &loc, "t-13"),
            Err(AuditError::GitError)
        );
        let audits = canonical(&data).unwrap().join(AUDITS);
        assert!(!audits.join("t-13").exists());
        assert!(std::fs::read_dir(&audits).unwrap().next().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn junction_en_la_carpeta_de_la_tarea_se_rechaza() {
        let (t, data, loc, _wt) = entorno();
        let audits = canonical(&data).unwrap().join(AUDITS);
        std::fs::create_dir_all(&audits).unwrap();
        let afuera = t.path().join("afuera2");
        std::fs::create_dir_all(&afuera).unwrap();
        std::fs::write(afuera.join("dato.txt"), "x").unwrap();
        let o = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(audits.join("t-14"))
            .arg(&afuera)
            .output()
            .unwrap();
        assert!(o.status.success());
        assert_eq!(
            prepare_diff(&data, &hk(&data), &loc, "t-14"),
            Err(AuditError::UnsafeDir)
        );
        assert_eq!(remove_diff(&data, "t-14"), Err(AuditError::UnsafeDir));
        assert!(afuera.join("dato.txt").exists());
    }
}

#[cfg(test)]
mod tests_hooks {
    use super::*;
    use crate::git::changes::locate;
    use crate::git::changes::tests::{commit_all, g, put, setup};
    use crate::projects::testutil::TempDir;

    fn marca_de(t: &TempDir) -> (PathBuf, String) {
        let marca = t.path().join("hook.marca");
        let ruta = marca.to_str().unwrap().replace('\\', "/");
        (marca, ruta)
    }

    #[test]
    fn un_hook_post_index_change_del_repo_no_corre_pero_con_git_normal_si() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let data = t.path().join("datos");
        std::fs::create_dir_all(&data).unwrap();
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        let (marca, ruta) = marca_de(&t);
        let hook = r.join(".git").join("hooks").join("post-index-change");
        std::fs::write(&hook, format!("#!/bin/sh\necho x >> '{ruta}'\n")).unwrap();
        put(&wt, "nuevo.txt", b"n\n");

        let dir = prepare_diff(&data, &data.join("empty-hooks"), &loc, "t-h").unwrap();
        assert!(
            std::fs::read_to_string(dir.join(DIFF_FILE))
                .unwrap()
                .contains("nuevo.txt")
        );
        assert!(!marca.exists(), "un hook del repo se ejecutó");

        // Control: el mismo `read-tree` con git normal sí dispara el hook.
        let idx = t.path().join("control.idx");
        let o = git_command(&wt)
            .env("GIT_INDEX_FILE", &idx)
            .args(["read-tree", &loc.base])
            .output()
            .unwrap();
        assert!(o.status.success());
        assert!(marca.exists(), "el control no ejecutó el hook");
    }

    #[test]
    fn hooks_dir_con_contenido_o_relativa_se_rechaza() {
        let t = TempDir::new();
        let (r, _wt) = setup(&t);
        let data = t.path().join("datos");
        std::fs::create_dir_all(&data).unwrap();
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        let hooks = data.join("empty-hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        std::fs::write(hooks.join("pre-commit"), "x").unwrap();
        assert_eq!(
            prepare_diff(&data, &hooks, &loc, "t-h2"),
            Err(AuditError::GitError)
        );
        assert_eq!(
            prepare_diff(&data, Path::new("relativa"), &loc, "t-h2"),
            Err(AuditError::GitError)
        );
        assert!(!data.join(AUDITS).join("t-h2").exists());
    }

    #[test]
    fn carpeta_que_reemplaza_a_un_agregado_no_arrastra_lo_ignorado() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let data = t.path().join("datos");
        std::fs::create_dir_all(&data).unwrap();
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        put(&wt, ".gitignore", b".env\n");
        put(&wt, "config", b"archivo\n");
        commit_all(&wt, "tarea");
        std::fs::remove_file(wt.join("config")).unwrap();
        put(&wt, "config/.env", b"SECRETO=1\n");
        let dir = prepare_diff(&data, &data.join("empty-hooks"), &loc, "t-c").unwrap();
        let d = String::from_utf8_lossy(&std::fs::read(dir.join(DIFF_FILE)).unwrap()).into_owned();
        assert!(!d.contains("config/.env") && !d.contains("SECRETO"), "{d}");
    }

    /// Un agregado que se volvió junction a una carpeta no entra: `add --force` la
    /// recorrería (con lo ignorado de adentro).
    #[cfg(windows)]
    #[test]
    fn junction_entre_los_agregados_no_arrastra_su_destino() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let data = t.path().join("datos");
        std::fs::create_dir_all(&data).unwrap();
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        let afuera = t.path().join("destino");
        std::fs::create_dir_all(&afuera).unwrap();
        std::fs::write(afuera.join("dato.txt"), "SECRETO=2\n").unwrap();
        // Ignorado pero agregado a la rama (`add -f`): entra por la lista de agregados.
        put(&wt, ".gitignore", b"enlace\n");
        put(&wt, "enlace", b"archivo\n");
        g(&wt, &["add", "-f", "enlace"]);
        commit_all(&wt, "tarea");
        std::fs::remove_file(wt.join("enlace")).unwrap();
        let o = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(wt.join("enlace"))
            .arg(&afuera)
            .output()
            .unwrap();
        assert!(o.status.success());
        put(&wt, "nuevo.txt", b"n\n");
        let dir = prepare_diff(&data, &data.join("empty-hooks"), &loc, "t-j").unwrap();
        let d = String::from_utf8_lossy(&std::fs::read(dir.join(DIFF_FILE)).unwrap()).into_owned();
        assert!(d.contains("+++ b/nuevo.txt"), "{d}");
        assert!(!d.contains("dato.txt") && !d.contains("SECRETO"), "{d}");
    }

    /// Un `core.hooksPath` LOCAL del cliente con un hook no corre: el `-c` de la app le gana.
    #[test]
    fn un_hooks_path_local_del_cliente_no_le_gana_al_de_la_app() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let data = t.path().join("datos");
        std::fs::create_dir_all(&data).unwrap();
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        let (marca, ruta) = marca_de(&t);
        let propios = t.path().join("hooks-del-cliente");
        std::fs::create_dir_all(&propios).unwrap();
        std::fs::write(
            propios.join("post-index-change"),
            format!("#!/bin/sh\necho x >> '{ruta}'\n"),
        )
        .unwrap();
        g(&r, &["config", "core.hooksPath", propios.to_str().unwrap()]);
        put(&wt, "nuevo.txt", b"n\n");
        let dir = prepare_diff(&data, &data.join("empty-hooks"), &loc, "t-hp").unwrap();
        assert!(
            std::fs::read_to_string(dir.join(DIFF_FILE))
                .unwrap()
                .contains("nuevo.txt")
        );
        assert!(!marca.exists(), "corrió el hook del core.hooksPath local");
        // Control: con git normal, el hooksPath local sí dispara el hook.
        let idx = t.path().join("control.idx");
        let o = git_command(&wt)
            .env("GIT_INDEX_FILE", &idx)
            .args(["read-tree", &loc.base])
            .output()
            .unwrap();
        assert!(o.status.success());
        assert!(marca.exists(), "el control no ejecutó el hook");
    }

    #[test]
    fn los_archivos_nuevos_no_quedan_como_objetos_en_el_git_del_cliente() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let data = t.path().join("datos");
        std::fs::create_dir_all(&data).unwrap();
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        let contenido = b"contenido unico del archivo nuevo 8431\n";
        put(&wt, "sin_seg.txt", contenido);
        let o = git_command(&wt)
            .args(["hash-object", "sin_seg.txt"])
            .output()
            .unwrap();
        let sha = String::from_utf8(o.stdout).unwrap().trim().to_string();
        assert_eq!(sha.len(), 40);
        let existe = |sha: &str| {
            git_command(&loc.root)
                .args(["cat-file", "-e", sha])
                .status()
                .unwrap()
                .success()
        };
        assert!(!existe(&sha));
        prepare_diff(&data, &data.join("empty-hooks"), &loc, "t-o").unwrap();
        assert!(!existe(&sha), "el blob del archivo nuevo se escribió");
        // Y el estado del cliente sigue igual: el archivo nuevo sigue sin seguimiento.
        let o = git_command(&wt)
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "?? sin_seg.txt");
    }
}
