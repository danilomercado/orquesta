//! Abrir un proyecto: validar la carpeta (existe, es la raíz de un repo git con al
//! menos un commit, no es un worktree enlazado) y llevar la lista de recientes.
//! Nada de contenido de archivos.

pub mod init;
pub mod pick;
mod recent;
pub(crate) use recent::atomic_write;
pub mod team;

use serde::Serialize;
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::Command;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

/// Proyecto ya validado. Lo que Rust le serializa al front.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Project {
    pub path: String,
    pub name: String,
}

/// Por qué no se pudo abrir. Enum etiquetado: serde agrega el campo `kind` con el
/// nombre de la variante, p. ej. `{"kind":"git_error","message":"..."}`. El front
/// decide por `kind` (`no_repo`/`no_commits` ofrecen `git init`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProjectError {
    NotFound,
    NotDir,
    NoRepo,
    NoCommits,
    GitMissing,
    /// Ruta que no se acepta (no es de disco local, relativa o no UTF-8).
    Unsupported,
    /// La carpeta está dentro de un repo pero no es su raíz (no se devuelve la
    /// ruta del padre).
    NotRoot,
    /// Worktree enlazado (`git worktree add`): no se abre como proyecto.
    Worktree,
    /// `project_init` sobre un proyecto que ya es válido.
    AlreadyInitialized,
    /// git no tiene `user.name`/`user.email` para hacer el commit inicial.
    GitIdentity,
    GitError {
        message: String,
    },
    /// El equipo no cumple las reglas; `reason` es un código fijo (nunca texto
    /// del usuario).
    InvalidTeam {
        reason: team::TeamReason,
    },
    Io {
        message: String,
    },
}

/// Serializa leer-modificar-escribir de `recent.json` (estado de Tauri).
#[derive(Default)]
pub struct RecentLock(Mutex<()>);

/// Serializa leer-modificar-escribir de `teams.json` (estado de Tauri).
#[derive(Default)]
pub struct TeamLock(Mutex<()>);

/// Valida la FORMA de la ruta sin tocar el disco: solo UTF-8, absoluta y con
/// letra de unidad (`C:\` o `\\?\C:\`). Una ruta UNC (`\\srv\share`) haría que
/// Windows abra una conexión SMB y envíe las credenciales NTLM del usuario;
/// `\\.\pipe\x` abre dispositivos; una relativa se resolvería contra el cwd.
pub(crate) fn check_shape(p: &Path) -> Result<(), ProjectError> {
    if p.to_str().is_none() || !p.is_absolute() {
        return Err(ProjectError::Unsupported);
    }
    match p.components().next() {
        Some(Component::Prefix(pc))
            if matches!(pc.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) =>
        {
            Ok(())
        }
        _ => Err(ProjectError::Unsupported),
    }
}

/// Canonicalizar resuelve `..`, `.`, enlaces y mayúsculas. En Windows devuelve
/// rutas "verbatim" (`\\?\C:\...`); se les quita el prefijo para que git y la UI
/// vean `C:\...`. Si el resultado no es de disco (p. ej. un enlace a una UNC) se
/// rechaza: no hay forma simple y segura de normalizarlo (sin crate `dunce`).
fn strip_verbatim(p: &Path) -> Result<PathBuf, ProjectError> {
    let s = p.to_str().ok_or(ProjectError::Unsupported)?;
    let Some(rest) = s.strip_prefix(r"\\?\") else {
        return Ok(p.to_path_buf());
    };
    let b = rest.as_bytes();
    let es_disco = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    if es_disco {
        Ok(PathBuf::from(rest))
    } else {
        Err(ProjectError::Unsupported)
    }
}

pub(crate) fn canonical(p: &Path) -> Result<PathBuf, ProjectError> {
    let c = std::fs::canonicalize(p).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => ProjectError::NotFound,
        _ => ProjectError::Io {
            message: "no se pudo leer la carpeta".into(),
        },
    })?;
    strip_verbatim(&c)
}

pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    match (a.to_str(), b.to_str()) {
        (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
        _ => false,
    }
}

/// Único lugar donde se arma un `git`. Args separados (sin shell): la ruta nunca
/// se interpreta como comando. Se quitan TODAS las variables `GIT_*` heredadas
/// (`GIT_DIR`, `GIT_WORK_TREE`, ... desviarían a git a otro repo) y se fijan solo
/// las nuestras: `LC_ALL=C` (mensajes en inglés) y `GIT_TERMINAL_PROMPT=0` (no
/// pedir datos). La config global del usuario sí se lee.
///
/// Se desactiva `fsmonitor` (puede lanzar un proceso según la config del repo).
/// Los comandos de lectura (`rev-parse`) no corren hooks. Los que sí pueden
/// (`commit`) usan `init::write_git`, que además apunta `core.hooksPath` a una
/// carpeta vacía.
///
/// Si `dir` es un worktree de tarea (`.claude/worktrees/<x>`) se fija
/// `GIT_CEILING_DIRECTORIES` a la carpeta `worktrees`: sin `<x>/.git`, git falla en
/// vez de subir hasta el repo de la raíz y operar sobre él.
pub(crate) fn git_command(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().to_ascii_uppercase().starts_with("GIT_") {
            cmd.env_remove(&k);
        }
    }
    cmd.arg("-C")
        .arg(dir)
        .args(["-c", "core.fsmonitor=false"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C");
    if let Some(ceiling) = worktrees_dir(dir) {
        cmd.env("GIT_CEILING_DIRECTORIES", ceiling);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// `<raíz>\.claude\worktrees` si `dir` está literalmente debajo (es un worktree de tarea).
fn worktrees_dir(dir: &Path) -> Option<&Path> {
    let parent = dir.parent()?;
    let claude = parent.parent()?;
    let is = |p: &Path, name: &str| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    };
    (is(parent, "worktrees") && is(claude, ".claude")).then_some(parent)
}

/// Lanza el comando y distingue "git no está instalado" del resto.
pub(crate) fn run(cmd: &mut Command) -> Result<std::process::Output, ProjectError> {
    cmd.output().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => ProjectError::GitMissing,
        _ => ProjectError::GitError {
            message: "no se pudo ejecutar git".into(),
        },
    })
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> Result<std::process::Output, ProjectError> {
    run(git_command(dir).args(args))
}

fn git_error(message: &str) -> ProjectError {
    ProjectError::GitError {
        message: message.into(),
    }
}

/// Exactamente tres líneas, cada una una ruta absoluta de disco. Un git anterior
/// a 2.31 no conoce `--path-format=absolute` y lo imprime como primera línea:
/// no pasa `check_shape` y se avisa con un error claro.
fn parse_rev_parse(text: &str) -> Result<[&str; 3], ProjectError> {
    let lines: Vec<&str> = text.lines().collect();
    let Ok(arr) = <[&str; 3]>::try_from(lines) else {
        return Err(git_error(MSG_GIT_VIEJO));
    };
    for l in arr {
        if check_shape(Path::new(l)).is_err() {
            return Err(git_error(MSG_GIT_VIEJO));
        }
    }
    Ok(arr)
}

const MSG_GIT_VIEJO: &str = "Respuesta inesperada de git (¿versión anterior a 2.31?)";

/// Valida `path` y devuelve el proyecto (la carpeta elegida, que debe ser la
/// raíz del repo).
pub fn validate(path: &str) -> Result<Project, ProjectError> {
    check_shape(Path::new(path))?;
    let dir = canonical(Path::new(path))?;
    if !dir.is_dir() {
        return Err(ProjectError::NotDir);
    }
    let out = git(
        &dir,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-dir",
            "--git-common-dir",
        ],
    )?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        // La decisión no depende del texto de git (salvo el aviso de confianza,
        // que solo cambia el mensaje). Si `--git-dir` funciona, la carpeta está
        // dentro de un repo (p. ej. `repo\.git`, `repo\.git\refs` o un repo bare,
        // que no tiene carpeta de trabajo): `not_root`, nunca `git init` ahí.
        // Sin `.git` y sin repo alrededor, no es un repo; con `.git` pero git
        // falla (roto, huérfano) es un error, tampoco `git init`.
        return Err(if err.contains("dubious ownership") {
            git_error("git no confía en esta carpeta (safe.directory)")
        } else if git(&dir, &["rev-parse", "--git-dir"])?.status.success() {
            ProjectError::NotRoot
        } else if std::fs::symlink_metadata(dir.join(".git")).is_err() {
            ProjectError::NoRepo
        } else {
            git_error("git no pudo leer el repositorio")
        });
    }
    let text =
        String::from_utf8(out.stdout).map_err(|_| git_error("git devolvió una ruta ilegible"))?;
    let [top, git_dir, common] = parse_rev_parse(&text)?;
    // Git imprime con `/`; se canonicaliza todo para comparar en un mismo formato.
    if !same_path(&canonical(Path::new(top))?, &dir) {
        return Err(ProjectError::NotRoot);
    }
    // En un worktree enlazado el git-dir (`.git/worktrees/x`) difiere del común.
    if !same_path(
        &canonical(Path::new(git_dir))?,
        &canonical(Path::new(common))?,
    ) {
        return Err(ProjectError::Worktree);
    }
    if !git(&dir, &["rev-parse", "--verify", "HEAD"])?
        .status
        .success()
    {
        return Err(ProjectError::NoCommits);
    }
    let path = dir.to_str().ok_or(ProjectError::Unsupported)?.to_string();
    Ok(Project {
        name: name_of(&path),
        path,
    })
}

/// Carpeta `.git` común del repo de una raíz ya validada. Suele ser `<raíz>/.git`,
/// pero puede estar fuera de la raíz (`.git` como archivo `gitdir:`, submódulos).
/// Pasa por `check_shape` y se canonicaliza, como en `validate`.
pub(crate) fn git_common_dir(root: &Path) -> Result<PathBuf, ProjectError> {
    let out = git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    if !out.status.success() {
        return Err(git_error("git no pudo leer el repositorio"));
    }
    let text =
        String::from_utf8(out.stdout).map_err(|_| git_error("git devolvió una ruta ilegible"))?;
    let line = text.trim_end_matches(['\r', '\n']);
    check_shape(Path::new(line)).map_err(|_| git_error(MSG_GIT_VIEJO))?;
    canonical(Path::new(line))
}

/// ¿Está ocupado el nombre de rama `branch`? Sí si existe la rama (por código de
/// salida de `show-ref`: 0 existe, 1 no, otro es un fallo) o si hay alguna rama
/// debajo (`branch/otra`): git no puede crear `foo` si existe `foo/bar`.
/// `branch` va como argumento aparte, nunca por un shell.
pub(crate) fn branch_exists(root: &Path, branch: &str) -> Result<bool, ProjectError> {
    let r = format!("refs/heads/{branch}");
    match git(root, &["show-ref", "--verify", "--quiet", &r])?
        .status
        .code()
    {
        Some(0) => return Ok(true),
        Some(1) => {}
        _ => return Err(git_error("git no pudo leer las ramas")),
    }
    let under = format!("{r}/");
    let out = git(
        root,
        &["for-each-ref", "--count=1", "--format=%(refname)", &under],
    )?;
    if !out.status.success() {
        return Err(git_error("git no pudo leer las ramas"));
    }
    Ok(!out.stdout.trim_ascii().is_empty())
}

fn name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

fn to_project(e: recent::Entry) -> Project {
    Project {
        name: name_of(&e.path),
        path: e.path,
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Valida y, si es válido, intenta registrarlo en recientes. Separado del comando
/// para probarlo con una carpeta de datos temporal.
fn open_in(data_dir: &Path, lock: &RecentLock, path: &str) -> Result<Project, ProjectError> {
    let project = validate(path)?;
    remember(data_dir, lock, &project);
    Ok(project)
}

fn remember(data_dir: &Path, lock: &RecentLock, project: &Project) {
    let _g = lock.0.lock().unwrap_or_else(|e| e.into_inner());
    // Si no se puede guardar recientes se ignora el error a propósito: el
    // proyecto es válido y abrirlo es lo que pidió el usuario; la lista de
    // recientes es una comodidad (y no hay log donde dejar el motivo sin rutas).
    let _ = recent::add(data_dir, &project.path, now_secs());
}

fn recent_in(data_dir: &Path, lock: &RecentLock) -> Vec<Project> {
    let _g = lock.0.lock().unwrap_or_else(|e| e.into_inner());
    recent::load(data_dir).into_iter().map(to_project).collect()
}

pub(crate) fn data_dir(app: &AppHandle) -> Result<PathBuf, ProjectError> {
    app.path().app_data_dir().map_err(|_| ProjectError::Io {
        message: "no se encontró la carpeta de datos de la app".into(),
    })
}

/// Corre trabajo bloqueante (git, disco) fuera del hilo principal.
async fn blocking<T, F>(f: F) -> Result<T, ProjectError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ProjectError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|_| ProjectError::Io {
            message: "tarea interrumpida".into(),
        })?
}

#[tauri::command]
pub async fn project_open(app: AppHandle, path: String) -> Result<Project, ProjectError> {
    let dir = data_dir(&app)?;
    blocking(move || open_in(&dir, &app.state::<RecentLock>(), &path)).await
}

#[tauri::command]
pub async fn project_recent(app: AppHandle) -> Result<Vec<Project>, ProjectError> {
    let dir = data_dir(&app)?;
    blocking(move || Ok(recent_in(&dir, &app.state::<RecentLock>()))).await
}

#[cfg(test)]
pub(crate) mod testutil {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    static N: AtomicU32 = AtomicU32::new(0);

    /// Carpeta temporal única (pid + contador) que se borra al soltarla.
    pub struct TempDir(PathBuf);

    impl TempDir {
        pub fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "orquesta-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&p).unwrap();
            // Canónica: así las comparaciones no dependen de alias de ruta.
            Self(super::canonical(&p).unwrap())
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::TempDir;
    use super::*;

    /// Git de los tests: el mismo constructor que producción, pero aislado de la
    /// config global y del sistema, y sin firma de commits.
    fn run_git(dir: &Path, args: &[&str]) {
        let st = git_command(dir)
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(st.status.success(), "git {args:?} falló");
    }

    fn repo(t: &TempDir, name: &str, commit: bool) -> PathBuf {
        let p = t.path().join(name);
        std::fs::create_dir_all(&p).unwrap();
        run_git(&p, &["init", "-q"]);
        if commit {
            run_git(&p, &["commit", "-q", "--allow-empty", "-m", "init"]);
        }
        p
    }

    fn s(p: &Path) -> &str {
        p.to_str().unwrap()
    }

    #[test]
    fn ruta_inexistente() {
        let t = TempDir::new();
        assert_eq!(
            validate(s(&t.path().join("nada"))),
            Err(ProjectError::NotFound)
        );
    }

    #[test]
    fn archivo_no_es_carpeta() {
        let t = TempDir::new();
        let f = t.path().join("a.txt");
        std::fs::write(&f, "x").unwrap();
        assert_eq!(validate(s(&f)), Err(ProjectError::NotDir));
    }

    #[test]
    fn carpeta_sin_git() {
        let t = TempDir::new();
        let d = t.path().join("plana");
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(validate(s(&d)), Err(ProjectError::NoRepo));
    }

    #[test]
    fn dot_git_roto_es_git_error_no_no_repo() {
        let t = TempDir::new();
        let d = t.path().join("roto");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(".git"), "gitdir: ./no-existe").unwrap();
        assert!(matches!(
            validate(s(&d)),
            Err(ProjectError::GitError { .. })
        ));
    }

    #[test]
    fn dentro_de_dot_git_o_repo_bare_no_es_no_repo() {
        let t = TempDir::new();
        let r = repo(&t, "r", true);
        assert_eq!(validate(s(&r.join(".git"))), Err(ProjectError::NotRoot));
        assert_eq!(
            validate(s(&r.join(".git").join("refs"))),
            Err(ProjectError::NotRoot)
        );
        let b = t.path().join("bare");
        std::fs::create_dir_all(&b).unwrap();
        run_git(&b, &["init", "-q", "--bare"]);
        assert_eq!(validate(s(&b)), Err(ProjectError::NotRoot));
    }

    #[test]
    fn salida_de_git_viejo_da_error_claro() {
        let malo = Err(git_error(MSG_GIT_VIEJO));
        let viejo = "--path-format=absolute
C:/a
C:/a/.git
C:/a/.git
";
        assert_eq!(parse_rev_parse(viejo), malo);
        assert_eq!(
            parse_rev_parse(
                "C:/a
C:/a/.git
"
            ),
            malo
        );
        assert_eq!(
            parse_rev_parse(
                "rel
C:/a/.git
C:/a/.git
"
            ),
            malo
        );
        assert_eq!(
            parse_rev_parse(
                "C:/a
C:/a/.git
C:/a/.git
"
            ),
            Ok(["C:/a", "C:/a/.git", "C:/a/.git"])
        );
    }

    #[test]
    fn repo_sin_commits() {
        let t = TempDir::new();
        let r = repo(&t, "vacio", false);
        assert_eq!(validate(s(&r)), Err(ProjectError::NoCommits));
    }

    #[test]
    fn repo_valido() {
        let t = TempDir::new();
        let r = repo(&t, "mi-app", true);
        let p = validate(s(&r)).unwrap();
        assert_eq!(p.name, "mi-app");
        assert_eq!(p.path, r.to_string_lossy());
        assert!(!p.path.starts_with(r"\\?\"));
    }

    #[test]
    fn subcarpeta_de_repo_es_not_root() {
        let t = TempDir::new();
        let r = repo(&t, "raiz", true);
        let sub = r.join("src").join("hondo");
        std::fs::create_dir_all(&sub).unwrap();
        assert_eq!(validate(s(&sub)), Err(ProjectError::NotRoot));
    }

    #[test]
    fn carpeta_sin_git_dentro_de_un_repo_es_not_root() {
        let t = TempDir::new();
        let r = repo(&t, "padre", true);
        let hija = r.join("hija");
        std::fs::create_dir_all(&hija).unwrap();
        assert_eq!(validate(s(&hija)), Err(ProjectError::NotRoot));
    }

    #[test]
    fn worktree_enlazado_se_rechaza() {
        let t = TempDir::new();
        let r = repo(&t, "main", true);
        let wt = t.path().join("wt");
        run_git(&r, &["worktree", "add", "-q", "-b", "rama", s(&wt)]);
        assert_eq!(validate(s(&wt)), Err(ProjectError::Worktree));
        // El repo principal sigue siendo válido.
        assert!(validate(s(&r)).is_ok());
    }

    #[test]
    fn ruta_con_punto_punto_resuelve() {
        let t = TempDir::new();
        let r = repo(&t, "dos", true);
        std::fs::create_dir_all(r.join("a")).unwrap();
        let raro = r.join("a").join("..").join("a").join("..");
        let p = validate(s(&raro)).unwrap();
        assert_eq!(p.path, r.to_string_lossy());
    }

    #[test]
    fn formas_de_ruta_no_soportadas_sin_tocar_el_disco() {
        for ruta in [
            r"\\srv\share",
            r"\\srv\share\carpeta",
            r"\\.\pipe\x",
            r"\\?\UNC\srv\share",
            "relativa",
            "CON",
            r"C:relativa-a-unidad",
            r"\sin-unidad",
            "",
        ] {
            assert_eq!(validate(ruta), Err(ProjectError::Unsupported), "{ruta}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn ruta_no_utf8_se_rechaza() {
        use std::os::windows::ffi::OsStringExt;
        let wide: Vec<u16> = r"C:\x".encode_utf16().chain([0xD800]).collect();
        let p = PathBuf::from(std::ffi::OsString::from_wide(&wide));
        assert_eq!(check_shape(&p), Err(ProjectError::Unsupported));
    }

    #[test]
    fn forma_acepta_disco_y_verbatim_disco() {
        assert_eq!(check_shape(Path::new(r"C:\Users\x")), Ok(()));
        assert_eq!(check_shape(Path::new(r"\\?\C:\Users\x")), Ok(()));
    }

    #[test]
    fn strip_verbatim_casos() {
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\C:\Users\x")),
            Ok(PathBuf::from(r"C:\Users\x"))
        );
        assert_eq!(
            strip_verbatim(Path::new(r"C:\ya\normal")),
            Ok(PathBuf::from(r"C:\ya\normal"))
        );
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\UNC\srv\share")),
            Err(ProjectError::Unsupported)
        );
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\Volume{1234}\x")),
            Err(ProjectError::Unsupported)
        );
    }

    #[test]
    fn open_in_registra_en_recientes_solo_si_es_valido() {
        let t = TempDir::new();
        let datos = t.path().join("datos");
        let lock = RecentLock::default();
        let r = repo(&t, "ok", true);
        let vacio = repo(&t, "vacio", false);
        assert!(open_in(&datos, &lock, s(&vacio)).is_err());
        assert!(recent_in(&datos, &lock).is_empty());
        let p = open_in(&datos, &lock, s(&r)).unwrap();
        assert_eq!(recent_in(&datos, &lock), vec![p]);
    }

    #[test]
    fn open_in_devuelve_el_proyecto_aunque_falle_guardar_recientes() {
        let t = TempDir::new();
        let datos = t.path().join("datos");
        std::fs::write(&datos, "x").unwrap(); // archivo, no carpeta
        let r = repo(&t, "ok", true);
        let p = open_in(&datos, &RecentLock::default(), s(&r)).unwrap();
        assert_eq!(p.name, "ok");
    }

    #[test]
    fn json_exacto_de_project() {
        let v = serde_json::to_value(Project {
            path: "C:\\p".into(),
            name: "p".into(),
        })
        .unwrap();
        let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["name", "path"]);
    }

    #[test]
    fn json_exacto_de_project_error() {
        let simples = [
            (ProjectError::NotFound, "not_found"),
            (ProjectError::NotDir, "not_dir"),
            (ProjectError::NoRepo, "no_repo"),
            (ProjectError::NoCommits, "no_commits"),
            (ProjectError::GitMissing, "git_missing"),
            (ProjectError::Unsupported, "unsupported"),
            (ProjectError::NotRoot, "not_root"),
            (ProjectError::Worktree, "worktree"),
            (ProjectError::AlreadyInitialized, "already_initialized"),
            (ProjectError::GitIdentity, "git_identity"),
        ];
        for (e, kind) in simples {
            let v = serde_json::to_value(e).unwrap();
            assert_eq!(v, serde_json::json!({ "kind": kind }));
        }
        let g = serde_json::to_value(ProjectError::GitError {
            message: "m".into(),
        })
        .unwrap();
        assert_eq!(
            g,
            serde_json::json!({ "kind": "git_error", "message": "m" })
        );
        let i = serde_json::to_value(ProjectError::Io {
            message: "m".into(),
        })
        .unwrap();
        assert_eq!(i, serde_json::json!({ "kind": "io", "message": "m" }));
    }
}
