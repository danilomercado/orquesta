//! Servidor de hooks: HTTP mínimo sobre `TcpListener`, solo en 127.0.0.1.
//!
//! Un pedido por conexión, con límites duros de tamaño, tiempo y cantidad de
//! conexiones. Solo observa: nunca responde permisos. Sale únicamente un
//! `HookEvent` reducido; no se loguean cuerpos, tokens ni rutas.

use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const MAX_HEADERS_BYTES: usize = 8 * 1024;
const MAX_HEADERS: usize = 32;
const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_CONNS: usize = 8;
const IO_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_TOOL: usize = 64;
const MAX_FILE: usize = 1024;
const MAX_SESSION: usize = 128;
/// Tope del texto final de una auditoría (`last_assistant_message`); si se pasa, no se guarda.
const MAX_MESSAGE: usize = 256 * 1024;

pub type Token = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HookKind {
    PostTool,
    PreTool,
    Stop,
    Notification,
    Permission,
    /// Cuerpo demasiado grande para leerlo: solo avisa que el agente hizo algo.
    Activity,
}

/// Lo único que sale del servidor.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct HookEvent {
    pub task: String,
    pub kind: HookKind,
    pub tool: Option<String>,
    pub file: Option<String>,
    pub session_id: Option<String>,
    /// Texto final del turno: solo en un `Stop` de una tarea de auditoría (token
    /// registrado con `register_audit`), y solo si entra en `MAX_MESSAGE`. Nunca se
    /// serializa ni se imprime (el `Debug` lo oculta).
    #[serde(skip)]
    pub message: Option<String>,
}

impl std::fmt::Debug for HookEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HookEvent")
            .field("task", &self.task)
            .field("kind", &self.kind)
            .field("tool", &self.tool)
            .field("file", &self.file)
            .field("session_id", &self.session_id)
            .field("message", &self.message.as_ref().map(|_| "<oculto>"))
            .finish()
    }
}

type OnEvent = dyn Fn(HookEvent) + Send + Sync;

/// A qué tarea pertenece un token y si es de auditoría (única que guarda el texto final).
#[derive(Clone)]
struct Entry {
    task: String,
    audit: bool,
}

struct Inner {
    tokens: Mutex<HashMap<Token, Entry>>,
    on_event: Box<OnEvent>,
    active: AtomicUsize,
    stop: AtomicBool,
    max_conns: usize,
    timeout: Duration,
}

pub struct HookServer {
    inner: Arc<Inner>,
    port: u16,
    accept: Mutex<Option<JoinHandle<()>>>,
}

/// Comparación en tiempo constante: no corta en el primer byte distinto, así el
/// tiempo de respuesta no revela cuántos caracteres del token acertó un atacante.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl HookServer {
    pub fn start(on_event: impl Fn(HookEvent) + Send + Sync + 'static) -> std::io::Result<Self> {
        Self::start_with(on_event, MAX_CONNS, IO_TIMEOUT)
    }

    fn start_with(
        on_event: impl Fn(HookEvent) + Send + Sync + 'static,
        max_conns: usize,
        timeout: Duration,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let inner = Arc::new(Inner {
            tokens: Mutex::new(HashMap::new()),
            on_event: Box::new(on_event),
            active: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
            max_conns,
            timeout,
        });
        let shared = inner.clone();
        let handle = std::thread::spawn(move || accept_loop(listener, shared));
        Ok(Self {
            inner,
            port,
            accept: Mutex::new(Some(handle)),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Genera un token de 32 bytes (64 hex) para la tarea.
    pub fn register(&self, task: String) -> std::io::Result<Token> {
        self.register_as(task, false)
    }

    /// Igual que `register`, pero el `Stop` de esta tarea trae el texto final.
    pub fn register_audit(&self, task: String) -> std::io::Result<Token> {
        self.register_as(task, true)
    }

    fn register_as(&self, task: String, audit: bool) -> std::io::Result<Token> {
        if self.inner.stop.load(Ordering::SeqCst) {
            return Err(std::io::Error::other("servidor apagado"));
        }
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).map_err(|_| std::io::Error::other("sin entropía"))?;
        let token: Token = raw.iter().map(|b| format!("{b:02x}")).collect();
        self.inner
            .tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(token.clone(), Entry { task, audit });
        Ok(token)
    }

    #[cfg(test)]
    pub fn token_count(&self) -> usize {
        self.inner
            .tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    pub fn unregister(&self, token: &str) {
        self.inner
            .tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(token);
    }

    /// Detiene el hilo que acepta: levanta el flag y se conecta a sí mismo para
    /// destrabar `accept`. Idempotente.
    pub fn shutdown(&self) {
        self.inner.stop.store(true, Ordering::SeqCst);
        // Sin tokens: cualquier pedido posterior da 401.
        self.inner
            .tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let handle = self.accept.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(h) = handle {
            let addr = std::net::SocketAddr::from(([127, 0, 0, 1], self.port));
            // Si el autoconnect falla no se hace `join` (podría colgarse): el hilo
            // queda suelto y sale en el próximo `accept`.
            if TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok() {
                let _ = h.join();
            }
        }
    }
}

impl Drop for HookServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Libera el cupo de conexión pase lo que pase.
struct Slot(Arc<Inner>);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}

fn accept_loop(listener: TcpListener, inner: Arc<Inner>) {
    for stream in listener.incoming() {
        if inner.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = stream else {
            // Si `accept` falla siempre, no girar a toda velocidad.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if !stream.peer_addr().is_ok_and(|a| a.ip().is_loopback()) {
            continue;
        }
        if inner.active.fetch_add(1, Ordering::SeqCst) >= inner.max_conns {
            inner.active.fetch_sub(1, Ordering::SeqCst);
            continue; // se cierra al soltar, sin leer
        }
        let slot = Slot(inner.clone());
        let conn = inner.clone();
        // Si el spawn falla, el closure se descarta y `slot` libera el cupo.
        let _ = std::thread::Builder::new().spawn(move || {
            let _slot = slot;
            handle_conn(stream, &conn);
        });
    }
}

fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Payload Too Large",
        _ => "Request Header Fields Too Large",
    }
}

fn respond(stream: &mut TcpStream, code: u16) {
    let msg = format!(
        "HTTP/1.1 {code} {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        reason(code)
    );
    let _ = stream.write_all(msg.as_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Both);
}

/// Lee con un plazo total (no por lectura), contra clientes que gotean bytes.
fn read_some(stream: &mut TcpStream, buf: &mut [u8], deadline: Instant) -> Option<usize> {
    let left = deadline.checked_duration_since(Instant::now())?;
    stream
        .set_read_timeout(Some(left.max(Duration::from_millis(1))))
        .ok()?;
    match stream.read(buf) {
        Ok(0) | Err(_) => None,
        Ok(n) => Some(n),
    }
}

fn handle_conn(mut stream: TcpStream, inner: &Inner) {
    let _ = stream.set_write_timeout(Some(inner.timeout));
    let mut extra = None;
    let (code, event) = match read_request(&mut stream, inner, &mut extra) {
        Ok(event) => (200, event),
        Err(code) => (code, extra),
    };
    respond(&mut stream, code);
    // Sin locks tomados; la respuesta no espera al consumidor del evento.
    if let Some(ev) = event
        && !inner.stop.load(Ordering::SeqCst)
    {
        (inner.on_event)(ev);
    }
}

/// `Ok(None)` = pedido válido pero evento ignorado. `extra` recibe el evento
/// `Activity` cuando se responde 413 a un cuerpo gigante con token válido.
fn read_request(
    stream: &mut TcpStream,
    inner: &Inner,
    extra: &mut Option<HookEvent>,
) -> Result<Option<HookEvent>, u16> {
    let deadline = Instant::now() + inner.timeout;
    let mut buf = vec![0u8; MAX_HEADERS_BYTES];
    let mut len = 0;
    let (head_len, content_length, entry) = loop {
        let n = read_some(stream, &mut buf[len..], deadline).ok_or(400u16)?;
        len += n;
        let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
        let mut req = httparse::Request::new(&mut headers);
        match req.parse(&buf[..len]) {
            Ok(httparse::Status::Complete(head_len)) => {
                if req.method != Some("POST") {
                    return Err(405);
                }
                if req.path != Some("/hook") {
                    return Err(404);
                }
                // Una cabecera repetida es ambigua (contrabando de pedidos): 400.
                let count = |name: &str| {
                    req.headers
                        .iter()
                        .filter(|h| h.name.eq_ignore_ascii_case(name))
                        .count()
                };
                if ["X-Token", "Content-Length", "Transfer-Encoding"]
                    .iter()
                    .any(|n| count(n) > 1)
                {
                    return Err(400);
                }
                let find = |name: &str| {
                    req.headers
                        .iter()
                        .find(|h| h.name.eq_ignore_ascii_case(name))
                        .map(|h| h.value)
                };
                let entry = find("X-Token")
                    .and_then(|v| lookup(inner, v))
                    .ok_or(401u16)?;
                if find("Transfer-Encoding").is_some() {
                    return Err(400);
                }
                let cl = find("Content-Length").ok_or(411u16)?;
                let cl = std::str::from_utf8(cl)
                    .ok()
                    .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or(400u16)?;
                if cl > MAX_BODY {
                    *extra = Some(HookEvent {
                        task: entry.task,
                        kind: HookKind::Activity,
                        tool: None,
                        file: None,
                        session_id: None,
                        message: None,
                    });
                    return Err(413);
                }
                break (head_len, cl, entry);
            }
            Ok(httparse::Status::Partial) if len >= MAX_HEADERS_BYTES => return Err(431),
            Ok(httparse::Status::Partial) => {}
            Err(httparse::Error::TooManyHeaders) => return Err(431),
            Err(_) => return Err(400),
        }
    };
    // Capacidad inicial acotada: la memoria crece con los bytes que de verdad
    // llegan, no con lo que promete `Content-Length`.
    let mut body = Vec::with_capacity(content_length.min(64 * 1024));
    body.extend_from_slice(&buf[head_len..len]);
    body.truncate(content_length);
    while body.len() < content_length {
        let mut chunk = [0u8; 16 * 1024];
        let want = (content_length - body.len()).min(chunk.len());
        let n = read_some(stream, &mut chunk[..want], deadline).ok_or(400u16)?;
        body.extend_from_slice(&chunk[..n]);
    }
    let json: serde_json::Value = serde_json::from_slice(&body).map_err(|_| 400u16)?;
    Ok(extract(entry, &json))
}

/// Busca la tarea del token recorriendo TODOS los registrados con `ct_eq` y sin
/// cortar antes, para no filtrar por tiempo cuál estuvo cerca.
fn lookup(inner: &Inner, presented: &[u8]) -> Option<Entry> {
    let map = inner.tokens.lock().unwrap_or_else(|e| e.into_inner());
    let mut found = None;
    for (token, entry) in map.iter() {
        if ct_eq(token.as_bytes(), presented) {
            found = Some(entry.clone());
        }
    }
    found
}

fn short_str(v: Option<&serde_json::Value>, max: usize) -> Option<String> {
    v.and_then(|v| v.as_str())
        .filter(|s| s.chars().count() <= max)
        .map(str::to_string)
}

fn short_bytes(v: Option<&serde_json::Value>, max: usize) -> Option<String> {
    v.and_then(|v| v.as_str())
        .filter(|s| s.len() <= max)
        .map(str::to_string)
}

fn extract(entry: Entry, json: &serde_json::Value) -> Option<HookEvent> {
    let kind = match json.get("hook_event_name")?.as_str()? {
        "PostToolUse" => HookKind::PostTool,
        "PreToolUse" => HookKind::PreTool,
        "Stop" => HookKind::Stop,
        "Notification" => HookKind::Notification,
        "PermissionRequest" => HookKind::Permission,
        _ => return None,
    };
    let input = json.get("tool_input");
    let file = short_str(input.and_then(|i| i.get("file_path")), MAX_FILE)
        .or_else(|| short_str(input.and_then(|i| i.get("path")), MAX_FILE))
        .or_else(|| short_str(input.and_then(|i| i.get("notebook_path")), MAX_FILE));
    // Solo una auditoría guarda el texto; una tarea de desarrollo lo descarta acá.
    let message = (entry.audit && kind == HookKind::Stop)
        .then(|| short_bytes(json.get("last_assistant_message"), MAX_MESSAGE))
        .flatten();
    Some(HookEvent {
        task: entry.task,
        kind,
        tool: short_str(json.get("tool_name"), MAX_TOOL),
        file,
        session_id: short_str(json.get("session_id"), MAX_SESSION),
        message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};

    fn server(max: usize, timeout: Duration) -> (HookServer, Receiver<HookEvent>) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let s = HookServer::start_with(
            move |e| {
                let _ = tx.lock().unwrap().send(e);
            },
            max,
            timeout,
        )
        .unwrap();
        (s, rx)
    }

    fn std_server() -> (HookServer, Receiver<HookEvent>) {
        server(MAX_CONNS, Duration::from_millis(1500))
    }

    fn send_raw(port: u16, raw: &[u8]) -> u16 {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let _ = s.write_all(raw);
        read_status(&mut s)
    }

    fn read_status(s: &mut TcpStream) -> u16 {
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        let text = String::from_utf8_lossy(&out);
        text.split(' ')
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or(0)
    }

    fn post(port: u16, token: Option<&str>, body: &str) -> u16 {
        let tok = token
            .map(|t| format!("X-Token: {t}\r\n"))
            .unwrap_or_default();
        let raw = format!(
            "POST /hook HTTP/1.1\r\nHost: x\r\n{tok}Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        send_raw(port, raw.as_bytes())
    }

    const POST_TOOL: &str = r#"{"hook_event_name":"PostToolUse","session_id":"s1","tool_name":"Edit","tool_input":{"file_path":"a/b.rs","content":"secreto"}}"#;

    #[test]
    fn evento_valido_post_tool() {
        let (s, rx) = std_server();
        let t = s.register("t1".into()).unwrap();
        assert_eq!(post(s.port(), Some(&t), POST_TOOL), 200);
        let e = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            e,
            HookEvent {
                task: "t1".into(),
                kind: HookKind::PostTool,
                tool: Some("Edit".into()),
                file: Some("a/b.rs".into()),
                session_id: Some("s1".into()),
                message: None,
            }
        );
    }

    #[test]
    fn stop_y_path_alternativo() {
        let (s, rx) = std_server();
        let t = s.register("t1".into()).unwrap();
        let stop = r#"{"hook_event_name":"Stop"}"#;
        assert_eq!(post(s.port(), Some(&t), stop), 200);
        let e = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(e.kind, HookKind::Stop);
        assert_eq!(e.file, None);
        let b = r#"{"hook_event_name":"PreToolUse","tool_input":{"path":"x.txt"}}"#;
        assert_eq!(post(s.port(), Some(&t), b), 200);
        let e = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            (e.kind, e.file.as_deref()),
            (HookKind::PreTool, Some("x.txt"))
        );
    }

    #[test]
    fn evento_desconocido_200_sin_evento() {
        let (s, rx) = std_server();
        let t = s.register("t1".into()).unwrap();
        let otro = r#"{"hook_event_name":"Otro"}"#;
        assert_eq!(post(s.port(), Some(&t), otro), 200);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }

    #[test]
    fn notebook_path_se_lee_como_archivo() {
        let (s, rx) = std_server();
        let t = s.register("t1".into()).unwrap();
        let body = r#"{"hook_event_name":"PostToolUse","tool_name":"NotebookEdit","tool_input":{"notebook_path":"C:/x/n.ipynb"}}"#;
        assert_eq!(post(s.port(), Some(&t), body), 200);
        let e = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(e.file.as_deref(), Some("C:/x/n.ipynb"));
        let body = format!(
            r#"{{"hook_event_name":"PostToolUse","tool_name":"NotebookEdit","tool_input":{{"notebook_path":"{}"}}}}"#,
            "c".repeat(1025)
        );
        assert_eq!(post(s.port(), Some(&t), &body), 200);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap().file, None);
    }

    #[test]
    fn campos_largos_se_descartan() {
        let (s, rx) = std_server();
        let t = s.register("t1".into()).unwrap();
        let body = format!(
            r#"{{"hook_event_name":"PostToolUse","tool_name":"{}","session_id":"{}","tool_input":{{"file_path":"{}"}}}}"#,
            "a".repeat(65),
            "b".repeat(129),
            "c".repeat(1025)
        );
        assert_eq!(post(s.port(), Some(&t), &body), 200);
        let e = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!((e.tool, e.file, e.session_id), (None, None, None));
        let body = format!(
            r#"{{"hook_event_name":"Stop","tool_name":"{}","tool_input":{{"file_path":"{}"}}}}"#,
            "a".repeat(64),
            "c".repeat(1024)
        );
        assert_eq!(post(s.port(), Some(&t), &body), 200);
        let e = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(e.tool.is_some() && e.file.is_some());
    }

    #[test]
    fn token_faltante_o_incorrecto_401() {
        let (s, rx) = std_server();
        let _t = s.register("t1".into()).unwrap();
        assert_eq!(post(s.port(), None, POST_TOOL), 401);
        assert_eq!(post(s.port(), Some(&"0".repeat(64)), POST_TOOL), 401);
        assert_eq!(post(s.port(), Some("corto"), POST_TOOL), 401);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }

    #[test]
    fn token_de_otra_tarea_y_desregistrado() {
        let (s, rx) = std_server();
        let a = s.register("A".into()).unwrap();
        let b = s.register("B".into()).unwrap();
        assert_eq!(post(s.port(), Some(&b), POST_TOOL), 200);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap().task, "B");
        s.unregister(&b);
        assert_eq!(post(s.port(), Some(&b), POST_TOOL), 401);
        assert_eq!(post(s.port(), Some(&a), POST_TOOL), 200);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap().task, "A");
    }

    #[test]
    fn pedidos_invalidos() {
        let (s, rx) = std_server();
        let t = s.register("t1".into()).unwrap();
        let p = s.port();
        assert_eq!(post(p, Some(&t), "{no json"), 400);
        let head = format!("POST /hook HTTP/1.1\r\nX-Token: {t}\r\n");
        assert_eq!(send_raw(p, format!("{head}\r\n").as_bytes()), 411);
        let dup = format!("{head}Content-Length: 2\r\ncontent-length: 2\r\n\r\n{{}}");
        assert_eq!(send_raw(p, dup.as_bytes()), 400);
        let dup_tok = format!("{head}X-Token: {t}\r\nContent-Length: 2\r\n\r\n{{}}");
        assert_eq!(send_raw(p, dup_tok.as_bytes()), 400);
        let dup_te = format!("{head}transfer-encoding: a\r\nTransfer-Encoding: b\r\n\r\n");
        assert_eq!(send_raw(p, dup_te.as_bytes()), 400);
        let chunked = format!("{head}Transfer-Encoding: chunked\r\n\r\n");
        assert_eq!(send_raw(p, chunked.as_bytes()), 400);
        let cl_malo = format!("{head}Content-Length: -1\r\n\r\n");
        assert_eq!(send_raw(p, cl_malo.as_bytes()), 400);
        assert_eq!(send_raw(p, b"GET /hook HTTP/1.1\r\n\r\n"), 405);
        let otra = format!("POST /otra HTTP/1.1\r\nX-Token: {t}\r\nContent-Length: 0\r\n\r\n");
        assert_eq!(send_raw(p, otra.as_bytes()), 404);
        let relleno = "a".repeat(9000);
        let enorme = format!("POST /hook HTTP/1.1\r\nX-Relleno: {relleno}\r\n\r\n");
        assert_eq!(send_raw(p, enorme.as_bytes()), 431);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn cabeceras_incompletas_timeout_y_sigue_vivo() {
        let (s, rx) = server(MAX_CONNS, Duration::from_millis(400));
        let t = s.register("t1".into()).unwrap();
        let mut mudo = TcpStream::connect(("127.0.0.1", s.port())).unwrap();
        mudo.write_all(b"POST /hook HTTP/1.1\r\nHost: x\r\n")
            .unwrap();
        // Otro cliente se atiende mientras el primero está colgado.
        assert_eq!(post(s.port(), Some(&t), POST_TOOL), 200);
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok());
        mudo.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let t0 = Instant::now();
        assert_eq!(read_status(&mut mudo), 400);
        assert!(t0.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn tope_de_conexiones() {
        let (s, rx) = server(2, Duration::from_millis(1500));
        let t = s.register("t1".into()).unwrap();
        let ocupadas: Vec<TcpStream> = (0..2)
            .map(|_| TcpStream::connect(("127.0.0.1", s.port())).unwrap())
            .collect();
        std::thread::sleep(Duration::from_millis(200));
        let mut extra = TcpStream::connect(("127.0.0.1", s.port())).unwrap();
        extra
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        assert_eq!(read_status(&mut extra), 0); // cerrada sin respuesta
        drop(ocupadas);
        let mut ok = 0;
        for _ in 0..20 {
            ok = post(s.port(), Some(&t), POST_TOOL);
            if ok == 200 {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(ok, 200);
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok());
    }

    #[test]
    fn cuerpo_gigante_413_con_evento_activity_solo_con_token_valido() {
        let (s, rx) = std_server();
        let t = s.register("t1".into()).unwrap();
        let head = |tok: &str| {
            format!(
                "POST /hook HTTP/1.1\r\nX-Token: {tok}\r\nContent-Length: {}\r\n\r\n",
                MAX_BODY + 1
            )
        };
        assert_eq!(send_raw(s.port(), head(&t).as_bytes()), 413);
        let e = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!((e.task.as_str(), e.kind), ("t1", HookKind::Activity));
        assert_eq!((e.tool, e.file, e.session_id), (None, None, None));
        assert_eq!(send_raw(s.port(), head(&"0".repeat(64)).as_bytes()), 401);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }

    #[test]
    fn cuerpo_de_200_kb_es_evento_normal() {
        let (s, rx) = std_server();
        let t = s.register("t1".into()).unwrap();
        let body = format!(
            r#"{{"hook_event_name":"PostToolUse","tool_name":"Write","tool_input":{{"file_path":"f.rs","content":"{}"}}}}"#,
            "x".repeat(200 * 1024)
        );
        assert_eq!(post(s.port(), Some(&t), &body), 200);
        let e = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            (e.kind, e.file.as_deref()),
            (HookKind::PostTool, Some("f.rs"))
        );
    }

    #[test]
    fn cuerpo_en_varios_pedazos_y_bytes_de_mas() {
        let (s, rx) = std_server();
        let t = s.register("t1".into()).unwrap();
        let body = r#"{"hook_event_name":"Stop"}"#;
        let head = format!(
            "POST /hook HTTP/1.1\r\nX-Token: {t}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let mut c = TcpStream::connect(("127.0.0.1", s.port())).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        c.write_all(head.as_bytes()).unwrap();
        for part in body.as_bytes().chunks(5) {
            c.write_all(part).unwrap();
            c.flush().unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = c.write_all(b"BASURA DE MAS");
        // El estado puede perderse: cerrar con bytes sin leer manda RST (anotado: drenar antes de cerrar).
        let _ = read_status(&mut c);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap().kind,
            HookKind::Stop
        );
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn content_length_mayor_que_lo_enviado_corta_por_plazo() {
        let (s, rx) = server(MAX_CONNS, Duration::from_millis(400));
        let t = s.register("t1".into()).unwrap();
        let raw = format!("POST /hook HTTP/1.1\r\nX-Token: {t}\r\nContent-Length: 100\r\n\r\n{{}}");
        assert_eq!(send_raw(s.port(), raw.as_bytes()), 400);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn shutdown_con_conexion_activa_no_cuelga() {
        let (s, _rx) = server(MAX_CONNS, Duration::from_millis(400));
        let mut c = TcpStream::connect(("127.0.0.1", s.port())).unwrap();
        c.write_all(b"POST /hook HTTP/1.1\r\n").unwrap();
        let t0 = Instant::now();
        s.shutdown();
        assert!(t0.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn apagado_no_emite_ni_registra() {
        let (s, rx) = std_server();
        let t = s.register("t1".into()).unwrap();
        // Conexión en curso que termina de enviarse después de apagar.
        let body = r#"{"hook_event_name":"Stop"}"#;
        let head = format!(
            "POST /hook HTTP/1.1\r\nX-Token: {t}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let mut c = TcpStream::connect(("127.0.0.1", s.port())).unwrap();
        c.write_all(head.as_bytes()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        s.shutdown();
        assert!(s.register("t2".into()).is_err());
        c.write_all(body.as_bytes()).unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());
    }

    #[test]
    fn campos_exactos_del_evento() {
        let e = HookEvent {
            task: "t".into(),
            kind: HookKind::Permission,
            tool: None,
            file: None,
            session_id: None,
            message: Some("secreto".into()),
        };
        assert!(!format!("{e:?}").contains("secreto"));
        let v = serde_json::to_value(&e).unwrap();
        let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["file", "kind", "session_id", "task", "tool"]);
        assert_eq!(v["kind"], "permission");
    }

    fn stop_con(msg: &str) -> String {
        serde_json::json!({"hook_event_name":"Stop","last_assistant_message":msg}).to_string()
    }

    #[test]
    fn stop_de_auditoria_trae_el_texto_y_el_de_desarrollo_no() {
        let (s, rx) = std_server();
        let audit = s.register_audit("a-1".into()).unwrap();
        let dev = s.register("t-1".into()).unwrap();
        assert_eq!(post(s.port(), Some(&audit), &stop_con("hola")), 200);
        let e = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(e.message.as_deref(), Some("hola"));
        assert_eq!(post(s.port(), Some(&dev), &stop_con("hola")), 200);
        let e = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!((e.kind, e.message), (HookKind::Stop, None));
        // Solo el Stop: otro evento de la auditoria no guarda texto.
        let post_tool = r#"{"hook_event_name":"PostToolUse","last_assistant_message":"x"}"#;
        assert_eq!(post(s.port(), Some(&audit), post_tool), 200);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap().message,
            None
        );
    }

    #[test]
    fn texto_ausente_no_string_o_enorme_no_se_guarda() {
        let (s, rx) = std_server();
        let audit = s.register_audit("a-1".into()).unwrap();
        let enorme = stop_con(&"x".repeat(MAX_MESSAGE + 1));
        let justo = stop_con(&"x".repeat(MAX_MESSAGE));
        let nada = r#"{"hook_event_name":"Stop"}"#;
        let num = r#"{"hook_event_name":"Stop","last_assistant_message":5}"#;
        for (body, hay) in [
            (enorme, false),
            (justo, true),
            (nada.into(), false),
            (num.into(), false),
        ] {
            assert_eq!(post(s.port(), Some(&audit), &body), 200);
            let e = rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(e.kind, HookKind::Stop);
            assert_eq!(e.message.is_some(), hay);
        }
    }

    #[test]
    fn ct_eq_casos() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"abcd"));
        assert!(ct_eq(b"", b""));
    }

    #[test]
    fn tokens_hex_y_distintos() {
        let (s, _rx) = std_server();
        let a = s.register("t".into()).unwrap();
        let b = s.register("t".into()).unwrap();
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn shutdown_cierra_el_puerto() {
        let (s, _rx) = std_server();
        let port = s.port();
        let inner = s.inner.clone();
        drop(s);
        // El hilo que acepta terminó (el `join` volvió) y el flag quedó activo.
        assert!(inner.stop.load(Ordering::SeqCst));
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_err());
    }
}
