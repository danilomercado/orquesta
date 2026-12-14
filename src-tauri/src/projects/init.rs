//! Inicializar un repo: `git init` + commit inicial vacío, solo sobre una carpeta
//! que `validate` ya clasificó como `no_repo` o `no_commits`. La confirmación
//! explícita la pide la UI; acá se re-valida igual (el front no es de confianza).

use super::{
    AppHandle, Path, PathBuf, Project, ProjectError, RecentLock, blocking, canonical, data_dir,
    git_command, git_error, remember, run, validate,
};
use std::process::Stdio;
use tauri::Manager;

/// Mismo `git_command` que las lecturas, pero con `core.hooksPath` apuntando a
/// `hooks_dir` (carpeta vacía y absoluta): un `.git` ajeno puede traer hooks
/// (`reference-transaction`, `pre-commit`, ...) que serían código ajeno. Stdin
/// vacío. `env` son variables extra (solo para aislar la config en los tests).
fn write_git(
    dir: &Path,
    hooks_dir: &Path,
    env: &[(&str, &str)],
    args: &[&str],
) -> Result<std::process::Output, ProjectError> {
    let hooks = hooks_dir
        .to_str()
        .ok_or_else(|| git_error("ruta de hooks no válida"))?;
    let mut cmd = git_command(dir);
    cmd.arg("-c")
        .arg(format!("core.hooksPath={hooks}"))
        .args(args)
        .stdin(Stdio::null());
    for (k, v) in env {
        cmd.env(k, v);
    }
    run(&mut cmd)
}

fn io_error(message: &str) -> ProjectError {
    ProjectError::Io {
        message: message.into(),
    }
}

fn is_oid(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Salida (recortada) de un comando que debe terminar bien.
fn git_out(
    dir: &Path,
    hooks_dir: &Path,
    env: &[(&str, &str)],
    args: &[&str],
) -> Result<String, ProjectError> {
    let o = write_git(dir, hooks_dir, env, args)?;
    if !o.status.success() {
        return Err(git_error("git falló al crear el commit inicial"));
    }
    String::from_utf8(o.stdout)
        .map(|s| s.trim().to_string())
        .map_err(|_| git_error("respuesta ilegible de git"))
}

/// Falta `user.name` o `user.email`: `git var` sale con error si no puede armar la
/// identidad. Se decide por el código de salida, no por el texto. Ojo:
/// `git_command` quita `GIT_AUTHOR_*`/`GIT_COMMITTER_*` del entorno, así que la
/// identidad por variables de entorno no se ve: tiene que estar en la config.
fn check_identity(dir: &Path, hooks_dir: &Path, env: &[(&str, &str)]) -> Result<(), ProjectError> {
    for var in ["GIT_COMMITTER_IDENT", "GIT_AUTHOR_IDENT"] {
        if !write_git(dir, hooks_dir, env, &["var", var])?
            .status
            .success()
        {
            return Err(ProjectError::GitIdentity);
        }
    }
    Ok(())
}

/// Commit inicial vacío con comandos "plumbing", sin `git commit`: este último
/// refresca el índice (corre filtros `clean` de `.gitattributes`), firma si la
/// config local lo pide (programa externo), incluye lo que haya en el índice y
/// puede lanzar `gc`; en un `.git` ajeno todo eso es código ajeno. Acá: 1) árbol
/// vacío, 2) commit sin padres ni firma, 3) `update-ref` con valor viejo vacío,
/// que solo crea la rama si no existe. El commit inicial NO se firma.
fn commit_inicial(dir: &Path, hooks_dir: &Path, env: &[(&str, &str)]) -> Result<(), ProjectError> {
    let tree = git_out(
        dir,
        hooks_dir,
        env,
        &["hash-object", "-w", "-t", "tree", "--stdin"],
    )?;
    let msg = ["commit-tree", "--no-gpg-sign", "-m", "Commit inicial"];
    let sha = if is_oid(&tree) {
        git_out(dir, hooks_dir, env, &[&msg[..], &[&tree]].concat())?
    } else {
        return Err(git_error("respuesta inesperada de git"));
    };
    if !is_oid(&sha) {
        return Err(git_error("respuesta inesperada de git"));
    }
    if write_git(dir, hooks_dir, env, &["update-ref", "HEAD", &sha, ""])?
        .status
        .success()
    {
        return Ok(());
    }
    // Falló: si ya hay un commit (doble clic, otro proceso), no es un error de git.
    let existe = write_git(
        dir,
        hooks_dir,
        env,
        &["rev-parse", "--verify", "-q", "HEAD"],
    )?
    .status
    .success();
    Err(if existe {
        ProjectError::AlreadyInitialized
    } else {
        git_error("no se pudo crear el commit inicial")
    })
}

/// Lógica del comando, con carpetas y entorno inyectados para probarla.
pub fn init_in(
    data_dir: &Path,
    hooks_dir: &Path,
    lock: &RecentLock,
    path: &str,
    env: &[(&str, &str)],
) -> Result<Project, ProjectError> {
    let need_init = match validate(path) {
        Ok(_) => return Err(ProjectError::AlreadyInitialized),
        Err(ProjectError::NoRepo) => true,
        Err(ProjectError::NoCommits) => false,
        Err(e) => return Err(e),
    };
    // Ya pasó `validate`: la ruta es válida y existe.
    let dir: PathBuf = canonical(Path::new(path))?;
    if !hooks_dir.is_absolute() {
        return Err(io_error("carpeta de hooks no válida"));
    }
    std::fs::create_dir_all(hooks_dir)
        .map_err(|_| io_error("no se pudo crear la carpeta de hooks"))?;
    // Tiene que estar vacía: si no, git correría esos hooks.
    let vacia = std::fs::read_dir(hooks_dir)
        .map_err(|_| io_error("no se pudo leer la carpeta de hooks"))?
        .next()
        .is_none();
    if !vacia {
        return Err(io_error("la carpeta de hooks no está vacía"));
    }
    // Antes de tocar nada: sin identidad no se deja ni un `.git` creado.
    check_identity(&dir, hooks_dir, env)?;
    if need_init
        && !write_git(&dir, hooks_dir, env, &["init", "-q"])?
            .status
            .success()
    {
        return Err(git_error("git init falló"));
    }
    commit_inicial(&dir, hooks_dir, env)?;
    let project = validate(path)?;
    remember(data_dir, lock, &project);
    Ok(project)
}

#[tauri::command]
pub async fn project_init(app: AppHandle, path: String) -> Result<Project, ProjectError> {
    let dir = data_dir(&app)?;
    // La carpeta vacía de hooks vive en la carpeta de datos de la app.
    let hooks = dir.join("empty-hooks");
    blocking(move || init_in(&dir, &hooks, &app.state::<RecentLock>(), &path, &[])).await
}

#[cfg(test)]
mod tests {
    use super::super::recent_in;
    use super::super::testutil::TempDir;
    use super::*;

    /// Identidad y config aisladas: no depende de la máquina que corre el test.
    const CON_IDENTIDAD: [(&str, &str); 6] = [
        ("GIT_CONFIG_GLOBAL", "NUL"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_AUTHOR_NAME", "t"),
        ("GIT_AUTHOR_EMAIL", "t@t"),
        ("GIT_COMMITTER_NAME", "t"),
        ("GIT_COMMITTER_EMAIL", "t@t"),
    ];
    /// Sin identidad, y sin que git la adivine por usuario@equipo.
    const SIN_IDENTIDAD: [(&str, &str); 5] = [
        ("GIT_CONFIG_GLOBAL", "NUL"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "user.useConfigOnly"),
        ("GIT_CONFIG_VALUE_0", "true"),
    ];

    struct Entorno {
        t: TempDir,
        datos: PathBuf,
        hooks: PathBuf,
        lock: RecentLock,
    }

    impl Entorno {
        fn new() -> Self {
            let t = TempDir::new();
            let datos = t.path().join("datos");
            let hooks = datos.join("empty-hooks");
            Self {
                t,
                datos,
                hooks,
                lock: RecentLock::default(),
            }
        }
        fn carpeta(&self, nombre: &str) -> PathBuf {
            let p = self.t.path().join(nombre);
            std::fs::create_dir_all(&p).unwrap();
            p
        }
        fn init(&self, p: &Path, env: &[(&str, &str)]) -> Result<Project, ProjectError> {
            init_in(
                &self.datos,
                &self.hooks,
                &self.lock,
                p.to_str().unwrap(),
                env,
            )
        }
        /// Git de apoyo del test (sin hooksPath propio: corre hooks de verdad).
        fn git(&self, dir: &Path, args: &[&str]) -> std::process::Output {
            let mut c = git_command(dir);
            for (k, v) in CON_IDENTIDAD {
                c.env(k, v);
            }
            c.args(args).output().unwrap()
        }
        fn commits(&self, dir: &Path) -> String {
            let o = self.git(dir, &["rev-list", "--count", "HEAD"]);
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        }
    }

    #[test]
    fn sin_git_queda_con_un_commit_y_se_agrega_a_recientes() {
        let e = Entorno::new();
        let d = e.carpeta("nueva");
        std::fs::write(d.join("secreto.txt"), "no se commitea").unwrap();
        let p = e.init(&d, &CON_IDENTIDAD).unwrap();
        assert_eq!(p.name, "nueva");
        assert_eq!(e.commits(&d), "1");
        assert!(validate(d.to_str().unwrap()).is_ok());
        // El commit es vacío: el archivo del cliente sigue sin versionar.
        let ls = e.git(&d, &["ls-tree", "-r", "--name-only", "HEAD"]);
        assert!(ls.stdout.is_empty());
        assert_eq!(recent_in(&e.datos, &e.lock), vec![p]);
    }

    #[test]
    fn repo_sin_commits_recibe_solo_el_commit() {
        let e = Entorno::new();
        let d = e.carpeta("vacio");
        assert!(e.git(&d, &["init", "-q"]).status.success());
        e.init(&d, &CON_IDENTIDAD).unwrap();
        assert_eq!(e.commits(&d), "1");
    }

    #[test]
    fn proyecto_ya_valido_se_rechaza() {
        let e = Entorno::new();
        let d = e.carpeta("listo");
        e.init(&d, &CON_IDENTIDAD).unwrap();
        assert_eq!(
            e.init(&d, &CON_IDENTIDAD),
            Err(ProjectError::AlreadyInitialized)
        );
        assert_eq!(e.commits(&d), "1");
    }

    #[test]
    fn rechazos_no_tocan_nada() {
        let e = Entorno::new();
        let repo = e.carpeta("repo");
        e.init(&repo, &CON_IDENTIDAD).unwrap();
        // Subcarpeta de un repo.
        let sub = repo.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        assert_eq!(e.init(&sub, &CON_IDENTIDAD), Err(ProjectError::NotRoot));
        assert!(!sub.join(".git").exists());
        // Worktree enlazado.
        let wt = e.t.path().join("wt");
        assert!(
            e.git(
                &repo,
                &["worktree", "add", "-q", "-b", "x", wt.to_str().unwrap()]
            )
            .status
            .success()
        );
        assert_eq!(e.init(&wt, &CON_IDENTIDAD), Err(ProjectError::Worktree));
        assert_eq!(e.commits(&repo), "1");
        // Forma no permitida y ruta inexistente.
        assert_eq!(
            e.init(Path::new(r"\\srv\share"), &CON_IDENTIDAD),
            Err(ProjectError::Unsupported)
        );
        let falta = e.t.path().join("falta");
        assert_eq!(e.init(&falta, &CON_IDENTIDAD), Err(ProjectError::NotFound));
        assert!(!falta.exists());
    }

    #[test]
    fn los_hooks_del_repo_no_corren() {
        let e = Entorno::new();
        let d = e.carpeta("cliente");
        assert!(e.git(&d, &["init", "-q"]).status.success());
        let marcador = d.join("marcador.txt");
        let script = format!(
            "#!/bin/sh\necho x >> '{}'\n",
            marcador.to_str().unwrap().replace('\\', "/")
        );
        for h in [
            "pre-commit",
            "commit-msg",
            "post-commit",
            "reference-transaction",
        ] {
            std::fs::write(d.join(".git").join("hooks").join(h), &script).unwrap();
        }
        e.init(&d, &CON_IDENTIDAD).unwrap();
        assert_eq!(e.commits(&d), "1");
        assert!(!marcador.exists(), "un hook del repo se ejecutó");

        // Control: sin hooksPath propio, esos mismos hooks sí corren (el test no
        // es vacío).
        let o = e.git(&d, &["commit", "-q", "--allow-empty", "-m", "otro"]);
        assert!(o.status.success());
        assert!(marcador.exists(), "el control no ejecutó los hooks");
    }

    #[test]
    fn sin_identidad_da_git_identity() {
        let e = Entorno::new();
        let d = e.carpeta("sin-id");
        assert_eq!(e.init(&d, &SIN_IDENTIDAD), Err(ProjectError::GitIdentity));
        // Sin identidad no se deja ni un `.git` creado.
        assert!(!d.join(".git").exists());
    }

    #[test]
    fn sin_identidad_en_repo_sin_commits_no_crea_commit() {
        let e = Entorno::new();
        let d = e.carpeta("sin-id2");
        assert!(e.git(&d, &["init", "-q"]).status.success());
        assert_eq!(e.init(&d, &SIN_IDENTIDAD), Err(ProjectError::GitIdentity));
        assert_eq!(e.commits(&d), "");
    }

    #[test]
    fn hooks_dir_con_contenido_da_io_sin_tocar_nada() {
        let e = Entorno::new();
        let d = e.carpeta("x");
        std::fs::create_dir_all(&e.hooks).unwrap();
        std::fs::write(e.hooks.join("pre-commit"), "x").unwrap();
        let r = e.init(&d, &CON_IDENTIDAD);
        assert!(matches!(r, Err(ProjectError::Io { .. })));
        assert!(!d.join(".git").exists());
    }

    /// Script `sh` que anota en `marcador` cuando git lo ejecuta.
    fn script_marcador(e: &Entorno, nombre: &str, cuerpo: &str) -> (PathBuf, String) {
        let marcador = e.t.path().join(format!("{nombre}.marca"));
        let m = marcador.to_str().unwrap().replace('\\', "/");
        let script = e.t.path().join(format!("{nombre}.sh"));
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh
echo x >> '{m}'
{cuerpo}
"
            ),
        )
        .unwrap();
        (marcador, script.to_str().unwrap().replace('\\', "/"))
    }

    #[test]
    fn la_firma_gpg_del_repo_no_se_ejecuta_ni_se_firma() {
        let e = Entorno::new();
        let d = e.carpeta("firma");
        assert!(e.git(&d, &["init", "-q"]).status.success());
        let (marca, prog) = script_marcador(&e, "gpg", "exit 1");
        e.git(&d, &["config", "commit.gpgsign", "true"]);
        e.git(&d, &["config", "gpg.program", &prog]);
        e.init(&d, &CON_IDENTIDAD).unwrap();
        assert_eq!(e.commits(&d), "1");
        assert!(!marca.exists(), "se ejecutó el programa de firma del repo");
        // Control: `git commit` con esa config sí lo ejecuta.
        e.git(&d, &["commit", "-q", "--allow-empty", "-m", "otro"]);
        assert!(marca.exists(), "el control no ejecutó el programa de firma");
    }

    #[test]
    fn lo_que_hay_en_el_indice_no_entra_al_commit() {
        let e = Entorno::new();
        let d = e.carpeta("indice");
        assert!(e.git(&d, &["init", "-q"]).status.success());
        std::fs::write(d.join("a.txt"), "contenido").unwrap();
        assert!(e.git(&d, &["add", "a.txt"]).status.success());
        e.init(&d, &CON_IDENTIDAD).unwrap();
        let ls = e.git(&d, &["ls-tree", "-r", "--name-only", "HEAD"]);
        assert!(ls.status.success() && ls.stdout.is_empty());
    }

    #[test]
    fn los_filtros_clean_del_repo_no_se_ejecutan() {
        let e = Entorno::new();
        let d = e.carpeta("filtro");
        assert!(e.git(&d, &["init", "-q"]).status.success());
        std::fs::write(d.join("a.txt"), "uno").unwrap();
        assert!(e.git(&d, &["add", "a.txt"]).status.success());
        // Recién ahora se arma el filtro y se reescribe el archivo (mismo tamaño,
        // otra fecha): refrescar el índice obligaría a correr `clean`.
        let (marca, prog) = script_marcador(&e, "clean", "cat");
        std::fs::write(
            d.join(".gitattributes"),
            "a.txt filter=x
",
        )
        .unwrap();
        e.git(&d, &["config", "filter.x.clean", &format!("sh '{prog}'")]);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(d.join("a.txt"), "dos").unwrap();
        e.init(&d, &CON_IDENTIDAD).unwrap();
        assert_eq!(e.commits(&d), "1");
        assert!(!marca.exists(), "se ejecutó un filtro clean del repo");
        // Control: `git status` refresca el índice y ejecuta el filtro.
        e.git(&d, &["status", "-s"]);
        assert!(marca.exists(), "el control no ejecutó el filtro");
    }

    #[test]
    fn dos_inicializaciones_seguidas_una_ok_y_una_already_initialized() {
        let e = Entorno::new();
        let d = e.carpeta("doble");
        assert!(e.git(&d, &["init", "-q"]).status.success());
        assert!(e.init(&d, &CON_IDENTIDAD).is_ok());
        assert_eq!(
            e.init(&d, &CON_IDENTIDAD),
            Err(ProjectError::AlreadyInitialized)
        );
        assert_eq!(e.commits(&d), "1");
    }

    #[test]
    fn update_ref_que_pierde_la_carrera_da_already_initialized() {
        let e = Entorno::new();
        let d = e.carpeta("carrera");
        assert!(e.git(&d, &["init", "-q"]).status.success());
        std::fs::create_dir_all(&e.hooks).unwrap();
        // Dos commits iniciales sobre el mismo repo sin commits: el segundo
        // encuentra la rama ya creada.
        assert_eq!(commit_inicial(&d, &e.hooks, &CON_IDENTIDAD), Ok(()));
        assert_eq!(
            commit_inicial(&d, &e.hooks, &CON_IDENTIDAD),
            Err(ProjectError::AlreadyInitialized)
        );
        assert_eq!(e.commits(&d), "1");
    }

    #[test]
    fn hooks_dir_relativo_o_imposible_da_io() {
        let e = Entorno::new();
        let d = e.carpeta("x");
        let r = init_in(
            &e.datos,
            Path::new("relativa"),
            &e.lock,
            d.to_str().unwrap(),
            &[],
        );
        assert!(matches!(r, Err(ProjectError::Io { .. })));
        let archivo = e.t.path().join("archivo");
        std::fs::write(&archivo, "x").unwrap();
        let r = init_in(
            &e.datos,
            &archivo.join("h"),
            &e.lock,
            d.to_str().unwrap(),
            &[],
        );
        assert!(matches!(r, Err(ProjectError::Io { .. })));
        assert!(!d.join(".git").exists());
    }
}
