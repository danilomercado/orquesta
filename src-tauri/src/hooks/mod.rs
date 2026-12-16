//! Hooks de Claude Code: servidor HTTP local que recibe los eventos de cada tarea
//! y los reduce a lo que ve el front. Nunca se loguean tokens, rutas ni cuerpos.

pub mod server;
pub mod settings;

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

type Worktrees = Arc<Mutex<HashMap<String, PathBuf>>>;

/// Servidor + qué worktree corresponde a cada tarea (para sanear rutas).
pub struct Hooks {
    /// Aleatorio por ejecución de la app: va en el nombre de los settings.
    nonce: String,
    server: HookServer,
    worktrees: Worktrees,
}

impl Hooks {
    /// `emit` recibe el evento ya saneado (en producción: `app.emit`).
    pub fn start(emit: impl Fn(HookPayload) + Send + Sync + 'static) -> std::io::Result<Self> {
        let worktrees = Worktrees::default();
        let wt = worktrees.clone();
        let server = HookServer::start(move |ev| {
            let dir = wt
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&ev.task)
                .cloned();
            emit(sanitize(ev, dir.as_deref()));
        })?;
        let mut raw = [0u8; 8];
        getrandom::fill(&mut raw).map_err(|_| std::io::Error::other("sin entropía"))?;
        let nonce = raw.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self {
            nonce,
            server,
            worktrees,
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

    pub fn set_worktree(&self, task_id: &str, dir: PathBuf) {
        let mut map = self.worktrees.lock().unwrap_or_else(|e| e.into_inner());
        map.insert(task_id.to_string(), dir);
    }

    /// ¿Hay una tarea viva (su `claude` sigue abierto) en este worktree? El registro se
    /// llena en `task_start` y se vacía cuando termina la sesión del PTY.
    pub fn worktree_busy(&self, dir: &Path) -> bool {
        let map = self.worktrees.lock().unwrap_or_else(|e| e.into_inner());
        map.values().any(|d| crate::projects::same_path(d, dir))
    }

    /// Idempotente: desregistra el token y olvida el worktree.
    pub fn end_task(&self, token: &str, task_id: &str) {
        self.server.unregister(token);
        let mut map = self.worktrees.lock().unwrap_or_else(|e| e.into_inner());
        map.remove(task_id);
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
        assert!(!h.worktree_busy(Path::new(WT)));
        h.set_worktree("t-1", PathBuf::from(WT));
        assert!(h.worktree_busy(Path::new(WT)));
        assert!(h.worktree_busy(Path::new(&WT.to_uppercase())));
        assert!(!h.worktree_busy(Path::new(r"C:\Users\d\proy\.claude\worktrees\otra")));
        h.end_task(&token, "t-1");
        assert!(!h.worktree_busy(Path::new(WT)));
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
