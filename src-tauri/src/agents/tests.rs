use super::audit_run::{
    AuditRequest, AuditStartError, AuditStarted, REAL, Seams, start_audit, start_audit_with,
};
use super::*;
use crate::git::actions::ProjectLocks;
use crate::git::changes::ChangesError;
use crate::git::changes::tests::setup as setup_wt;
use crate::hooks::AuditReserveError;
use crate::projects::testutil::TempDir;
use std::ffi::OsString;
use std::process::Command;
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Repo git real con un commit, aislado de la config global.
fn repo(t: &TempDir) -> PathBuf {
    let dir = t.path().join("repo");
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    git(&dir, &["commit", "-q", "--allow-empty", "-m", "x"]);
    dir
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?} falló");
}

/// Ruta de `argv_echo.exe`. `cargo test` completo ya compila los ejemplos, pero
/// `cargo test --lib` no: en ese caso se compila una sola vez acá.
fn argv_echo() -> PathBuf {
    static BUILD: std::sync::Once = std::sync::Once::new();
    let exe = std::env::current_exe().unwrap();
    let echo = exe
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("examples")
        .join("argv_echo.exe");
    BUILD.call_once(|| {
        if !echo.is_file() {
            let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
            let st = Command::new(cargo)
                .args(["build", "--example", "argv_echo", "--manifest-path"])
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
                .status()
                .unwrap();
            assert!(st.success(), "no se pudo compilar argv_echo");
        }
    });
    assert!(echo.is_file(), "falta {echo:?}");
    echo
}

/// Carpeta con un `claude.exe` que NO es el real: es `argv_echo` copiado.
fn fake_claude_dir(t: &TempDir) -> PathBuf {
    let dir = t.path().join("bin");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(argv_echo(), dir.join("claude.exe")).unwrap();
    dir
}

fn path_env(dir: &Path) -> OsString {
    std::env::join_paths([dir]).unwrap()
}

fn req<'a>(path: &'a str, prompt: &'a str, dev_id: &'a str) -> TaskRequest<'a> {
    TaskRequest {
        path,
        prompt,
        dev_id,
        rows: 24,
        cols: 500,
    }
}

fn channel() -> (
    impl Fn(PtyEvent) -> bool + Send + Sync,
    mpsc::Receiver<PtyEvent>,
) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    (move |ev| tx.lock().unwrap().send(ev).is_ok(), rx)
}

/// Quita secuencias CSI (`ESC [ ... letra`) y OSC (`ESC ] ... BEL|ESC \`).
fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('[') => {
                for n in it.by_ref() {
                    if ('@'..='~').contains(&n) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(n) = it.next() {
                    if n == '\x07' || (n == '\x1b' && it.next() == Some('\\')) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Espera el `Exit` y devuelve los `[[hex]]` impresos por `argv_echo`, ya
/// decodificados: el primero es el cwd y el resto los argumentos.
fn echoed(m: &PtyManager, id: &str, rx: &mpsc::Receiver<PtyEvent>) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let (mut out, mut replied, mut exited) = (String::new(), false, false);
    while Instant::now() < deadline && !exited {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(PtyEvent::Data { data }) => {
                out.push_str(&data);
                if !replied && out.contains("\x1b[6n") {
                    replied = true;
                    m.write(id, "\x1b[1;1R").unwrap();
                }
            }
            Ok(PtyEvent::Exit { .. }) => exited = true,
            Err(_) => {}
        }
    }
    assert!(exited, "no llegó Exit; salida: {out:?}");
    let clean = strip_ansi(&out);
    assert!(clean.contains("FIN"), "salida incompleta: {clean:?}");
    let mut res = Vec::new();
    let mut rest = clean.as_str();
    while let Some(i) = rest.find("[[") {
        let after = &rest[i + 2..];
        let j = after.find("]]").expect("falta ]]");
        // ConPTY puede partir una línea larga: se descartan los saltos de dentro.
        let digits: String = after[..j]
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .collect();
        let hex: Vec<u8> = (0..digits.len() / 2)
            .map(|k| u8::from_str_radix(&digits[2 * k..2 * k + 2], 16).unwrap())
            .collect();
        res.push(String::from_utf8(hex).unwrap());
        rest = &after[j + 2..];
    }
    res
}

fn strs(a: &[OsString]) -> Vec<String> {
    a.iter().map(|s| s.to_string_lossy().into_owned()).collect()
}

fn dev() -> team::TeamMember {
    team::default_team().remove(0)
}

#[test]
fn el_argv_llega_intacto_por_portable_pty() {
    let t = TempDir::new();
    let claude = fake_claude_dir(&t).join("claude.exe");
    let prompts = [
        r#"di "hola" y chau"#,
        r#"con \"escape\" doble"#,
        r#"barras \\"antes de comillas"#,
        r"termina en barra\",
        r#"ruta "C:\dir con espacios\" fin"#,
        "a & b | %PATH% ^ < > ( ) ! ; ,",
        "linea1\nlinea2",
        "linea1\r\nlinea2",
        "col1\tcol2",
        "--no-soy-opcion -x",
        "ñandú 😀 áé",
    ];
    let m = PtyManager::default();
    for p in prompts {
        let args =
            command::build_args(&dev(), "mi-slug", Path::new(r"C:\d\hooks\t-1.json"), p).unwrap();
        let (cb, rx) = channel();
        let launch = Launch {
            program: claude.clone(),
            args: args.clone(),
            cwd: Some(t.path().to_path_buf()),
            env: claude_env(std::env::vars_os()),
            on_end: None,
        };
        let id = m.open_claude(24, 500, launch, cb).unwrap();
        let got = echoed(&m, &id, &rx);
        assert_eq!(got[0], t.path().to_str().unwrap(), "cwd");
        assert_eq!(got[1..], strs(&args)[..], "prompt {p:?}");
    }
}

#[test]
fn no_se_lanza_un_programa_que_no_es_claude_exe() {
    let t = TempDir::new();
    let dir = fake_claude_dir(&t);
    std::fs::write(dir.join("claude.cmd"), "@echo off\r\n").unwrap();
    std::fs::write(dir.join("otro.exe"), "x").unwrap();
    let m = PtyManager::default();
    let casos = [
        dir.join("claude.cmd"),
        dir.join("otro.exe"),
        dir.join("no-existe").join("claude.exe"),
        dir.join("claude-fantasma.exe"),
        dir.clone(), // una carpeta
        PathBuf::from("claude.exe"),
        PathBuf::from(r"bin\claude.exe"),
        PathBuf::from(r"\\srv\share\claude.exe"),
    ];
    for program in casos {
        let (cb, rx) = channel();
        let launch = Launch {
            program: program.clone(),
            args: vec!["x".into()],
            cwd: None,
            env: Vec::new(),
            on_end: None,
        };
        assert!(m.open_claude(24, 80, launch, cb).is_err(), "{program:?}");
        // Nada se lanzó: el canal se cierra sin un solo evento.
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    }
}

fn start(
    m: &PtyManager,
    t: &TempDir,
    r: &Path,
    prompt: &str,
    dev_id: &str,
) -> (Result<TaskStarted, TaskError>, mpsc::Receiver<PtyEvent>) {
    start_reg(m, &SlugRegistry::default(), t, r, prompt, dev_id)
}

fn start_reg(
    m: &PtyManager,
    reg: &SlugRegistry,
    t: &TempDir,
    r: &Path,
    prompt: &str,
    dev_id: &str,
) -> (Result<TaskStarted, TaskError>, mpsc::Receiver<PtyEvent>) {
    start_with(m, &new_hooks(), reg, t, r, prompt, dev_id)
}

fn new_hooks() -> Arc<Hooks> {
    Arc::new(Hooks::start(|_| {}).unwrap())
}

fn start_with(
    m: &PtyManager,
    hooks: &Arc<Hooks>,
    reg: &SlugRegistry,
    t: &TempDir,
    r: &Path,
    prompt: &str,
    dev_id: &str,
) -> (Result<TaskStarted, TaskError>, mpsc::Receiver<PtyEvent>) {
    let (cb, rx) = channel();
    let env = path_env(&fake_claude_dir_once(t));
    let res = start_task(
        m,
        hooks,
        &t.path().join("datos"),
        Some(&env),
        reg,
        &req(r.to_str().unwrap(), prompt, dev_id),
        cb,
    );
    (res, rx)
}

fn fake_claude_dir_once(t: &TempDir) -> PathBuf {
    let dir = t.path().join("bin");
    if dir.join("claude.exe").is_file() {
        dir
    } else {
        fake_claude_dir(t)
    }
}

fn exclude_text(r: &Path) -> String {
    std::fs::read_to_string(r.join(".git").join("info").join("exclude")).unwrap_or_default()
}

#[test]
fn task_start_completo_con_un_claude_de_mentira() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let reg = SlugRegistry::default();
    let (res, rx) = start_with(
        &m,
        &hooks,
        &reg,
        &t,
        &r,
        "  Arreglar el login & más  ",
        "a1",
    );
    let ok = res.unwrap();
    assert_eq!(ok.slug, "arreglar-el-login-mas");
    assert!(ok.pty_id.starts_with("pty-"));
    assert!(exclude_text(&r).lines().any(|l| l == ".claude/worktrees/"));
    let got = echoed(&m, &ok.pty_id, &rx);
    assert_eq!(got[0], r.to_str().unwrap(), "cwd = raíz del proyecto");
    let settings =
        t.path()
            .join("datos")
            .join("hooks")
            .join(format!("{}-{}.json", hooks.nonce(), ok.task_id));
    let esperado =
        command::build_args(&dev(), &ok.slug, &settings, "Arreglar el login & más").unwrap();
    assert_eq!(got[1..], strs(&esperado)[..]);
    // No se tocó `.gitignore` ni `.claude/`.
    assert!(!r.join(".gitignore").exists());
    assert!(!r.join(".claude").exists());
}

#[test]
fn slug_unico_con_carpeta_o_rama_existente() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    std::fs::create_dir_all(r.join(".claude").join("worktrees").join("tarea-x")).unwrap();
    let (res, rx) = start(&m, &t, &r, "tarea x", "a1");
    let ok = res.unwrap();
    assert_eq!(ok.slug, "tarea-x-2");
    echoed(&m, &ok.pty_id, &rx);

    git(&r, &["branch", "worktree-otra-y"]);
    let (res, rx) = start(&m, &t, &r, "otra y", "a1");
    let ok = res.unwrap();
    assert_eq!(ok.slug, "otra-y-2");
    echoed(&m, &ok.pty_id, &rx);
}

#[test]
fn sin_claude_no_se_toca_el_exclude() {
    let t = TempDir::new();
    let r = repo(&t);
    let antes = exclude_text(&r);
    let vacio = t.path().join("vacio");
    std::fs::create_dir_all(&vacio).unwrap();
    let (cb, _rx) = channel();
    let m = PtyManager::default();
    let err = start_task(
        &m,
        &new_hooks(),
        &t.path().join("datos"),
        Some(&path_env(&vacio)),
        &SlugRegistry::default(),
        &req(r.to_str().unwrap(), "hola", "a1"),
        cb,
    )
    .unwrap_err();
    assert_eq!(err, TaskError::ClaudeMissing);
    assert_eq!(exclude_text(&r), antes);
    assert!(!antes.contains(".claude/worktrees/"));
}

#[test]
fn errores_de_miembro_prompt_y_proyecto() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let vacio = |res: Result<TaskStarted, TaskError>| res.unwrap_err();
    // a2 es el que audita; a9 no existe.
    for id in ["a2", "a9", ""] {
        assert_eq!(vacio(start(&m, &t, &r, "hola", id).0), TaskError::Member);
    }
    let casos = [
        ("", PromptReason::Empty),
        ("   \n\t ", PromptReason::Empty),
        ("a\0b", PromptReason::Nul),
        ("a\u{E0041}b", PromptReason::Hidden),
        (&"x".repeat(8001), PromptReason::TooLong),
    ];
    for (p, reason) in casos {
        let e = vacio(start(&m, &t, &r, p, "a1").0);
        assert_eq!(e, TaskError::Prompt { reason });
    }
    // No es un repo.
    let plano = t.path().join("plano");
    std::fs::create_dir_all(&plano).unwrap();
    let e = vacio(start(&m, &t, &plano, "hola", "a1").0);
    assert_eq!(
        e,
        TaskError::Project {
            error: ProjectError::NoRepo
        }
    );
    // Ruta relativa: el front no puede mandar cualquier cosa.
    let (cb, _rx) = channel();
    let e = start_task(
        &m,
        &new_hooks(),
        t.path(),
        None,
        &SlugRegistry::default(),
        &req("relativa", "hola", "a1"),
        cb,
    )
    .unwrap_err();
    assert!(matches!(e, TaskError::Project { .. }));
}

#[test]
fn los_json_tienen_exactamente_estos_campos() {
    fn keys(v: &impl Serialize) -> Vec<String> {
        let v = serde_json::to_value(v).unwrap();
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    }
    let ok = TaskStarted {
        pty_id: "pty-1".into(),
        slug: "x".into(),
        task_id: "t-1".into(),
    };
    assert_eq!(keys(&ok), ["pty_id", "slug", "task_id"]);

    let casos: [(TaskError, &str, Vec<&str>); 10] = [
        (
            TaskError::Project {
                error: ProjectError::NoRepo,
            },
            "project",
            vec!["error", "kind"],
        ),
        (TaskError::Member, "member", vec!["kind"]),
        (
            TaskError::Prompt {
                reason: PromptReason::TooLong,
            },
            "prompt",
            vec!["kind", "reason"],
        ),
        (TaskError::Slug, "slug", vec!["kind"]),
        (TaskError::ClaudeMissing, "claude_missing", vec!["kind"]),
        (TaskError::Exclude, "exclude", vec!["kind"]),
        (TaskError::Pty, "pty", vec!["kind"]),
        (TaskError::MemberBusy, "member_busy", vec!["kind"]),
        (TaskError::TooManyTasks, "too_many_tasks", vec!["kind"]),
        (TaskError::Hooks, "hooks", vec!["kind"]),
    ];
    for (e, kind, campos) in casos {
        assert_eq!(keys(&e), campos, "{kind}");
        assert_eq!(serde_json::to_value(&e).unwrap()["kind"], kind);
    }
    let j = serde_json::to_value(TaskError::Project {
        error: ProjectError::NoRepo,
    })
    .unwrap();
    assert_eq!(j["error"]["kind"], "no_repo");
    let j = serde_json::to_value(TaskError::Prompt {
        reason: PromptReason::TooLong,
    })
    .unwrap();
    assert_eq!(j["reason"], "too_long");
}

#[test]
fn dos_tareas_seguidas_con_el_mismo_prompt_no_comparten_slug() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let reg = SlugRegistry::default();
    // El fake claude no crea la carpeta del worktree: solo el registro lo evita.
    let (a, rx_a) = start_reg(&m, &reg, &t, &r, "x", "a1");
    let (b, rx_b) = start_reg(&m, &reg, &t, &r, "x", "a1");
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!((a.slug.as_str(), b.slug.as_str()), ("x", "x-2"));
    assert!(!r.join(".claude").exists());
    // La misma ruta con otras mayúsculas es el mismo proyecto.
    let otra = r.to_str().unwrap().to_uppercase();
    let (c, rx_c) = start_reg(&m, &reg, &t, Path::new(&otra), "x", "a1");
    assert_eq!(c.unwrap().slug, "x-3");
    // Otro proyecto tiene su propia lista.
    let r2 = t.path().join("repo2");
    std::fs::create_dir_all(&r2).unwrap();
    git(&r2, &["init", "-q"]);
    git(&r2, &["commit", "-q", "--allow-empty", "-m", "x"]);
    let (d, rx_d) = start_reg(&m, &reg, &t, &r2, "x", "a1");
    assert_eq!(d.unwrap().slug, "x");
    for (id, rx) in [
        (&a.pty_id, rx_a),
        (&b.pty_id, rx_b),
        (&"pty-3".to_string(), rx_c),
        (&"pty-4".to_string(), rx_d),
    ] {
        echoed(&m, id, &rx);
    }
}

#[test]
fn una_rama_debajo_de_worktree_slug_ocupa_el_slug() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    git(&r, &["branch", "worktree-foo/bar"]);
    let (res, rx) = start(&m, &t, &r, "foo", "a1");
    let ok = res.unwrap();
    assert_eq!(ok.slug, "foo-2");
    echoed(&m, &ok.pty_id, &rx);
}

#[test]
fn el_tope_de_terminales_tiene_su_propio_error() {
    assert_eq!(
        TaskError::from(OpenError::TooMany("x".into())),
        TaskError::TooManyTerminals
    );
    assert_eq!(
        TaskError::from(OpenError::Other("x".into())),
        TaskError::Pty
    );
    let j = serde_json::to_value(TaskError::TooManyTerminals).unwrap();
    assert_eq!(j, serde_json::json!({"kind": "too_many_terminals"}));
}

#[test]
fn el_hijo_no_recibe_las_variables_bloqueadas_pero_si_las_demas() {
    let t = TempDir::new();
    let claude = fake_claude_dir(&t).join("claude.exe");
    // Entorno de prueba pasado al Launch: el del proceso de tests no se toca.
    let extra = [
        ("CLAUDECODE", "1"),
        ("claude_code_entrypoint", "cli"),
        ("GIT_DIR", "x"),
        ("git_work_tree", "y"),
        ("GIT_ASKPASS", "askpass-ok"),
        ("ORQ_CONTROL", "control-ok"),
        (
            "ARGV_ECHO_VARS",
            "CLAUDECODE,CLAUDE_CODE_ENTRYPOINT,GIT_DIR,GIT_WORK_TREE,GIT_ASKPASS,ORQ_CONTROL",
        ),
    ];
    let base = std::env::vars_os().chain(extra.map(|(k, v)| (k.into(), v.into())));
    let launch = Launch {
        program: claude,
        args: vec!["a".into()],
        cwd: Some(t.path().to_path_buf()),
        env: claude_env(base),
        on_end: None,
    };
    let m = PtyManager::default();
    let (cb, rx) = channel();
    let id = m.open_claude(24, 500, launch, cb).unwrap();
    let got = echoed(&m, &id, &rx);
    assert_eq!(got[1], "a");
    assert_eq!(
        got[2..],
        [
            "CLAUDECODE-",
            "CLAUDE_CODE_ENTRYPOINT-",
            "GIT_DIR-",
            "GIT_WORK_TREE-",
            "GIT_ASKPASS=askpass-ok",
            "ORQ_CONTROL=control-ok",
        ]
    );
}

#[test]
fn claude_env_filtra_sin_distinguir_mayusculas() {
    let k = |s: &str| (OsString::from(s), OsString::from("v"));
    let sale = claude_env([
        k("claudecode"),
        k("Git_Dir"),
        k("PATH"),
        k("GIT_SSH_COMMAND"),
    ]);
    let nombres: Vec<_> = sale.iter().map(|(k, _)| k.to_str().unwrap()).collect();
    assert_eq!(nombres, ["PATH", "GIT_SSH_COMMAND"]);
}

fn preview(reg: &SlugRegistry, r: &Path, prompt: &str) -> Result<TaskPreview, TaskError> {
    preview_task(reg, r.to_str().unwrap(), prompt)
}

#[test]
fn la_vista_previa_coincide_con_task_start_y_no_reserva_ni_escribe() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let reg = SlugRegistry::default();
    let a = preview(&reg, &r, "Arreglar login").unwrap();
    let b = preview(&reg, &r, "Arreglar login").unwrap();
    assert_eq!(a, b, "dos previews seguidos dan lo mismo");
    assert_eq!(a.slug, "arreglar-login");
    assert!(reg.0.lock().unwrap().is_empty(), "no reserva");
    assert!(
        !exclude_text(&r).contains("worktrees"),
        "no escribe exclude"
    );
    let (ok, rx) = start_reg(&m, &reg, &t, &r, "Arreglar login", "a1");
    let ok = ok.unwrap();
    assert_eq!(ok.slug, a.slug);
    // Con el slug ya entregado, la vista previa sube a -2.
    assert_eq!(
        preview(&reg, &r, "Arreglar login").unwrap().slug,
        "arreglar-login-2"
    );
    echoed(&m, &ok.pty_id, &rx);
}

#[test]
fn la_vista_previa_valida_prompt_y_proyecto() {
    let t = TempDir::new();
    let r = repo(&t);
    let reg = SlugRegistry::default();
    assert_eq!(
        preview(&reg, &r, "   ").unwrap_err(),
        TaskError::Prompt {
            reason: PromptReason::Empty
        }
    );
    let sin_git = t.path().join("plano");
    std::fs::create_dir_all(&sin_git).unwrap();
    assert!(matches!(
        preview(&reg, &sin_git, "x").unwrap_err(),
        TaskError::Project { .. }
    ));
    let j = serde_json::to_value(TaskPreview { slug: "x".into() }).unwrap();
    assert_eq!(j.as_object().unwrap().keys().collect::<Vec<_>>(), ["slug"]);
}

#[test]
fn la_vista_previa_ve_el_registro_con_la_ruta_en_otra_caja() {
    let t = TempDir::new();
    let r = repo(&t);
    let reg = SlugRegistry::default();
    let real = projects::validate(r.to_str().unwrap()).unwrap().path;
    reg.0
        .lock()
        .unwrap()
        .entry(real.to_lowercase())
        .or_default()
        .insert("arreglar-login".to_string());
    let otra_caja = r.to_str().unwrap().to_uppercase();
    let p = preview_task(&reg, &otra_caja, "Arreglar login").unwrap();
    assert_eq!(p.slug, "arreglar-login-2");
}

fn hooks_dir(t: &TempDir) -> PathBuf {
    t.path().join("datos").join("hooks")
}

fn esperar(mut cond: impl FnMut() -> bool) -> bool {
    let fin = Instant::now() + Duration::from_secs(10);
    while Instant::now() < fin {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

#[test]
fn settings_por_tarea_en_los_argumentos_y_limpieza_al_terminar() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let (res, rx) = start_with(
        &m,
        &hooks,
        &SlugRegistry::default(),
        &t,
        &r,
        "Hacer algo",
        "a1",
    );
    let ok = res.unwrap();
    let file = hooks_dir(&t).join(format!("{}-{}.json", hooks.nonce(), ok.task_id));
    assert!(file.is_file());
    assert_eq!(hooks.token_count(), 1);
    let got = echoed(&m, &ok.pty_id, &rx);
    let args = &got[1..];
    let sep = args.iter().position(|x| x == "--").unwrap();
    let pos: Vec<_> = (0..sep).filter(|&i| args[i] == "--settings").collect();
    assert_eq!(pos.len(), 1);
    assert_eq!(args[pos[0] + 1], file.to_str().unwrap());
    // El programa terminó solo: token desregistrado y archivo borrado.
    assert!(esperar(|| hooks.token_count() == 0 && !file.exists()));
    // `claude` no tocó el proyecto.
    assert!(!r.join(".claude").exists());
}

#[test]
fn cerrar_la_sesion_limpia_token_y_archivo() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    // Se cierra a mano (puede correr en paralelo con la salida del hijo falso).
    let (res, _rx) = start_with(&m, &hooks, &SlugRegistry::default(), &t, &r, "Cerrar", "a1");
    let ok = res.unwrap();
    let file = hooks_dir(&t).join(format!("{}-{}.json", hooks.nonce(), ok.task_id));
    m.close(&ok.pty_id).unwrap();
    assert!(esperar(|| hooks.token_count() == 0 && !file.exists()));
    // close_all también (por recarga o salida).
    let (res, _rx) = start_with(&m, &hooks, &SlugRegistry::default(), &t, &r, "Otra", "a1");
    let ok = res.unwrap();
    let file = hooks_dir(&t).join(format!("{}-{}.json", hooks.nonce(), ok.task_id));
    m.close_all_on_exit();
    assert!(esperar(|| hooks.token_count() == 0 && !file.exists()));
}

#[test]
fn un_error_tardio_no_deja_token_ni_archivo() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::with_max(0);
    let hooks = new_hooks();
    let (res, _rx) = start_with(&m, &hooks, &SlugRegistry::default(), &t, &r, "Falla", "a1");
    assert_eq!(res.unwrap_err(), TaskError::TooManyTerminals);
    assert_eq!(hooks.token_count(), 0);
    let quedan = std::fs::read_dir(hooks_dir(&t))
        .map(|d| d.count())
        .unwrap_or(0);
    assert_eq!(quedan, 0);
}

#[test]
fn sin_claude_no_se_registra_ni_se_escribe_nada() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let vacio = t.path().join("vacio");
    std::fs::create_dir_all(&vacio).unwrap();
    let e = start_task(
        &m,
        &hooks,
        &t.path().join("datos"),
        Some(&path_env(&vacio)),
        &SlugRegistry::default(),
        &req(r.to_str().unwrap(), "x", "a1"),
        |_| true,
    )
    .unwrap_err();
    assert_eq!(e, TaskError::ClaudeMissing);
    assert_eq!(hooks.token_count(), 0);
    assert!(!hooks_dir(&t).exists());
}

#[test]
fn los_ids_de_tarea_son_unicos() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let reg = SlugRegistry::default();
    let a = start_with(&m, &hooks, &reg, &t, &r, "Misma", "a1")
        .0
        .unwrap();
    // El mismo agente no puede tener dos tareas vivas: se espera a que termine.
    assert!(esperar(|| hooks.live_count() == 0));
    let b = start_with(&m, &hooks, &reg, &t, &r, "Misma", "a1")
        .0
        .unwrap();
    assert_ne!(a.task_id, b.task_id);
    assert!(a.task_id.starts_with("t-"));
}

#[test]
fn slug_registry_has_ve_lo_que_guarda_task_start() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let reg = SlugRegistry::default();
    assert!(!reg.has(&r, "x"));
    let (a, rx_a) = start_reg(&m, &reg, &t, &r, "x", "a1");
    let a = a.unwrap();
    assert!(reg.has(&r, &a.slug));
    // La misma ruta con otras mayúsculas es el mismo proyecto.
    assert!(reg.has(Path::new(&r.to_str().unwrap().to_uppercase()), &a.slug));
    // Otro slug u otro proyecto: no.
    assert!(!reg.has(&r, "otro"));
    let r2 = t.path().join("repo2");
    std::fs::create_dir_all(&r2).unwrap();
    assert!(!reg.has(&r2, &a.slug));
    echoed(&m, &a.pty_id, &rx_a);
}

/// Nada visible de una tarea que se rechazó antes de empezar.
fn sin_efectos(t: &TempDir, r: &Path, reg: &SlugRegistry, hooks: &Hooks) {
    assert_eq!(hooks.token_count(), 0);
    assert!(!hooks_dir(t).exists(), "sin settings");
    assert!(
        !exclude_text(r).contains(".claude/worktrees/"),
        "sin exclude"
    );
    assert!(!reg.has(r, "x"), "sin slug reservado");
}

#[test]
fn agente_ocupado_se_rechaza_sin_efectos() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let reg = SlugRegistry::default();
    let root = PathBuf::from(projects::validate(r.to_str().unwrap()).unwrap().path);
    hooks.reserve_task("t-previa", &root, "a1").unwrap();
    let (res, _rx) = start_with(&m, &hooks, &reg, &t, &r, "x", "a1");
    assert_eq!(res.unwrap_err(), TaskError::MemberBusy);
    sin_efectos(&t, &r, &reg, &hooks);
    assert_eq!(hooks.live_count(), 1, "solo queda la previa");
    // Libre la previa, el mismo agente arranca.
    hooks.release_task("t-previa");
    let (res, rx) = start_with(&m, &hooks, &reg, &t, &r, "x", "a1");
    echoed(&m, &res.unwrap().pty_id, &rx);
}

#[test]
fn con_el_tope_de_tareas_vivas_se_rechaza_sin_efectos() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let reg = SlugRegistry::default();
    let root = PathBuf::from(projects::validate(r.to_str().unwrap()).unwrap().path);
    for i in 0..crate::hooks::MAX_LIVE_TASKS {
        hooks
            .reserve_task(&format!("t-p{i}"), &root, &format!("z{i}"))
            .unwrap();
    }
    let (res, _rx) = start_with(&m, &hooks, &reg, &t, &r, "x", "a1");
    assert_eq!(res.unwrap_err(), TaskError::TooManyTasks);
    sin_efectos(&t, &r, &reg, &hooks);
    assert_eq!(hooks.live_count(), crate::hooks::MAX_LIVE_TASKS);
    // Al liberarse un cupo, entra.
    hooks.release_task("t-p0");
    let (res, rx) = start_with(&m, &hooks, &reg, &t, &r, "x", "a1");
    echoed(&m, &res.unwrap().pty_id, &rx);
}

#[test]
fn al_terminar_la_tarea_se_libera_el_agente_y_el_cupo() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let root = PathBuf::from(projects::validate(r.to_str().unwrap()).unwrap().path);
    let (res, rx) = start_with(&m, &hooks, &SlugRegistry::default(), &t, &r, "x", "a1");
    let ok = res.unwrap();
    echoed(&m, &ok.pty_id, &rx);
    assert!(esperar(|| hooks.live_count() == 0));
    assert!(!hooks.member_busy(&root, "a1"));
}

#[test]
fn si_el_arranque_falla_despues_de_reservar_se_libera() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::with_max(0);
    let hooks = new_hooks();
    let (res, _rx) = start_with(&m, &hooks, &SlugRegistry::default(), &t, &r, "x", "a1");
    assert_eq!(res.unwrap_err(), TaskError::TooManyTerminals);
    assert_eq!(hooks.live_count(), 0);
    // Sin claude: falla antes de reservar.
    let vacio = t.path().join("vacio");
    std::fs::create_dir_all(&vacio).unwrap();
    let e = start_task(
        &m,
        &hooks,
        &t.path().join("datos"),
        Some(&path_env(&vacio)),
        &SlugRegistry::default(),
        &req(r.to_str().unwrap(), "x", "a1"),
        |_| true,
    )
    .unwrap_err();
    assert_eq!(e, TaskError::ClaudeMissing);
    assert_eq!(hooks.live_count(), 0);
}

#[test]
fn dos_reservas_a_la_vez_del_mismo_agente_solo_pasa_una() {
    let t = TempDir::new();
    let r = repo(&t);
    // El hijo falso termina enseguida y libera el cupo: se prueba con la reserva
    // directa, que es el chequeo atómico que usa `start_task`.
    let hooks = new_hooks();
    let root = PathBuf::from(projects::validate(r.to_str().unwrap()).unwrap().path);
    let barrera = Arc::new(std::sync::Barrier::new(2));
    let hilos: Vec<_> = (0..2)
        .map(|i| {
            let (h, b, root) = (hooks.clone(), barrera.clone(), root.clone());
            std::thread::spawn(move || {
                b.wait();
                h.reserve_task(&format!("t-{i}"), &root, "a1")
            })
        })
        .collect();
    let res: Vec<_> = hilos.into_iter().map(|j| j.join().unwrap()).collect();
    assert_eq!(res.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(res.contains(&Err(ReserveError::MemberBusy)));
}

#[test]
fn si_el_servidor_de_hooks_esta_apagado_se_libera_la_reserva() {
    let t = TempDir::new();
    let r = repo(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    hooks.shutdown();
    let (res, _rx) = start_with(&m, &hooks, &SlugRegistry::default(), &t, &r, "x", "a1");
    assert_eq!(res.unwrap_err(), TaskError::Hooks);
    assert_eq!(hooks.live_count(), 0, "la reserva se soltó");
}

#[test]
fn agentes_distintos_arrancan_en_paralelo() {
    let t = TempDir::new();
    let r = repo(&t);
    let key = projects::validate(r.to_str().unwrap()).unwrap().path;
    let member = |id: &str, color: &str| {
        serde_json::json!({"id":id,"name":id,"model":"opus","kind":"desarrolla",
            "role":"","color":color})
    };
    let teams = serde_json::json!({"version":1,"teams":[{"path":key,"next_id":4,
        "members":[member("a1","#FF8A3D"),member("a2","#5B7CFF"),member("a3","#F5C84B")]}]});
    let datos = t.path().join("datos");
    std::fs::create_dir_all(&datos).unwrap();
    std::fs::write(datos.join("teams.json"), teams.to_string()).unwrap();
    let m = Arc::new(PtyManager::default());
    let hooks = new_hooks();
    let reg = Arc::new(SlugRegistry::default());
    let env = path_env(&fake_claude_dir(&t));
    let barrera = Arc::new(std::sync::Barrier::new(3));
    let hilos: Vec<_> = ["a1", "a2", "a3"]
        .into_iter()
        .map(|dev| {
            let (m, hooks, reg, b) = (m.clone(), hooks.clone(), reg.clone(), barrera.clone());
            let (datos, env, path) = (datos.clone(), env.clone(), r.to_str().unwrap().to_string());
            std::thread::spawn(move || {
                b.wait();
                start_task(
                    &m,
                    &hooks,
                    &datos,
                    Some(&env),
                    &reg,
                    &req(&path, "x", dev),
                    |_| true,
                )
            })
        })
        .collect();
    for h in hilos {
        assert!(h.join().unwrap().is_ok());
    }
    m.close_all_on_exit();
    assert!(esperar(|| hooks.live_count() == 0));
}

// ---- audit_start (T5.1c) ----

fn audit_with(
    m: &PtyManager,
    hooks: &Arc<Hooks>,
    t: &TempDir,
    r: &Path,
    slug: &str,
    id: &str,
) -> (
    Result<AuditStarted, AuditStartError>,
    mpsc::Receiver<PtyEvent>,
) {
    audit_seams(m, &Arc::default(), hooks, t, r, slug, id, &REAL)
}

#[allow(clippy::too_many_arguments)]
fn audit_seams(
    m: &PtyManager,
    locks: &Arc<ProjectLocks>,
    hooks: &Arc<Hooks>,
    t: &TempDir,
    r: &Path,
    slug: &str,
    id: &str,
    seams: &Seams,
) -> (
    Result<AuditStarted, AuditStartError>,
    mpsc::Receiver<PtyEvent>,
) {
    let (cb, rx) = channel();
    let env = path_env(&fake_claude_dir_once(t));
    let res = start_audit_with(
        m,
        locks,
        hooks,
        &t.path().join("datos"),
        Some(&env),
        &AuditRequest {
            path: r.to_str().unwrap(),
            slug,
            audit_id: id,
            rows: 24,
            cols: 500,
        },
        cb,
        seams,
    );
    (res, rx)
}

fn root_of(r: &Path) -> PathBuf {
    PathBuf::from(projects::validate(r.to_str().unwrap()).unwrap().path)
}

fn n_entradas(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, Iterator::count)
}

/// Nada quedó reservado ni en disco (registro, token, settings ni carpeta del diff).
fn auditoria_limpia(t: &TempDir, hooks: &Hooks, r: &Path, wt: &Path) {
    let datos = t.path().join("datos");
    assert!(!hooks.worktree_busy(wt));
    assert!(!hooks.member_busy(&root_of(r), "a2"));
    assert_eq!(hooks.token_count(), 0);
    assert_eq!(n_entradas(&datos.join("audits")), 0);
    assert_eq!(n_entradas(&datos.join("hooks")), 0);
}

#[test]
fn audit_start_completo_con_un_claude_de_mentira() {
    let t = TempDir::new();
    let (r, wt) = setup_wt(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let (res, rx) = audit_with(&m, &hooks, &t, &r, "tarea", "a2");
    let ok = res.unwrap();
    assert!(ok.pty_id.starts_with("pty-") && ok.task_id.starts_with("a-"));
    // Mientras audita: ocupado para aplicar/descartar/rechazar, y con el diff en disco.
    assert!(hooks.worktree_busy(&wt));
    assert!(hooks.member_busy(&root_of(&r), "a2"));
    assert_eq!(hooks.live_count(), 0, "el auditor no cuenta para el tope");
    let datos = t.path().join("datos");
    let dir = datos.join("audits").join(&ok.task_id);
    assert!(dir.join(command::DIFF_FILE).is_file());
    let settings = datos
        .join("hooks")
        .join(format!("{}-{}.json", hooks.nonce(), ok.task_id));
    let aud = team::default_team().remove(1);
    let esperado = command::build_audit_args(&aud, &settings, &dir).unwrap();
    let got = echoed(&m, &ok.pty_id, &rx);
    assert!(
        projects::same_path(Path::new(&got[0]), &wt),
        "cwd = worktree canónico"
    );
    assert_eq!(got[1..], strs(&esperado)[..]);
    let a = &got[1..];
    let cuenta = |x: &str| a.iter().filter(|s| *s == x).count();
    assert_eq!((cuenta("--permission-mode"), cuenta("plan")), (1, 1));
    assert!(a.windows(2).any(|w| w == ["--tools", "Read,Grep,Glob"]));
    let dir_txt = dir.to_str().unwrap();
    assert!(a.windows(2).any(|w| w[0] == "--add-dir" && w[1] == dir_txt));
    assert_eq!(cuenta("--worktree"), 0);
    for prohibido in ["--dangerously-skip-permissions", "bypassPermissions"] {
        assert!(!a.iter().any(|s| s.contains(prohibido)), "{prohibido}");
    }
    // Al salir el proceso: todo liberado y el diff borrado.
    assert!(esperar(|| !hooks.worktree_busy(&wt)));
    assert!(esperar(|| !dir.exists() && !settings.exists()));
    auditoria_limpia(&t, &hooks, &r, &wt);
}

#[test]
fn auditar_con_el_desarrollo_vivo_es_not_finished_sin_efectos() {
    let t = TempDir::new();
    let (r, wt) = setup_wt(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    hooks.reserve_task("t-90", &root_of(&r), "a1").unwrap();
    hooks.set_worktree("t-90", wt.clone());
    let (res, _rx) = audit_with(&m, &hooks, &t, &r, "tarea", "a2");
    assert_eq!(res.unwrap_err(), AuditStartError::NotFinished);
    assert!(!hooks.member_busy(&root_of(&r), "a2"));
    assert_eq!(n_entradas(&t.path().join("datos").join("audits")), 0);
    assert_eq!(hooks.token_count(), 0);
    // Terminado el desarrollo, sí se puede.
    hooks.release_task("t-90");
    let (res, rx) = audit_with(&m, &hooks, &t, &r, "tarea", "a2");
    echoed(&m, &res.unwrap().pty_id, &rx);
}

#[test]
fn errores_de_miembro_y_de_tarea_de_la_auditoria() {
    let t = TempDir::new();
    let (r, wt) = setup_wt(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let casos = [
        ("tarea", "a1", AuditStartError::NotAuditor),
        ("tarea", "zz", AuditStartError::Member),
        ("no-existe", "a2", AuditStartError::TaskGone),
        ("../x", "a2", AuditStartError::Slug),
    ];
    for (slug, id, esperado) in casos {
        let (res, _rx) = audit_with(&m, &hooks, &t, &r, slug, id);
        assert_eq!(res.unwrap_err(), esperado, "{slug} {id}");
    }
    // Proyecto inválido.
    let (res, _rx) = audit_with(&m, &hooks, &t, &t.path().join("no"), "tarea", "a2");
    assert!(matches!(res, Err(AuditStartError::Project { .. })));
    // Sin claude.
    let vacio = t.path().join("vacio");
    std::fs::create_dir_all(&vacio).unwrap();
    let e = start_audit(
        &m,
        &Arc::default(),
        &hooks,
        &t.path().join("datos"),
        Some(&path_env(&vacio)),
        &AuditRequest {
            path: r.to_str().unwrap(),
            slug: "tarea",
            audit_id: "a2",
            rows: 24,
            cols: 80,
        },
        |_| true,
    );
    assert_eq!(e.unwrap_err(), AuditStartError::ClaudeMissing);
    auditoria_limpia(&t, &hooks, &r, &wt);
}

#[test]
fn auditor_ocupado_o_tarea_ya_auditada() {
    let t = TempDir::new();
    let (r, wt) = setup_wt(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let root = root_of(&r);
    // El auditor a2 ya audita otra cosa.
    hooks
        .reserve_audit("a-90", &root, Path::new(r"C:\otro\wt"), "a2")
        .unwrap();
    let (res, _rx) = audit_with(&m, &hooks, &t, &r, "tarea", "a2");
    assert_eq!(res.unwrap_err(), AuditStartError::MemberBusy);
    assert!(!hooks.worktree_busy(&wt));
    hooks.release_task("a-90");
    // Otro auditor ya audita esta tarea.
    hooks.reserve_audit("a-91", &root, &wt, "a3").unwrap();
    let (res, _rx) = audit_with(&m, &hooks, &t, &r, "tarea", "a2");
    assert_eq!(res.unwrap_err(), AuditStartError::AuditBusy);
    assert!(!hooks.member_busy(&root, "a2"));
    assert_eq!(hooks.token_count(), 0);
}

#[test]
fn dos_auditorias_a_la_vez_sobre_el_mismo_worktree_solo_pasa_una() {
    let t = TempDir::new();
    let (r, wt) = setup_wt(&t);
    let hooks = new_hooks();
    let root = root_of(&r);
    let barrera = Arc::new(std::sync::Barrier::new(2));
    let hilos: Vec<_> = ["a2", "a3"]
        .into_iter()
        .enumerate()
        .map(|(i, id)| {
            let (h, b, root, wt) = (hooks.clone(), barrera.clone(), root.clone(), wt.clone());
            std::thread::spawn(move || {
                b.wait();
                h.reserve_audit(&format!("a-{}", 80 + i), &root, &wt, id)
            })
        })
        .collect();
    let res: Vec<_> = hilos.into_iter().map(|j| j.join().unwrap()).collect();
    assert_eq!(res.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(res.contains(&Err(AuditReserveError::AuditBusy)));
}

#[test]
fn el_auditor_no_cuenta_para_el_tope_de_tres_desarrollos() {
    let t = TempDir::new();
    let (r, wt) = setup_wt(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let root = root_of(&r);
    for (i, id) in ["d1", "d2", "d3"].into_iter().enumerate() {
        hooks
            .reserve_task(&format!("t-{}", 70 + i), &root, id)
            .unwrap();
    }
    assert_eq!(hooks.live_count(), 3);
    let (res, rx) = audit_with(&m, &hooks, &t, &r, "tarea", "a2");
    let ok = res.unwrap();
    assert_eq!(hooks.live_count(), 3);
    assert_eq!(
        hooks.reserve_task("t-79", &root, "d4"),
        Err(ReserveError::TooManyTasks)
    );
    echoed(&m, &ok.pty_id, &rx);
    assert!(esperar(|| !hooks.worktree_busy(&wt)));
}

#[test]
fn si_falla_despues_de_reservar_no_queda_nada() {
    let t = TempDir::new();
    let (r, wt) = setup_wt(&t);
    let hooks = new_hooks();
    // Falla al abrir la terminal (después de generar el diff).
    let m = PtyManager::with_max(0);
    let (res, _rx) = audit_with(&m, &hooks, &t, &r, "tarea", "a2");
    assert_eq!(res.unwrap_err(), AuditStartError::TooManyTerminals);
    auditoria_limpia(&t, &hooks, &r, &wt);
    // Falla en `prepare_diff`: la carpeta de hooks vacíos de la app no está vacía.
    let eh = t.path().join("datos").join("empty-hooks");
    std::fs::create_dir_all(&eh).unwrap();
    std::fs::write(eh.join("x"), b"x").unwrap();
    let m = PtyManager::default();
    let (res, _rx) = audit_with(&m, &hooks, &t, &r, "tarea", "a2");
    assert_eq!(res.unwrap_err(), AuditStartError::Git);
    auditoria_limpia(&t, &hooks, &r, &wt);
    // Servidor de hooks apagado: se suelta la reserva.
    std::fs::remove_file(eh.join("x")).unwrap();
    hooks.shutdown();
    let (res, _rx) = audit_with(&m, &hooks, &t, &r, "tarea", "a2");
    assert_eq!(res.unwrap_err(), AuditStartError::Hooks);
    auditoria_limpia(&t, &hooks, &r, &wt);
}

#[test]
fn con_el_proyecto_tomado_es_project_busy_y_no_queda_nada() {
    let t = TempDir::new();
    let (r, wt) = setup_wt(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let locks = Arc::new(ProjectLocks::default());
    // Mismo lock que aplicar/descartar/rechazar: clave = `.git` común canónico.
    let common = projects::git_common_dir(&root_of(&r)).unwrap();
    let guard = locks.try_acquire(common.to_str().unwrap()).unwrap();
    let (res, _rx) = audit_seams(&m, &locks, &hooks, &t, &r, "tarea", "a2", &REAL);
    assert_eq!(res.unwrap_err(), AuditStartError::ProjectBusy);
    auditoria_limpia(&t, &hooks, &r, &wt);
    // Soltado el proyecto, se puede, y el lock no queda tomado mientras audita.
    drop(guard);
    let (res, rx) = audit_seams(&m, &locks, &hooks, &t, &r, "tarea", "a2", &REAL);
    let ok = res.unwrap();
    assert!(locks.try_acquire(common.to_str().unwrap()).is_some());
    echoed(&m, &ok.pty_id, &rx);
    assert!(esperar(|| !hooks.worktree_busy(&wt)));
}

#[test]
fn fallas_despues_de_reservar_no_dejan_nada() {
    let t = TempDir::new();
    let (r, wt) = setup_wt(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let locks = Arc::new(ProjectLocks::default());
    let datos = t.path().join("datos");
    // `settings::write` falla: "hooks" es un archivo y no se puede crear la carpeta.
    std::fs::create_dir_all(&datos).unwrap();
    std::fs::write(datos.join("hooks"), b"x").unwrap();
    let (res, _rx) = audit_seams(&m, &locks, &hooks, &t, &r, "tarea", "a2", &REAL);
    assert_eq!(res.unwrap_err(), AuditStartError::Hooks);
    auditoria_limpia(&t, &hooks, &r, &wt);
    std::fs::remove_file(datos.join("hooks")).unwrap();
    // El segundo `locate` da otro worktree.
    let otro = Seams {
        relocate: |req| {
            let mut l = crate::git::changes::locate(req.path, req.slug)?;
            l.worktree = l.root.clone();
            Ok(l)
        },
        ..REAL
    };
    let (res, _rx) = audit_seams(&m, &locks, &hooks, &t, &r, "tarea", "a2", &otro);
    assert_eq!(res.unwrap_err(), AuditStartError::TaskGone);
    auditoria_limpia(&t, &hooks, &r, &wt);
    // El segundo `locate` ya no encuentra la tarea.
    let ninguno = Seams {
        relocate: |_| Err(ChangesError::NoWorktree),
        ..REAL
    };
    let (res, _rx) = audit_seams(&m, &locks, &hooks, &t, &r, "tarea", "a2", &ninguno);
    assert_eq!(res.unwrap_err(), AuditStartError::TaskGone);
    auditoria_limpia(&t, &hooks, &r, &wt);
    // Tarea ya aplicada con la limpieza a medias: la carpeta sigue pero sin su `.git`.
    let git_wt = wt.join(".git");
    let guardado = std::fs::read(&git_wt).unwrap();
    std::fs::remove_file(&git_wt).unwrap();
    let (res, _rx) = audit_seams(&m, &locks, &hooks, &t, &r, "tarea", "a2", &REAL);
    assert_eq!(res.unwrap_err(), AuditStartError::TaskGone);
    auditoria_limpia(&t, &hooks, &r, &wt);
    std::fs::write(&git_wt, guardado).unwrap();
    // `build_audit_args` falla DESPUÉS de generar el diff (rol inválido): se borra el diff.
    let rol = Seams {
        build_args: |_, _, _| Err(CommandError::InvalidRole),
        ..REAL
    };
    let (res, _rx) = audit_seams(&m, &locks, &hooks, &t, &r, "tarea", "a2", &rol);
    assert_eq!(res.unwrap_err(), AuditStartError::Member);
    auditoria_limpia(&t, &hooks, &r, &wt);
    // Y tras tantas fallas, sin tomar el proyecto, una auditoría normal anda.
    let (res, rx) = audit_seams(&m, &locks, &hooks, &t, &r, "tarea", "a2", &REAL);
    echoed(&m, &res.unwrap().pty_id, &rx);
}

#[test]
fn se_puede_volver_a_auditar_al_terminar() {
    let t = TempDir::new();
    let (r, wt) = setup_wt(&t);
    let m = PtyManager::default();
    let hooks = new_hooks();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let (res, rx) = audit_with(&m, &hooks, &t, &r, "tarea", "a2");
        let ok = res.unwrap();
        echoed(&m, &ok.pty_id, &rx);
        assert!(esperar(|| !hooks.worktree_busy(&wt)));
        ids.push(ok.task_id);
    }
    assert_ne!(ids[0], ids[1]);
    assert!(esperar(|| n_entradas(
        &t.path().join("datos").join("audits")
    ) == 0));
}

#[test]
fn los_json_de_la_auditoria_tienen_exactamente_estos_campos() {
    let ok = AuditStarted {
        pty_id: "pty-2".into(),
        task_id: "a-1".into(),
    };
    let v = serde_json::to_value(&ok).unwrap();
    let mut k: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    k.sort();
    assert_eq!(k, ["pty_id", "task_id"]);
    let casos = [
        (AuditStartError::Slug, "slug"),
        (AuditStartError::Member, "member"),
        (AuditStartError::NotAuditor, "not_auditor"),
        (AuditStartError::NotFinished, "not_finished"),
        (AuditStartError::TaskGone, "task_gone"),
        (AuditStartError::MemberBusy, "member_busy"),
        (AuditStartError::AuditBusy, "audit_busy"),
        (AuditStartError::ProjectBusy, "project_busy"),
        (AuditStartError::ClaudeMissing, "claude_missing"),
        (AuditStartError::TooManyTerminals, "too_many_terminals"),
        (AuditStartError::Pty, "pty"),
        (AuditStartError::Hooks, "hooks"),
        (AuditStartError::Git, "git"),
        (AuditStartError::Diff, "diff"),
        (AuditStartError::Interrupted, "interrupted"),
    ];
    for (e, kind) in casos {
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            serde_json::json!({ "kind": kind })
        );
    }
    let p = AuditStartError::Project {
        error: ProjectError::NoRepo,
    };
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(v["kind"], "project");
    assert_eq!(v["error"]["kind"], "no_repo");
}
