//! Hooks de Claude Code: servidor HTTP local que recibe los eventos de cada tarea
//! y los reduce a lo que ve el front. Nunca se loguean tokens, rutas ni cuerpos.

pub mod server;
pub mod settings;

use crate::agents::findings::{AuditFindingsEvent, parse_findings};
use crate::projects::team::is_invisible;
use serde::Serialize;
use server::{HookEvent, HookKind, HookServer, Token};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Estado de Tauri: `None` si el servidor no pudo arrancar (`task_start` falla).
pub struct HooksState(pub Option<Arc<Hooks>>);

/// Lo único que llega al front (evento global `hook-event`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HookPayload {
    pub task_id: String,
    pub kind: HookKind,
    pub tool: Option<String>,
    /// Ruta relativa al worktree, con `/`. Solo tras editar un archivo.
    pub file: Option<String>,
}

/// Máximo de tareas vivas a la vez en toda la app (decisión de Danilo, 2026-12-16).
/// Queda por debajo de las 8 conexiones simultáneas del servidor de hooks y de los
/// 16 terminales (PTY) que admite la app.
pub const MAX_LIVE_TASKS: usize = 3;

/// Qué hace la entrada viva: desarrolla (cuenta para el tope) o audita (no cuenta).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Dev,
    Audit,
}

/// Una tarea viva. `worktree` se conoce recién cuando `task_start` elige el slug
/// (el auditor lo trae desde el principio). `dev_id` es el id del miembro, sea el
/// que desarrolla o el que audita.
struct LiveTask {
    worktree: Option<PathBuf>,
    root: PathBuf,
    dev_id: String,
    role: Role,
}

type Live = Arc<Mutex<HashMap<String, LiveTask>>>;

/// Por qué no se pudo reservar una tarea viva.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReserveError {
    MemberBusy,
    TooManyTasks,
}

/// Por qué no se pudo reservar una auditoría.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditReserveError {
    /// El desarrollo de ese worktree sigue vivo.
    NotFinished,
    /// Ya hay una auditoría viva sobre ese worktree.
    AuditBusy,
    /// Ese auditor ya está en una tarea viva.
    MemberBusy,
}

/// Servidor + registro de tareas vivas (`task_id` a worktree, proyecto y agente).
pub struct Hooks {
    /// Aleatorio por ejecución de la app: va en el nombre de los settings.
    nonce: String,
    server: HookServer,
    live: Live,
}

impl Hooks {
    /// `emit` recibe el evento ya saneado (en producción: `app.emit`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn start(emit: impl Fn(HookPayload) + Send + Sync + 'static) -> std::io::Result<Self> {
        Self::start_with_findings(emit, |_| {})
    }

    /// Como `start`, y ademas `emit_findings` recibe las observaciones de cada `Stop`
    /// de una auditoria (en produccion: evento `audit-findings`).
    pub fn start_with_findings(
        emit: impl Fn(HookPayload) + Send + Sync + 'static,
        emit_findings: impl Fn(AuditFindingsEvent) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let live = Live::default();
        let wt = live.clone();
        let server = HookServer::start(move |mut ev| {
            // Sin locks tomados al emitir; el texto crudo se consume aca y no sale.
            let (dir, role) = {
                let map = wt.lock().unwrap_or_else(|e| e.into_inner());
                let t = map.get(&ev.task);
                (t.and_then(|t| t.worktree.clone()), t.map(|t| t.role))
            };
            let text = ev.message.take();
            if ev.kind == HookKind::Stop && role == Some(Role::Audit) {
                let f = parse_findings(text.as_deref().unwrap_or(""));
                emit_findings(AuditFindingsEvent::new(ev.task.clone(), f));
            }
            emit(sanitize(ev, dir.as_deref()));
        })?;
        let mut raw = [0u8; 8];
        getrandom::fill(&mut raw).map_err(|_| std::io::Error::other("sin entropía"))?;
        let nonce = raw.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self {
            nonce,
            server,
            live,
        })
    }

    pub fn nonce(&self) -> &str {
        &self.nonce
    }

    pub fn port(&self) -> u16 {
        self.server.port()
    }

    pub fn begin_task(&self, task_id: &str) -> std::io::Result<Token> {
        self.server.register(task_id.to_string())
    }

    /// Token de una auditoria: su `Stop` trae el texto final para sacar las observaciones.
    pub fn begin_audit(&self, task_id: &str) -> std::io::Result<Token> {
        self.server.register_audit(task_id.to_string())
    }

    fn live(&self) -> std::sync::MutexGuard<'_, HashMap<String, LiveTask>> {
        self.live.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Reserva el cupo de una tarea: chequeo y alta bajo el MISMO lock, así dos
    /// `task_start` simultáneos con el mismo agente no pasan los dos (condición de
    /// carrera TOCTOU: chequear y anotar por separado deja una ventana en medio).
    /// Solo hace trabajo en memoria: no hay I/O con el lock tomado. El miembro se
    /// identifica por proyecto + id (los ids `a1`, `a2` se repiten entre proyectos).
    /// Se libera con `end_task` o `release_task`.
    pub fn reserve_task(
        &self,
        task_id: &str,
        root: &Path,
        dev_id: &str,
    ) -> Result<(), ReserveError> {
        let mut map = self.live();
        if map
            .values()
            .any(|t| t.dev_id == dev_id && crate::projects::same_path(&t.root, root))
        {
            return Err(ReserveError::MemberBusy);
        }
        if map.values().filter(|t| t.role == Role::Dev).count() >= MAX_LIVE_TASKS {
            return Err(ReserveError::TooManyTasks);
        }
        map.insert(
            task_id.to_string(),
            LiveTask {
                worktree: None,
                root: root.to_path_buf(),
                dev_id: dev_id.to_string(),
                role: Role::Dev,
            },
        );
        Ok(())
    }

    /// Reserva una auditoría sobre `worktree` (ya canónico). Chequeo y alta bajo el
    /// mismo lock: o pasa una sola, o ninguna. No cuenta para el tope de tareas, pero
    /// desde el alta `worktree_busy` da verdadero (aplicar, descartar y rechazar
    /// esperan). Solo memoria: sin I/O con el lock tomado.
    pub fn reserve_audit(
        &self,
        task_id: &str,
        root: &Path,
        worktree: &Path,
        audit_id: &str,
    ) -> Result<(), AuditReserveError> {
        let mut map = self.live();
        let same_wt = |t: &LiveTask| {
            t.worktree
                .as_deref()
                .is_some_and(|d| crate::projects::same_path(d, worktree))
        };
        if map.values().any(|t| t.role == Role::Dev && same_wt(t)) {
            return Err(AuditReserveError::NotFinished);
        }
        if map.values().any(|t| t.role == Role::Audit && same_wt(t)) {
            return Err(AuditReserveError::AuditBusy);
        }
        if map
            .values()
            .any(|t| t.dev_id == audit_id && crate::projects::same_path(&t.root, root))
        {
            return Err(AuditReserveError::MemberBusy);
        }
        map.insert(
            task_id.to_string(),
            LiveTask {
                worktree: Some(worktree.to_path_buf()),
                root: root.to_path_buf(),
                dev_id: audit_id.to_string(),
                role: Role::Audit,
            },
        );
        Ok(())
    }

    /// Suelta una reserva (arranque fallido). Idempotente.
    pub fn release_task(&self, task_id: &str) {
        self.live().remove(task_id);
    }

    /// ¿Ese miembro de ese proyecto tiene una tarea viva (desarrolla o audita)?
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn member_busy(&self, root: &Path, dev_id: &str) -> bool {
        self.live()
            .values()
            .any(|t| t.dev_id == dev_id && crate::projects::same_path(&t.root, root))
    }

    /// Tareas de desarrollo vivas en toda la app (las auditorías no cuentan).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn live_count(&self) -> usize {
        self.live().values().filter(|t| t.role == Role::Dev).count()
    }

    /// Anota el worktree de una tarea ya reservada (si no existe, no hace nada).
    pub fn set_worktree(&self, task_id: &str, dir: PathBuf) {
        if let Some(t) = self.live().get_mut(task_id) {
            t.worktree = Some(dir);
        }
    }

    /// ¿Hay una tarea viva (su `claude` sigue abierto) en este worktree, de desarrollo
    /// o de auditoría? El registro se llena en `task_start`/`audit_start` y se vacía
    /// cuando termina la sesión del PTY.
    pub fn worktree_busy(&self, dir: &Path) -> bool {
        self.live().values().any(|t| {
            t.worktree
                .as_deref()
                .is_some_and(|d| crate::projects::same_path(d, dir))
        })
    }

    /// Idempotente: desregistra el token y olvida la tarea (libera agente y cupo).
    pub fn end_task(&self, token: &str, task_id: &str) {
        self.server.unregister(token);
        self.release_task(task_id);
    }

    pub fn shutdown(&self) {
        self.server.shutdown();
    }

    #[cfg(test)]
    pub fn token_count(&self) -> usize {
        self.server.token_count()
    }
}

const FILE_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

fn clean(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.chars().any(|c| c.is_control() || is_invisible(c)))
}

/// Reduce el evento del servidor: `session_id` no sale (el front identifica por
/// `task_id`); `tool` y `file` se descartan si traen caracteres de control o
/// invisibles; `file` solo sale tras editar con una herramienta de archivos y si
/// queda dentro del worktree de la tarea.
fn sanitize(ev: HookEvent, worktree: Option<&Path>) -> HookPayload {
    let tool = clean(ev.tool);
    let file = match (&tool, ev.kind, worktree) {
        (Some(t), HookKind::PostTool, Some(wt)) if FILE_TOOLS.contains(&t.as_str()) => {
            clean(ev.file).and_then(|f| relative_in(wt, &f))
        }
        _ => None,
    };
    HookPayload {
        task_id: ev.task,
        kind: ev.kind,
        tool,
        file,
    }
}

/// Partes de una ruta de disco absoluta (`X:\` o `X:/`), o `None` si no lo es o
/// trae algo que Windows resolvería distinto de lo que se lee: `..`, partes de
/// solo puntos/espacios (Windows los recorta), `:` (flujos alternativos).
fn drive_parts(p: &str) -> Option<Vec<&str>> {
    let b = p.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || !matches!(b[2], b'\\' | b'/') {
        return None;
    }
    let mut parts = vec![&p[..2]];
    for s in p[3..].split(['\\', '/']).filter(|s| !s.is_empty()) {
        let dots = s.trim_end_matches(['.', ' ']).is_empty();
        if s.contains(':') || (dots && s != ".") {
            return None;
        }
        if s != "." {
            parts.push(s);
        }
    }
    Some(parts)
}

/// Comparación léxica (sin tocar el disco) y sin distinguir mayúsculas. Devuelve
/// la ruta relativa con `/`.
fn relative_in(worktree: &Path, file: &str) -> Option<String> {
    let wt = drive_parts(worktree.to_str()?)?;
    let f = drive_parts(file)?;
    if f.len() <= wt.len() || !wt.iter().zip(&f).all(|(a, b)| a.eq_ignore_ascii_case(b)) {
        return None;
    }
    Some(f[wt.len()..].join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::findings::State;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    const WT: &str = r"C:\Users\d\proy\.claude\worktrees\mi-tarea";

    fn ev(kind: HookKind, tool: Option<&str>, file: Option<&str>) -> HookEvent {
        HookEvent {
            task: "t-1".into(),
            kind,
            tool: tool.map(Into::into),
            file: file.map(Into::into),
            session_id: Some("s".into()),
            message: None,
        }
    }

    fn file_of(tool: &str, file: &str) -> Option<String> {
        sanitize(
            ev(HookKind::PostTool, Some(tool), Some(file)),
            Some(Path::new(WT)),
        )
        .file
    }

    #[test]
    fn la_ruta_dentro_del_worktree_sale_relativa_y_con_barras() {
        let f = format!(r"{WT}\src\a.rs");
        assert_eq!(file_of("Edit", &f).as_deref(), Some("src/a.rs"));
        let f = r"c:/users/D/PROY/.claude/worktrees/MI-TAREA/x.txt";
        assert_eq!(file_of("Write", f).as_deref(), Some("x.txt"));
        for t in FILE_TOOLS {
            assert!(file_of(t, &format!(r"{WT}\a")).is_some(), "{t}");
        }
    }

    #[test]
    fn la_ruta_fuera_del_worktree_o_rara_no_sale() {
        let malos = [
            r"C:\Users\d\proy\src\a.rs".to_string(),
            format!(r"{WT}\..\..\..\a.rs"),
            format!(r"{WT}-otra\a.rs"),
            r"D:\Users\d\proy\.claude\worktrees\mi-tarea\a.rs".to_string(),
            WT.to_string(),
            "src/a.rs".to_string(),
            r"\Users\d\a.rs".to_string(),
            r"\\?\C:\Users\d\proy\.claude\worktrees\mi-tarea\a.rs".to_string(),
            format!(r"{WT}\...\a.rs"),
            format!(r"{WT}\a.txt:flujo"),
            format!("{WT}\\a\u{202E}txt"),
            format!("{WT}\\a\nb"),
        ];
        for f in malos {
            assert_eq!(file_of("Edit", &f), None, "{f:?}");
        }
    }

    #[test]
    fn la_comparacion_de_mayusculas_es_solo_ascii() {
        // U+212A (signo Kelvin) en minúscula da `k`, pero no es la misma letra.
        let wt = Path::new(r"C:\k\wt");
        assert_eq!(relative_in(wt, r"C:\K\wt\a.rs").as_deref(), Some("a.rs"));
        assert_eq!(relative_in(wt, "C:\\\u{212A}\\wt\\a.rs"), None);
    }

    #[test]
    fn solo_post_tool_con_herramienta_de_archivos() {
        let f = format!(r"{WT}\a.rs");
        for t in ["Read", "Grep", "Bash", "edit"] {
            assert_eq!(file_of(t, &f), None, "{t}");
        }
        let wt = Some(Path::new(WT));
        for k in [HookKind::PreTool, HookKind::Permission, HookKind::Stop] {
            assert_eq!(sanitize(ev(k, Some("Edit"), Some(&f)), wt).file, None);
        }
        // Sin worktree conocido (la tarea ya terminó): sin ruta.
        let p = sanitize(ev(HookKind::PostTool, Some("Edit"), Some(&f)), None);
        assert_eq!(p.file, None);
    }

    #[test]
    fn tool_con_control_o_invisibles_se_descarta() {
        for t in ["Ed\u{202E}it", "Ed\nit", "Ed\u{0}it", "Ed\u{200B}it"] {
            let p = sanitize(ev(HookKind::PostTool, Some(t), None), None);
            assert_eq!(p.tool, None, "{t:?}");
        }
        let p = sanitize(ev(HookKind::PostTool, Some("Edit"), None), None);
        assert_eq!(p.tool.as_deref(), Some("Edit"));
    }

    #[test]
    fn campos_exactos_del_payload() {
        let p = sanitize(ev(HookKind::Stop, None, None), None);
        let v = serde_json::to_value(&p).unwrap();
        let mut k: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        assert_eq!(k, ["file", "kind", "task_id", "tool"]);
        assert_eq!(v["kind"], "stop");
        assert_eq!(v["task_id"], "t-1");
    }

    fn post(port: u16, token: &str, body: &str) -> u16 {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let raw = format!(
            "POST /hook HTTP/1.1\r\nHost: x\r\nX-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        s.write_all(raw.as_bytes()).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out.split(' ')
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or(0)
    }

    #[test]
    fn worktree_busy_mientras_la_tarea_vive() {
        let h = Hooks::start(|_| {}).unwrap();
        let token = h.begin_task("t-1").unwrap();
        h.reserve_task("t-1", Path::new(ROOT), "a1").unwrap();
        assert!(!h.worktree_busy(Path::new(WT)));
        h.set_worktree("t-1", PathBuf::from(WT));
        assert!(h.worktree_busy(Path::new(WT)));
        assert!(h.worktree_busy(Path::new(&WT.to_uppercase())));
        assert!(!h.worktree_busy(Path::new(r"C:\Users\d\proy\.claude\worktrees\otra")));
        h.end_task(&token, "t-1");
        assert!(!h.worktree_busy(Path::new(WT)));
        h.shutdown();
    }

    const ROOT: &str = r"C:\Users\d\proy";

    #[test]
    fn reservar_ocupa_al_agente_y_el_cupo_y_end_task_los_libera() {
        let h = Hooks::start(|_| {}).unwrap();
        let root = Path::new(ROOT);
        assert!(!h.member_busy(root, "a1"));
        h.reserve_task("t-1", root, "a1").unwrap();
        assert!(h.member_busy(root, "a1"));
        assert!(h.member_busy(Path::new(&ROOT.to_uppercase()), "a1"));
        assert!(!h.member_busy(root, "a3"));
        // Otro proyecto: los ids se repiten entre proyectos, no es el mismo miembro.
        assert!(!h.member_busy(Path::new(r"C:\otro"), "a1"));
        assert_eq!(
            h.reserve_task("t-2", root, "a1"),
            Err(ReserveError::MemberBusy)
        );
        assert_eq!(h.live_count(), 1);
        h.reserve_task("t-3", Path::new(r"C:\otro"), "a1").unwrap();
        h.reserve_task("t-4", root, "a3").unwrap();
        assert_eq!(h.live_count(), MAX_LIVE_TASKS);
        assert_eq!(
            h.reserve_task("t-5", root, "a9"),
            Err(ReserveError::TooManyTasks)
        );
        // Agente ocupado y sin cupo a la vez: gana member_busy.
        assert_eq!(
            h.reserve_task("t-6", root, "a1"),
            Err(ReserveError::MemberBusy)
        );
        assert_eq!(h.live_count(), MAX_LIVE_TASKS, "un rechazo no deja rastro");
        h.end_task("x", "t-1");
        assert!(!h.member_busy(root, "a1"));
        h.reserve_task("t-5", root, "a9").unwrap();
        h.release_task("t-5");
        h.release_task("t-5");
        assert_eq!(h.live_count(), 2);
        h.shutdown();
    }

    fn reservar_en_paralelo(h: &Arc<Hooks>, agente: impl Fn(usize) -> String) -> usize {
        let barrera = Arc::new(std::sync::Barrier::new(8));
        let hilos: Vec<_> = (0..8)
            .map(|i| {
                let (h, b, id) = (h.clone(), barrera.clone(), agente(i));
                std::thread::spawn(move || {
                    b.wait();
                    h.reserve_task(&format!("t-{i}"), Path::new(ROOT), &id)
                })
            })
            .collect();
        hilos
            .into_iter()
            .map(|j| j.join().unwrap())
            .filter(|r| r.is_ok())
            .count()
    }

    #[test]
    fn reservas_simultaneas_del_mismo_agente_solo_pasa_una() {
        let h = Arc::new(Hooks::start(|_| {}).unwrap());
        for _ in 0..20 {
            assert_eq!(reservar_en_paralelo(&h, |_| "a1".into()), 1);
            assert_eq!(h.live_count(), 1);
            for i in 0..8 {
                h.release_task(&format!("t-{i}"));
            }
        }
        // Agentes distintos: el tope deja pasar exactamente 3 de 8.
        assert_eq!(
            reservar_en_paralelo(&h, |i| format!("a{i}")),
            MAX_LIVE_TASKS
        );
        assert_eq!(h.live_count(), MAX_LIVE_TASKS);
        h.shutdown();
    }

    fn stop_body(msg: &str) -> String {
        serde_json::json!({"hook_event_name":"Stop","last_assistant_message":msg}).to_string()
    }

    #[test]
    fn el_stop_de_una_auditoria_emite_observaciones_y_el_de_desarrollo_no() {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let (ptx, prx) = channel();
        let ptx = Mutex::new(ptx);
        let h = Hooks::start_with_findings(
            move |p| {
                let _ = ptx.lock().unwrap().send(p);
            },
            move |f| {
                let _ = tx.lock().unwrap().send(f);
            },
        )
        .unwrap();
        let dev = h.begin_task("t-1").unwrap();
        h.reserve_task("t-1", Path::new(ROOT), "a1").unwrap();
        let aud = h.begin_audit("a-1").unwrap();
        h.reserve_audit("a-1", Path::new(ROOT), Path::new(WT), "a2")
            .unwrap();
        let bueno = "```json\n{\"observaciones\":[{\"archivo\":\"a.rs\",\"linea\":2,\"severidad\":\"alta\",\"texto\":\"x\"}]}\n```";
        // Desarrollo: ni evento de observaciones ni texto.
        assert_eq!(post(h.port(), &dev, &stop_body(bueno)), 200);
        assert_eq!(
            prx.recv_timeout(Duration::from_secs(5)).unwrap().task_id,
            "t-1"
        );
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        // Auditoria: cada Stop emite el suyo; el segundo reemplaza al primero.
        assert_eq!(post(h.port(), &aud, &stop_body(bueno)), 200);
        let f = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((f.task_id.as_str(), f.estado), ("a-1", State::Ok));
        assert_eq!(f.observaciones.len(), 1);
        assert_eq!(post(h.port(), &aud, &stop_body("sin bloque")), 200);
        let f = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(f.estado, State::Invalido);
        assert!(f.observaciones.is_empty());
        // Sin texto: invalido. El payload de `hook-event` sigue siendo el de siempre.
        assert_eq!(post(h.port(), &aud, r#"{"hook_event_name":"Stop"}"#), 200);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap().estado,
            State::Invalido
        );
        let p = prx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((p.task_id.as_str(), p.kind), ("a-1", HookKind::Stop));
        h.shutdown();
    }

    #[test]
    fn token_de_auditoria_sin_registro_no_emite_observaciones() {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let (ptx, prx) = channel();
        let ptx = Mutex::new(ptx);
        let h = Hooks::start_with_findings(
            move |p| {
                let _ = ptx.lock().unwrap().send(p);
            },
            move |f| {
                let _ = tx.lock().unwrap().send(f);
            },
        )
        .unwrap();
        // Token de auditoría sin `reserve_audit`: el registro no tiene la entrada.
        let aud = h.begin_audit("a-9").unwrap();
        let bueno = "MARCA-SECRETA-77\n```json\n{\"observaciones\":[]}\n```";
        assert_eq!(post(h.port(), &aud, &stop_body(bueno)), 200);
        let p = prx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((p.task_id.as_str(), p.kind), ("a-9", HookKind::Stop));
        // Nada de observaciones, y el texto se descartó: no sale en nada de lo que se emite.
        let emitido = serde_json::to_string(&p).unwrap();
        assert!(!emitido.contains("MARCA-SECRETA-77"), "{emitido}");
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        h.shutdown();
    }

    #[test]
    fn un_post_real_llega_al_emisor_con_el_task_id_y_la_ruta_saneada() {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let h = Hooks::start(move |p| {
            let _ = tx.lock().unwrap().send(p);
        })
        .unwrap();
        let token = h.begin_task("t-9").unwrap();
        h.reserve_task("t-9", Path::new(ROOT), "a1").unwrap();
        h.set_worktree("t-9", PathBuf::from(WT));
        let file = format!(r"{WT}\src\a.rs").replace('\\', "\\\\");
        let body = format!(
            r#"{{"hook_event_name":"PostToolUse","tool_name":"Edit","session_id":"s","tool_input":{{"file_path":"{file}"}}}}"#
        );
        assert_eq!(post(h.port(), &token, &body), 200);
        let p = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            p,
            HookPayload {
                task_id: "t-9".into(),
                kind: HookKind::PostTool,
                tool: Some("Edit".into()),
                file: Some("src/a.rs".into()),
            }
        );
        // Token ajeno o ya desregistrado: 401 y nada llega.
        assert_eq!(post(h.port(), "x", &body), 401);
        h.end_task(&token, "t-9");
        assert_eq!(post(h.port(), &token, &body), 401);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        h.shutdown();
    }
}
