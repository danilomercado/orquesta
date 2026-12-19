//! Gestor de terminales (PTY). La lógica no depende de Tauri: los eventos
//! llegan por un callback. Los comandos Tauri son una capa fina que lo
//! conecta a un `Channel` por terminal.
//! Nunca se loguea ni la salida ni lo escrito.

#[cfg(not(windows))]
compile_error!("Orquesta solo compila en Windows");

#[cfg(windows)]
pub(crate) mod job;
mod utf8;

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tauri::State;
use utf8::split_utf8;

const MAX_ROWS: u16 = 500;
const MAX_COLS: u16 = 1000;
const MAX_WRITE_BYTES: usize = 64 * 1024;
const MAX_TERMINALS: usize = 16;

/// Mensaje que viaja por el Channel. Lleva la etiqueta `kind`:
/// `{"kind":"data","data":"..."}` o `{"kind":"exit","code":0}`.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PtyEvent {
    /// Salida de la terminal, UTF-8 sin caracteres cortados.
    Data { data: String },
    /// El programa terminó solo (no por `close`).
    Exit { code: u32 },
}

/// Devuelve `false` si el evento no se pudo entregar (el front ya no escucha).
type Callback = Arc<dyn Fn(PtyEvent) -> bool + Send + Sync>;

type Sessions = Arc<Mutex<HashMap<String, Arc<Session>>>>;

/// Compuerta de salida de eventos. `kill` marca `closed` con `emit` tomado:
/// así, cuando `close` vuelve, ningún evento está en vuelo ni saldrá después.
struct Gate {
    closed: AtomicBool,
    emit: Mutex<()>,
}

enum Delivery {
    Sent,
    /// La app cerró la sesión: no se entrega nada más.
    Closed,
    /// El front ya no escucha.
    Failed,
}

/// Entrega un evento bajo la compuerta. `seal`: marca la sesión como cerrada
/// en el mismo turno (lo usa `Exit`: nada puede salir después).
///
/// IMPORTANTE: el callback corre con `gate.emit` tomado y puede tardar (el
/// `Channel::send` de Tauri puede esperar al hilo de UI, p. ej. con la
/// feature `tauri/tracing`, que evalúa JS). Por eso nada que corra en el hilo
/// de UI puede esperar esa compuerta: `on_page_load` usa
/// `close_all_detached` (mata en otro hilo) y `RunEvent::Exit` usa
/// `close_all_on_exit` (solo suelta el job). `close_all`/`close` toman la
/// compuerta y son para hilos que pueden esperar (Drop, comandos, tests).
fn emit(gate: &Gate, cb: &Callback, ev: PtyEvent, seal: bool) -> Delivery {
    let _turn = lock(&gate.emit);
    if gate.closed.load(Ordering::SeqCst) {
        Delivery::Closed
    } else {
        if seal {
            gate.closed.store(true, Ordering::SeqCst);
        }
        if cb(ev) {
            Delivery::Sent
        } else {
            Delivery::Failed
        }
    }
}

/// Texto de los bytes que quedaron cortados al EOF: un único U+FFFD.
fn flush_pending(pending: &[u8]) -> String {
    String::from_utf8_lossy(pending).into_owned()
}

/// Máximo que el vigilante espera el EOF del lector tras soltar el pseudoconsole
/// (red de seguridad contra un cuelgue; en el camino normal no se agota).
const EOF_TIMEOUT: Duration = Duration::from_secs(5);

/// Cada parte tiene su propio lock: el lock global solo protege el mapa.
struct Session {
    /// `None` cuando el programa terminó: se suelta el pseudoconsole para que el lector vea EOF.
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    writer: Mutex<Box<dyn Write + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    /// Job Object del árbol de procesos. Soltarlo (`take`) mata a todos.
    #[cfg(windows)]
    job: Mutex<Option<job::Job>>,
    /// Estado de cierre y orden de los eventos.
    gate: Arc<Gate>,
    on_end: Mutex<Option<EndHook>>,
}

impl Session {
    /// Corre `on_end` una sola vez (el `take` lo garantiza), sin locks tomados.
    fn run_on_end(&self) {
        let hook = lock(&self.on_end).take();
        if let Some(f) = hook {
            f();
        }
    }
}

pub struct PtyManager {
    /// `Arc` para que el hilo lector pueda cerrar su sesión sin tener el manager.
    sessions: Sessions,
    next_id: AtomicU32,
    /// Terminales en proceso de abrirse (cupo reservado, aún sin registrar).
    reserved: AtomicUsize,
    /// Sube en cada `close_all` (con el lock del mapa tomado).
    epoch: AtomicU64,
    max: usize,
}

impl Default for PtyManager {
    fn default() -> Self {
        Self::with_max(MAX_TERMINALS)
    }
}

/// Cupo reservado: se libera solo si `open` falla (o al registrar la sesión).
/// Guarda la época en que se reservó: si `close_all` corrió después, la
/// sesión nueva pertenece a una página que ya no existe.
struct Reservation<'a> {
    counter: &'a AtomicUsize,
    epoch: u64,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Qué programa lanzar. Siempre lo arma Rust (nunca viene del front): el
/// `claude.exe` de `task_start` (o `cmd.exe` en los tests).
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// `None`: el cwd de la app.
    pub cwd: Option<PathBuf>,
    /// Entorno COMPLETO del hijo (se parte de cero, no se hereda nada más).
    pub env: Vec<(OsString, OsString)>,
    /// Se ejecuta UNA vez cuando la sesión termina por cualquier camino (el
    /// programa sale, `close`, recarga, salida de la app). Si la sesión nunca
    /// llega a crearse, se suelta sin ejecutarse: quien lo arma debe limpiar
    /// con `Drop` (ver `agents::TaskCleanup`).
    pub on_end: Option<EndHook>,
}

pub type EndHook = Box<dyn FnOnce() + Send>;

/// Variables que NO se le pasan a `claude`:
/// - `CLAUDECODE`, `CLAUDE_CODE_ENTRYPOINT`, `CLAUDE_CODE_SSE_PORT`: las pone un
///   Claude Code que ya corre (por ejemplo si Orquesta se abrió desde una
///   sesión de `claude`). Un `claude` nuevo que las ve se cree anidado dentro
///   de esa sesión y puede negarse a arrancar o conectarse a su IDE/servidor.
/// - `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY`,
///   `GIT_ALTERNATE_OBJECT_DIRECTORIES`, `GIT_COMMON_DIR`, `GIT_NAMESPACE`,
///   `GIT_CEILING_DIRECTORIES`: cambian en qué repo opera `git`, y `claude` crea
///   el worktree con `git`: apuntarían al repo equivocado.
///
/// El resto (PATH, USERPROFILE, `GIT_SSH*`, `GIT_ASKPASS`, `ANTHROPIC_*`,
/// `NODE_OPTIONS`...) se hereda. Windows no distingue mayúsculas en los nombres.
const CLAUDE_ENV_BLOCKLIST: [&str; 11] = [
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SSE_PORT",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_CEILING_DIRECTORIES",
];

/// `base` sin las variables de `CLAUDE_ENV_BLOCKLIST`. Recibe el entorno por
/// parámetro para probarlo sin tocar el del proceso.
pub fn claude_env(
    base: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    base.into_iter()
        .filter(|(k, _)| {
            let k = k.to_string_lossy();
            !CLAUDE_ENV_BLOCKLIST
                .iter()
                .any(|b| k.eq_ignore_ascii_case(b))
        })
        .collect()
}

/// Por qué no se abrió la terminal. El tope se distingue por tipo, no por texto.
#[derive(Debug, PartialEq)]
pub enum OpenError {
    TooMany(String),
    Other(String),
}

impl OpenError {
    #[cfg(test)]
    fn into_message(self) -> String {
        match self {
            OpenError::TooMany(m) | OpenError::Other(m) => m,
        }
    }
}

impl From<String> for OpenError {
    fn from(m: String) -> Self {
        OpenError::Other(m)
    }
}

impl From<&str> for OpenError {
    fn from(m: &str) -> Self {
        OpenError::Other(m.into())
    }
}

/// `cmd.exe` fijo, solo para los tests: la app no abre terminales sin tarea.
#[cfg(test)]
fn shell_launch() -> Launch {
    Launch {
        program: "cmd.exe".into(),
        args: Vec::new(),
        cwd: None,
        env: std::env::vars_os().collect(),
        on_end: None,
    }
}

/// El entorno del hijo es exactamente `l.env` (`claude` necesita PATH,
/// USERPROFILE, etc., que vienen de la app); no se agrega ninguna variable.
fn builder(l: &Launch) -> CommandBuilder {
    let mut b = CommandBuilder::new(&l.program);
    b.env_clear();
    for (k, v) in &l.env {
        b.env(k, v);
    }
    b.args(&l.args);
    if let Some(cwd) = &l.cwd {
        b.cwd(cwd);
    }
    b
}

fn size(rows: u16, cols: u16) -> Result<PtySize, String> {
    if rows == 0 || cols == 0 || rows > MAX_ROWS || cols > MAX_COLS {
        return Err("tamaño inválido".into());
    }
    Ok(PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    })
}

impl PtyManager {
    pub(crate) fn with_max(max: usize) -> Self {
        PtyManager {
            sessions: Arc::default(),
            next_id: AtomicU32::new(0),
            reserved: AtomicUsize::new(0),
            epoch: AtomicU64::new(0),
            max,
        }
    }

    /// Reserva un cupo. El chequeo y la reserva ocurren con el lock del mapa
    /// tomado, así dos `open` concurrentes no pueden pasar del tope; el lock
    /// se suelta antes de lanzar nada.
    fn reserve(&self) -> Result<Reservation<'_>, OpenError> {
        let map = self.lock();
        if map.len() + self.reserved.load(Ordering::SeqCst) >= self.max {
            return Err(OpenError::TooMany(format!(
                "Se alcanzó el máximo de {} terminales abiertas",
                self.max
            )));
        }
        self.reserved.fetch_add(1, Ordering::SeqCst);
        Ok(Reservation {
            counter: &self.reserved,
            epoch: self.epoch.load(Ordering::SeqCst),
        })
    }

    /// Abre una terminal con `cmd.exe` (solo tests). `on_event` se llama desde hilos
    /// propios con la salida y, si el programa termina solo, el aviso.
    #[cfg(test)]
    pub fn open<F>(&self, rows: u16, cols: u16, on_event: F) -> Result<String, String>
    where
        F: Fn(PtyEvent) -> bool + Send + Sync + 'static,
    {
        self.open_with(rows, cols, shell_launch(), on_event, attach_job)
    }

    /// Abre una terminal con `claude.exe`. Justo antes de lanzar se re-verifica
    /// el programa (ver `verify_claude_exe`) y se lo abre sin `FILE_SHARE_DELETE`
    /// ni `FILE_SHARE_WRITE`: mientras ese handle viva (hasta que termina el
    /// spawn) nadie puede renombrar, borrar ni pisar el `.exe`. Si algo falla, no
    /// se lanza nada.
    pub fn open_claude<F>(
        &self,
        rows: u16,
        cols: u16,
        launch: Launch,
        on_event: F,
    ) -> Result<String, OpenError>
    where
        F: Fn(PtyEvent) -> bool + Send + Sync + 'static,
    {
        const NOT_FOUND: &str = "no se encontró claude.exe";
        crate::agents::command::verify_claude_exe(&launch.program).map_err(|_| NOT_FOUND)?;
        let _pin = pin_exe(&launch.program).ok_or(NOT_FOUND)?;
        self.open_inner(rows, cols, launch, on_event, attach_job)
    }

    /// `open_inner` con los errores como texto (para los tests).
    #[cfg(test)]
    fn open_with<F, A>(
        &self,
        rows: u16,
        cols: u16,
        launch: Launch,
        on_event: F,
        attach: A,
    ) -> Result<String, String>
    where
        F: Fn(PtyEvent) -> bool + Send + Sync + 'static,
        A: FnOnce(&job::Job, &(dyn Child + Send + Sync)) -> Result<(), String>,
    {
        self.open_inner(rows, cols, launch, on_event, attach)
            .map_err(OpenError::into_message)
    }

    /// Abre con un `Launch` y la asignación al job inyectable (para probar el error).
    fn open_inner<F, A>(
        &self,
        rows: u16,
        cols: u16,
        mut launch: Launch,
        on_event: F,
        attach: A,
    ) -> Result<String, OpenError>
    where
        F: Fn(PtyEvent) -> bool + Send + Sync + 'static,
        A: FnOnce(&job::Job, &(dyn Child + Send + Sync)) -> Result<(), String>,
    {
        let on_event: Callback = Arc::new(on_event);
        // Si algo falla más abajo, `reservation` se suelta y devuelve el cupo.
        let reservation = self.reserve()?;
        let pair = native_pty_system()
            .openpty(size(rows, cols)?)
            .map_err(|e| format!("no se pudo abrir la terminal: {e}"))?;
        // Reader y writer primero: si fallan, todavía no hay hijo que matar.
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("no se pudo leer la terminal: {e}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("no se pudo escribir en la terminal: {e}"))?;
        // El job se crea antes de lanzar: si falla, no hay hijo que matar.
        #[cfg(windows)]
        let job = job::Job::new()?;
        let mut child = pair
            .slave
            .spawn_command(builder(&launch))
            .map_err(|e| format!("no se pudo lanzar el programa: {e}"))?;
        drop(pair.slave);
        // Hay una ventana mínima entre el spawn y la asignación: portable-pty
        // llama a CreateProcessW sin CREATE_SUSPENDED, así que el hijo corre
        // un instante fuera del job. En producción este camino es solo
        // `claude.exe`; los procesos de arranque quedan dentro del job (test
        // `los_procesos_de_arranque_quedan_en_el_job`). Verificarlo con el
        // `claude` real queda para la prueba del lote.
        #[cfg(windows)]
        let attached = attach(&job, &*child);
        #[cfg(windows)]
        abort_on_err(&mut child, attached)?;

        let id = format!("pty-{}", self.next_id.fetch_add(1, Ordering::Relaxed) + 1);
        let session = Arc::new(Session {
            master: Mutex::new(Some(pair.master)),
            writer: Mutex::new(writer),
            child: Mutex::new(child),
            #[cfg(windows)]
            job: Mutex::new(Some(job)),
            gate: Arc::new(Gate {
                closed: AtomicBool::new(false),
                emit: Mutex::new(()),
            }),
            on_end: Mutex::new(launch.on_end.take()),
        });
        // Registrar y liberar la reserva con el lock tomado: la cuenta
        // (mapa + reservas) nunca queda por debajo de lo real.
        {
            let mut map = self.lock();
            if self.epoch.load(Ordering::SeqCst) != reservation.epoch {
                // `close_all` corrió mientras se abría (F5 / recarga): el
                // front que la pidió ya no existe y nadie cerraría esta sesión.
                drop(map);
                kill(&session);
                return Err("La página se recargó mientras se abría la terminal".into());
            }
            map.insert(id.clone(), session.clone());
            drop(reservation);
        }

        let out = on_event.clone();
        let sessions = self.sessions.clone();
        let reader_id = id.clone();
        let reader_gate = session.gate.clone();
        // Canal de aviso "el lector terminó": el lector es dueño del `Sender` y
        // lo suelta al terminar (EOF, error o front ido). El vigilante espera
        // en el `Receiver`, que se despierta con `Disconnected`.
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let _done = done_tx;
            let mut buf = [0u8; 4096];
            let mut pending: Vec<u8> = Vec::new();
            let mut orphan = false;
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break; // EOF: ya no queda salida por leer
                }
                pending.extend_from_slice(&buf[..n]);
                let (text, rest) = split_utf8(&pending);
                pending = rest;
                if text.is_empty() {
                    continue;
                }
                match emit(&reader_gate, &out, PtyEvent::Data { data: text }, false) {
                    Delivery::Sent => {}
                    Delivery::Closed => break,
                    Delivery::Failed => {
                        orphan = true;
                        break;
                    }
                }
            }
            // Un carácter que quedó cortado en el EOF se entrega como U+FFFD.
            if !pending.is_empty() && !orphan {
                let data = flush_pending(&pending);
                let _ = emit(&reader_gate, &out, PtyEvent::Data { data }, false);
            }
            // Nadie escucha: se cierra la sesión (idempotente) con el reader ya
            // soltado. El lector solo conoce el mapa y su id.
            drop(reader);
            if orphan {
                close_session(&sessions, &reader_id);
            }
        });
        // Vigilante: en Windows el lector no ve EOF mientras el pseudoconsole
        // siga abierto, así que se consulta el estado del proceso. Al terminar:
        // 1. suelta el master (ClosePseudoConsole): ConPTY vuelca lo pendiente y cierra;
        // 2. espera a que el lector llegue al EOF y entregue toda la salida;
        // 3. recién entonces manda `Exit` y cierra la sesión (cupo y job).
        // No puede trabarse: el lector sigue leyendo mientras se suelta el master,
        // y la espera tiene tope.
        let watcher_sessions = self.sessions.clone();
        let watcher_id = id.clone();
        std::thread::spawn(move || {
            while !session.gate.closed.load(Ordering::SeqCst) {
                let status = lock(&session.child).try_wait();
                match status {
                    Ok(Some(st)) => {
                        // Sin el lock del master tomado durante ClosePseudoConsole.
                        let master = lock(&session.master).take();
                        drop(master);
                        // Si salta el timeout la salida queda truncada; igual `Exit`
                        // sella la sesión en su turno, así ninguna `Data` sale después.
                        let _ = done_rx.recv_timeout(EOF_TIMEOUT);
                        let code = st.exit_code();
                        let _ = emit(&session.gate, &on_event, PtyEvent::Exit { code }, true);
                        // Terminó solo: se libera el cupo y el job (mata lo que
                        // haya dejado). `close` posterior es inofensivo.
                        close_session(&watcher_sessions, &watcher_id);
                        return;
                    }
                    Ok(None) => {}
                    Err(_) => {
                        close_session(&watcher_sessions, &watcher_id);
                        return;
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        Ok(id)
    }

    /// Clona la sesión bajo el lock global y lo suelta antes de hacer I/O.
    fn get(&self, id: &str) -> Result<Arc<Session>, String> {
        self.lock()
            .get(id)
            .cloned()
            .ok_or_else(|| "terminal inexistente".to_string())
    }

    pub fn write(&self, id: &str, data: &str) -> Result<(), String> {
        if data.len() > MAX_WRITE_BYTES {
            return Err("texto demasiado largo".into());
        }
        let s = self.get(id)?;
        let mut w = lock(&s.writer);
        w.write_all(data.as_bytes())
            .and_then(|_| w.flush())
            .map_err(|e| format!("no se pudo escribir: {e}"))
    }

    pub fn resize(&self, id: &str, rows: u16, cols: u16) -> Result<(), String> {
        let new_size = size(rows, cols)?;
        let s = self.get(id)?;
        lock(&s.master)
            .as_ref()
            .ok_or_else(|| "la terminal ya terminó".to_string())?
            .resize(new_size)
            .map_err(|e| format!("no se pudo redimensionar: {e}"))
    }

    /// Cierra la terminal. Idempotente: un id ya cerrado o desconocido
    /// devuelve `Ok(())`.
    pub fn close(&self, id: &str) -> Result<(), String> {
        close_session(&self.sessions, id);
        Ok(())
    }

    /// Cierra todas las terminales (al salir de la app): el kill es sincrónico.
    pub fn close_all(&self) {
        for s in self.drain_all() {
            kill(&s);
        }
    }

    /// Para `RunEvent::Exit` (hilo de UI): vacía el mapa y suelta solo el job
    /// de cada sesión; `KILL_ON_JOB_CLOSE` mata el árbol. No toma la compuerta
    /// de eventos ni espera a ningún proceso.
    pub fn close_all_on_exit(&self) {
        for s in self.drain_all() {
            drop(lock(&s.job).take());
            s.run_on_end();
        }
    }

    /// Para el hilo de UI (`on_page_load`): solo vacía el mapa y sube la
    /// época (rápido, bajo el lock del mapa); el kill corre en otro hilo.
    pub fn close_all_detached(&self) {
        let all = self.drain_all();
        if all.is_empty() {
            return;
        }
        std::thread::spawn(move || {
            for s in all {
                kill(&s);
            }
        });
    }

    fn drain_all(&self) -> Vec<Arc<Session>> {
        let mut map = self.lock();
        // La época sube con el lock tomado: un `open` en curso lo detecta al registrarse.
        self.epoch.fetch_add(1, Ordering::SeqCst);
        map.drain().map(|(_, s)| s).collect()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Arc<Session>>> {
        lock(&self.sessions)
    }
}

/// Saca la sesión del mapa (lock corto) y la mata ya sin el lock. La usan
/// `close` y el lector cuando el front dejó de escuchar.
fn close_session(sessions: &Mutex<HashMap<String, Arc<Session>>>, id: &str) {
    let removed = lock(sessions).remove(id);
    if let Some(s) = removed {
        kill(&s);
    } // al soltar la sesión se cierra el master y el hilo lector termina
}

/// Abre `p` solo para lectura y compartiendo solo lectura. `None` si no se puede
/// abrir o no es un archivo. El handle abierto se usa de "candado".
fn pin_exe(p: &std::path::Path) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(p)
        .ok()?;
    f.metadata().ok()?.is_file().then_some(f)
}

/// Asigna el hijo al job con el handle de proceso que da portable-pty.
#[cfg(windows)]
fn attach_job(job: &job::Job, child: &(dyn Child + Send + Sync)) -> Result<(), String> {
    child
        .as_raw_handle()
        .ok_or_else(|| "el programa no tiene handle".to_string())
        .and_then(|h| job.assign_handle(h))
}

/// Si la asignación falló, mata y espera al hijo para no dejarlo vivo.
#[cfg(windows)]
fn abort_on_err(
    child: &mut Box<dyn Child + Send + Sync>,
    r: Result<(), String>,
) -> Result<(), String> {
    if r.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    r
}

fn kill(s: &Session) {
    {
        // Con `emit` tomado: no hay evento en vuelo y los siguientes se descartan.
        let _turn = lock(&s.gate.emit);
        s.gate.closed.store(true, Ordering::SeqCst);
    }
    // Cierra el job: Windows mata el árbol entero (hijo y nietos).
    #[cfg(windows)]
    drop(lock(&s.job).take());
    {
        let mut child = lock(&s.child);
        let _ = child.kill();
        let _ = child.wait();
    }
    s.run_on_end();
}

fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Drop for PtyManager {
    fn drop(&mut self) {
        self.close_all();
    }
}

/// ¿Hay que cerrar todas las terminales con este evento de carga de página?
/// Solo en `Started`: la página vieja se descarta (F5, recarga de Vite) y su
/// `Channel` puede no dar error al enviar. El front nuevo abre sus PTY recién
/// después de cargar (hay `Finished` de por medio), así que cerrar en `Started`
/// no puede pisar una sesión nueva; en `Finished` sí podría.
pub fn should_close_on_page_load(event: tauri::webview::PageLoadEvent) -> bool {
    matches!(event, tauri::webview::PageLoadEvent::Started)
}

/// Corre trabajo bloqueante (I/O de PTY, `wait`) fuera del hilo principal.
async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("tarea interrumpida: {e}"))?
}

#[tauri::command]
pub async fn pty_write(
    state: State<'_, Arc<PtyManager>>,
    id: String,
    data: String,
) -> Result<(), String> {
    let m = state.inner().clone();
    blocking(move || m.write(&id, &data)).await
}

#[tauri::command]
pub async fn pty_resize(
    state: State<'_, Arc<PtyManager>>,
    id: String,
    rows: u16,
    cols: u16,
) -> Result<(), String> {
    let m = state.inner().clone();
    blocking(move || m.resize(&id, rows, cols)).await
}

#[tauri::command]
pub async fn pty_close(state: State<'_, Arc<PtyManager>>, id: String) -> Result<(), String> {
    let m = state.inner().clone();
    blocking(move || m.close(&id)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;

    /// Lanza un proceso largo en segundo plano y devuelve los PIDs del job
    /// que no son el hijo directo (los nietos).
    #[cfg(windows)]
    fn lanzar_nieto(m: &PtyManager, id: &str, s: &Session) -> Vec<u32> {
        // ConPTY espera la respuesta al pedido de posición del cursor para arrancar.
        m.write(id, "\x1b[1;1R").unwrap();
        m.write(id, "start /b ping -n 30 127.0.0.1 >nul\r\n")
            .unwrap();
        let hijo = lock(&s.child).process_id().unwrap();
        let mut nietos = Vec::new();
        let hay = job::wait_until(|| {
            let pids = lock(&s.job).as_ref().unwrap().process_ids().unwrap();
            nietos = pids.into_iter().filter(|p| *p != hijo).collect();
            !nietos.is_empty()
        });
        assert!(hay, "el nieto no apareció en el job");
        nietos
    }

    fn open_with_channel(m: &PtyManager) -> (String, mpsc::Receiver<PtyEvent>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let id = m
            .open(24, 80, move |ev| lock(&tx).send(ev).is_ok())
            .expect("abrir");
        (id, rx)
    }

    /// Como `open_with_channel`, pero con un consumidor lento: cada bloque de
    /// datos tarda en entregarse (simula un front ocupado). El lector queda
    /// muy detrás del programa, que termina mucho antes.
    fn open_lento(m: &PtyManager) -> (String, mpsc::Receiver<PtyEvent>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let id = m
            .open(24, 80, move |ev| {
                if matches!(ev, PtyEvent::Data { .. }) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                lock(&tx).send(ev).is_ok()
            })
            .expect("abrir");
        (id, rx)
    }

    /// Junta la salida hasta que `done(salida)` o llegue `Exit` (o 10 s).
    /// Responde al `ESC[6n` con que ConPTY pide la posición del cursor.
    fn pump(
        m: &PtyManager,
        id: &str,
        rx: &mpsc::Receiver<PtyEvent>,
        done: impl Fn(&str) -> bool,
    ) -> (String, Option<u32>) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let (mut out, mut replied) = (String::new(), false);
        while Instant::now() < deadline && !done(&out) {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(PtyEvent::Data { data }) => {
                    out.push_str(&data);
                    if !replied && out.contains("\x1b[6n") {
                        replied = true;
                        m.write(id, "\x1b[1;1R").unwrap();
                    }
                }
                Ok(PtyEvent::Exit { code }) => return (out, Some(code)),
                Err(_) => {}
            }
        }
        (out, None)
    }

    #[test]
    fn el_tope_por_defecto_es_16_y_el_mensaje_es_claro() {
        assert_eq!(MAX_TERMINALS, 16);
        let m = PtyManager::default();
        assert_eq!(m.max, 16);
        m.reserved.store(16, Ordering::SeqCst);
        assert_eq!(
            m.open(24, 80, |_| true).unwrap_err(),
            "Se alcanzó el máximo de 16 terminales abiertas"
        );
    }

    #[test]
    fn pasado_el_tope_falla_y_al_cerrar_una_se_puede_abrir_otra() {
        let m = PtyManager::with_max(2);
        let (a, _ra) = open_with_channel(&m);
        let (_b, _rb) = open_with_channel(&m);
        let err = m.open(24, 80, |_| true).unwrap_err();
        assert_eq!(err, "Se alcanzó el máximo de 2 terminales abiertas");
        m.close(&a).unwrap();
        let (_c, _rc) = open_with_channel(&m);
        assert!(m.open(24, 80, |_| true).is_err());
        m.close_all();
    }

    #[cfg(windows)]
    #[test]
    fn un_open_fallido_no_consume_cupo() {
        let m = PtyManager::with_max(1);
        for _ in 0..3 {
            let r = m.open_with(24, 80, shell_launch(), |_| true, |_, _| Err("fallo".into()));
            assert_eq!(r.unwrap_err(), "fallo");
        }
        assert!(m.open(0, 80, |_| true).is_err()); // tamaño inválido
        assert_eq!(m.reserved.load(Ordering::SeqCst), 0);
        let (_id, _rx) = open_with_channel(&m);
        m.close_all();
    }

    #[test]
    fn opens_concurrentes_nunca_superan_el_tope() {
        let m = Arc::new(PtyManager::with_max(3));
        let barrier = Arc::new(std::sync::Barrier::new(8));
        let hilos: Vec<_> = (0..8)
            .map(|_| {
                let (m, b) = (m.clone(), barrier.clone());
                std::thread::spawn(move || {
                    b.wait();
                    m.open(24, 80, |_| true)
                })
            })
            .collect();
        let ok = hilos
            .into_iter()
            .map(|h| h.join().expect("sin pánico"))
            .filter(Result::is_ok)
            .count();
        assert_eq!(ok, 3);
        assert_eq!(m.lock().len(), 3);
        assert_eq!(m.reserved.load(Ordering::SeqCst), 0);
        m.close_all();
    }

    #[cfg(windows)]
    #[test]
    fn si_el_front_no_escucha_se_cierra_la_sesion_y_sus_procesos() {
        let m = PtyManager::default();
        let escucha = Arc::new(AtomicBool::new(true));
        let flag = escucha.clone();
        let id = m
            .open(24, 80, move |_| flag.load(Ordering::SeqCst))
            .unwrap();
        let s = m.get(&id).unwrap();
        let nietos = lanzar_nieto(&m, &id, &s);
        // El front "se va": el próximo bloque de salida no se puede entregar.
        escucha.store(false, Ordering::SeqCst);
        m.write(&id, "echo hola\r\n").unwrap();
        assert!(job::wait_until(|| m.lock().is_empty()), "sesión abierta");
        assert!(m.write(&id, "x").is_err());
        for p in nietos {
            assert!(job::wait_until(|| !job::process_alive(p)), "nieto vivo");
        }
        assert!(job::wait_until(|| lock(&s.child)
            .try_wait()
            .unwrap()
            .is_some()));
    }

    #[cfg(windows)]
    #[test]
    fn close_all_durante_un_open_descarta_la_sesion_nueva() {
        let m = Arc::new(PtyManager::default());
        let pid = std::cell::Cell::new(0);
        let m2 = m.clone();
        // Simula F5 en medio del open: close_all corre tras el spawn.
        let r = m.open_with(
            24,
            80,
            shell_launch(),
            |_| true,
            |_, child| {
                pid.set(child.process_id().unwrap());
                m2.close_all();
                Ok(())
            },
        );
        assert_eq!(
            r.unwrap_err(),
            "La página se recargó mientras se abría la terminal"
        );
        assert!(m.lock().is_empty(), "sesión registrada");
        assert_eq!(m.reserved.load(Ordering::SeqCst), 0);
        assert!(
            job::wait_until(|| !job::process_alive(pid.get())),
            "hijo vivo"
        );
        // Un open posterior funciona normal.
        let (_id, _rx) = open_with_channel(&m);
        m.close_all();
    }

    #[cfg(windows)]
    #[test]
    fn al_terminar_solo_se_libera_el_cupo_y_mueren_los_nietos() {
        let m = PtyManager::with_max(1);
        let (id, rx) = open_with_channel(&m);
        let s = m.get(&id).unwrap();
        let nietos = lanzar_nieto(&m, &id, &s);
        m.write(&id, "exit\r\n").unwrap();
        let (out, code) = pump(&m, &id, &rx, |_| false);
        assert_eq!(code, Some(0), "salida: {out:?}");
        assert!(job::wait_until(|| m.lock().is_empty()), "sesión en el mapa");
        for p in nietos {
            assert!(job::wait_until(|| !job::process_alive(p)), "nieto vivo");
        }
        // Tras `Exit`, escribir da id inexistente y cerrar es inofensivo.
        assert_eq!(m.write(&id, "x").unwrap_err(), "terminal inexistente");
        assert!(m.close(&id).is_ok());
        // El cupo se liberó: con tope 1 se puede abrir otra.
        let (_id2, _rx2) = open_with_channel(&m);
        m.close_all();
    }

    #[test]
    fn solo_started_cierra_las_terminales() {
        use tauri::webview::PageLoadEvent::{Finished, Started};
        assert!(should_close_on_page_load(Started));
        assert!(!should_close_on_page_load(Finished));
    }

    #[test]
    fn id_inexistente_devuelve_error() {
        let m = PtyManager::default();
        assert!(m.write("nope", "x").is_err());
        assert!(m.resize("nope", 10, 10).is_err());
    }

    #[test]
    fn tamano_cero_es_error() {
        let m = PtyManager::default();
        assert!(m.open(0, 80, |_| true).is_err());
        let (id, _rx) = open_with_channel(&m);
        assert!(m.resize(&id, 0, 0).is_err());
        m.close(&id).unwrap();
    }

    #[test]
    fn topes_de_tamano_en_el_limite() {
        let m = PtyManager::default();
        let (id, _rx) = open_with_channel(&m);
        assert!(m.resize(&id, MAX_ROWS, MAX_COLS).is_ok());
        assert!(m.resize(&id, 1, 1).is_ok());
        assert!(m.resize(&id, MAX_ROWS + 1, 80).is_err());
        assert!(m.resize(&id, 24, MAX_COLS + 1).is_err());
        assert!(m.open(MAX_ROWS + 1, 80, |_| true).is_err());
        assert!(m.open(24, MAX_COLS + 1, |_| true).is_err());
        m.close(&id).unwrap();
    }

    #[test]
    fn tope_de_escritura_en_el_limite() {
        let m = PtyManager::default();
        let (id, _rx) = open_with_channel(&m);
        let exceso = "texto demasiado largo";
        assert!(m.write(&id, &"a".repeat(MAX_WRITE_BYTES)).is_ok());
        assert_eq!(
            m.write(&id, &"a".repeat(MAX_WRITE_BYTES + 1)).unwrap_err(),
            exceso
        );
        // Fuera de tope falla por el tope aunque el id no exista, sin tocar nada.
        assert_eq!(
            m.write("nope", &"a".repeat(MAX_WRITE_BYTES + 1))
                .unwrap_err(),
            exceso
        );
        // Dentro del tope, un id inexistente falla por otra causa.
        assert_eq!(m.write("nope", "x").unwrap_err(), "terminal inexistente");
        m.close(&id).unwrap();
    }

    #[test]
    fn cerrar_dos_veces_no_rompe() {
        let m = PtyManager::default();
        let (id, _rx) = open_with_channel(&m);
        assert!(m.close(&id).is_ok());
        assert!(m.close(&id).is_ok());
        assert!(m.close("nunca-existio").is_ok());
        assert!(m.write(&id, "x").is_err());
    }

    #[test]
    fn close_concurrente_con_write() {
        let m = Arc::new(PtyManager::default());
        let (id, _rx) = open_with_channel(&m);
        // 4 escritores + el que cierra arrancan juntos.
        let barrier = Arc::new(std::sync::Barrier::new(5));
        let writers: Vec<_> = (0..4)
            .map(|_| {
                let (m, id, b) = (m.clone(), id.clone(), barrier.clone());
                std::thread::spawn(move || {
                    b.wait();
                    for _ in 0..50 {
                        let _ = m.write(&id, "x");
                    }
                })
            })
            .collect();
        let closer = {
            let (m, id, b) = (m.clone(), id.clone(), barrier.clone());
            std::thread::spawn(move || {
                b.wait();
                m.close(&id)
            })
        };
        for w in writers {
            w.join().expect("write sin pánico");
        }
        assert!(closer.join().expect("close sin pánico").is_ok());
        assert_eq!(m.write(&id, "x").unwrap_err(), "terminal inexistente");
    }

    #[test]
    fn close_all_cierra_todo_y_mata_los_hijos() {
        let m = PtyManager::default();
        let (a, _ra) = open_with_channel(&m);
        let (b, _rb) = open_with_channel(&m);
        let (sa, sb) = (m.get(&a).unwrap(), m.get(&b).unwrap());
        m.close_all();
        for (id, s) in [(&a, sa), (&b, sb)] {
            assert!(m.write(id, "x").is_err());
            assert!(m.resize(id, 10, 10).is_err());
            assert!(lock(&s.child).try_wait().unwrap().is_some(), "hijo vivo");
        }
        assert!(m.lock().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn cerrar_la_terminal_mata_al_nieto() {
        let m = PtyManager::default();
        let (id, _rx) = open_with_channel(&m);
        let s = m.get(&id).unwrap();
        let nietos = lanzar_nieto(&m, &id, &s);
        assert!(nietos.iter().all(|p| job::process_alive(*p)));
        m.close(&id).unwrap();
        for p in nietos {
            assert!(job::wait_until(|| !job::process_alive(p)), "nieto {p} vivo");
        }
    }

    #[cfg(windows)]
    fn ping_boxed() -> (u32, Box<dyn Child + Send + Sync>) {
        let c = std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("lanzar ping");
        (c.id(), Box::new(c))
    }

    #[cfg(windows)]
    #[test]
    fn abort_on_err_mata_al_hijo_si_hubo_error() {
        let (pid, mut child) = ping_boxed();
        assert!(job::process_alive(pid));
        let r = abort_on_err(&mut child, Err("falló".into()));
        assert_eq!(r.unwrap_err(), "falló");
        // Sin esperas: la función ya hizo kill y wait.
        assert!(!job::process_alive(pid), "hijo vivo");
    }

    #[cfg(windows)]
    #[test]
    fn abort_on_err_deja_vivo_al_hijo_si_todo_salio_bien() {
        let (pid, mut child) = ping_boxed();
        assert!(abort_on_err(&mut child, Ok(())).is_ok());
        assert!(job::process_alive(pid), "hijo muerto");
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn si_falla_la_asignacion_el_hijo_muere_y_no_hay_sesion() {
        let m = PtyManager::default();
        let pid = std::cell::Cell::new(0);
        let r = m.open_with(
            24,
            80,
            shell_launch(),
            |_| true,
            |_, child| {
                pid.set(child.process_id().unwrap());
                Err("fallo inyectado".into())
            },
        );
        assert_eq!(r.unwrap_err(), "fallo inyectado");
        assert_ne!(pid.get(), 0);
        assert!(m.lock().is_empty(), "sesión registrada");
        assert!(
            job::wait_until(|| !job::process_alive(pid.get())),
            "hijo vivo"
        );
    }

    /// Anotación Media de T1.6: un nieto lanzado apenas arranca el programa (sin
    /// esperar input, a diferencia de `cmd.exe` interactivo) queda dentro del job
    /// y al cerrar la sesión no queda vivo. NO prueba la carrera spawn->asignación
    /// con el `claude` real: eso se verifica a mano.
    #[cfg(windows)]
    #[test]
    fn los_procesos_de_arranque_quedan_en_el_job() {
        let m = PtyManager::default();
        let launch = Launch {
            program: "cmd.exe".into(),
            args: vec!["/c".into(), "ping -n 8 127.0.0.1 >nul".into()],
            cwd: None,
            env: std::env::vars_os().collect(),
            on_end: None,
        };
        let id = m
            .open_with(24, 80, launch, |_| true, attach_job)
            .expect("abrir");
        let s = m.get(&id).unwrap();
        // ConPTY espera la respuesta al pedido de posición del cursor para arrancar.
        m.write(&id, "\x1b[1;1R").unwrap();
        let hijo = lock(&s.child).process_id().unwrap();
        let mut nietos = Vec::new();
        let hay = job::wait_until(|| {
            let pids = lock(&s.job).as_ref().unwrap().process_ids().unwrap();
            nietos = pids.into_iter().filter(|p| *p != hijo).collect();
            !nietos.is_empty()
        });
        assert!(hay, "el hijo de arranque no está en el job");
        assert!(nietos.iter().all(|p| job::process_alive(*p)));
        m.close(&id).unwrap();
        for p in nietos {
            assert!(job::wait_until(|| !job::process_alive(p)), "nieto {p} vivo");
        }
    }

    #[cfg(windows)]
    #[test]
    fn close_all_mata_a_los_nietos() {
        let m = PtyManager::default();
        let (a, _ra) = open_with_channel(&m);
        let (b, _rb) = open_with_channel(&m);
        let (sa, sb) = (m.get(&a).unwrap(), m.get(&b).unwrap());
        let mut nietos = lanzar_nieto(&m, &a, &sa);
        nietos.extend(lanzar_nieto(&m, &b, &sb));
        m.close_all();
        for p in nietos {
            assert!(job::wait_until(|| !job::process_alive(p)), "nieto {p} vivo");
        }
    }

    #[test]
    fn avisa_cuando_el_programa_termina_solo() {
        let m = PtyManager::default();
        let (id, rx) = open_with_channel(&m);
        m.write(&id, "exit\r\n").unwrap();
        let (out, code) = pump(&m, &id, &rx, |_| false);
        assert_eq!(code, Some(0), "salida: {out:?}");
        m.close(&id).unwrap();
    }

    /// Espera (con tope) a que el canal se desconecte; falla si llega algo.
    fn assert_sin_mas_eventos(rx: &mpsc::Receiver<PtyEvent>) {
        // Desconectado (lo normal) o tope de 5 s: ambos son "sin más eventos".
        if let Ok(ev) = rx.recv_timeout(Duration::from_secs(5)) {
            panic!("evento inesperado: {ev:?}");
        }
    }

    #[test]
    fn nada_llega_despues_de_close() {
        let m = PtyManager::default();
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let cerrado = Arc::new(AtomicBool::new(false));
        let violacion = Arc::new(AtomicBool::new(false));
        let (c, v) = (cerrado.clone(), violacion.clone());
        let id = m
            .open(24, 80, move |ev| {
                // Cualquier evento con la sesión ya cerrada es una falla.
                if c.load(Ordering::SeqCst) {
                    v.store(true, Ordering::SeqCst);
                }
                lock(&tx).send(ev).is_ok()
            })
            .unwrap();
        m.write(&id, "for /l %i in (1,1,200000) do @echo xxxxxxxx\r\n")
            .unwrap();
        let (out, code) = pump(&m, &id, &rx, |o| o.contains("xxxxxxxx"));
        assert!(code.is_none() && out.contains("xxxxxxxx"), "{out:?}");
        m.close(&id).unwrap();
        // `close` garantiza que nada se emite después de volver.
        cerrado.store(true, Ordering::SeqCst);
        // Espera a que terminen los hilos (el canal se desconecta) para dar
        // chance a un evento tardío.
        while rx.recv_timeout(Duration::from_secs(5)).is_ok() {}
        assert!(!violacion.load(Ordering::SeqCst), "evento tras close");
    }

    #[test]
    fn flush_de_un_caracter_cortado_en_eof_da_un_solo_reemplazo() {
        let e = "😀".as_bytes();
        for n in 1..4 {
            assert_eq!(flush_pending(&e[..n]), "\u{FFFD}", "{n} bytes");
        }
        assert_eq!(flush_pending(&[]), "");
    }

    #[cfg(windows)]
    #[test]
    fn close_all_on_exit_vuelve_con_un_callback_trabado_y_mata_el_arbol() {
        let m = Arc::new(PtyManager::default());
        let (entro_tx, entro_rx) = mpsc::channel::<()>();
        let entro_tx = Mutex::new(entro_tx);
        let (suelta_tx, suelta_rx) = mpsc::channel::<()>();
        let suelta_rx = Mutex::new(suelta_rx);
        let id = m
            .open(24, 80, move |ev| {
                if matches!(ev, PtyEvent::Data { .. }) {
                    let _ = lock(&entro_tx).send(());
                    let _ = lock(&suelta_rx).recv_timeout(Duration::from_secs(10));
                }
                true
            })
            .unwrap();
        let s = m.get(&id).unwrap();
        entro_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("el callback no se ejecutó");
        // Un nieto en el job (se escribe sin pasar por la compuerta).
        m.write(&id, "\x1b[1;1R").unwrap();
        m.write(&id, "start /b ping -n 30 127.0.0.1 >nul\r\n")
            .unwrap();
        let hijo = lock(&s.child).process_id().unwrap();
        let mut nietos = Vec::new();
        assert!(job::wait_until(|| {
            let pids = lock(&s.job).as_ref().unwrap().process_ids().unwrap();
            nietos = pids.into_iter().filter(|p| *p != hijo).collect();
            !nietos.is_empty()
        }));
        let (fin_tx, fin_rx) = mpsc::channel();
        let m2 = m.clone();
        std::thread::spawn(move || {
            m2.close_all_on_exit();
            let _ = fin_tx.send(());
        });
        let volvio = fin_rx.recv_timeout(Duration::from_secs(3)).is_ok();
        let _ = suelta_tx.send(());
        assert!(volvio, "close_all_on_exit quedó esperando al callback");
        assert!(m.lock().is_empty());
        for p in nietos.iter().chain([&hijo]) {
            assert!(job::wait_until(|| !job::process_alive(*p)), "{p} vivo");
        }
    }

    #[cfg(windows)]
    #[test]
    fn close_all_detached_vuelve_aunque_un_callback_este_trabado() {
        let m = Arc::new(PtyManager::default());
        let (entro_tx, entro_rx) = mpsc::channel::<()>();
        let entro_tx = Mutex::new(entro_tx);
        let (suelta_tx, suelta_rx) = mpsc::channel::<()>();
        let suelta_rx = Mutex::new(suelta_rx);
        let id = m
            .open(24, 80, move |ev| {
                if matches!(ev, PtyEvent::Data { .. }) {
                    // Avisa que entró (con la compuerta tomada) y se traba.
                    let _ = lock(&entro_tx).send(());
                    let _ = lock(&suelta_rx).recv_timeout(Duration::from_secs(10));
                }
                true
            })
            .unwrap();
        let s = m.get(&id).unwrap();
        entro_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("el callback no se ejecutó");
        // Desde otro hilo, con tope: si `close_all_detached` esperara a la
        // compuerta, nunca vuelve.
        let (fin_tx, fin_rx) = mpsc::channel();
        let m2 = m.clone();
        std::thread::spawn(move || {
            m2.close_all_detached();
            let _ = fin_tx.send(());
        });
        let volvio = fin_rx.recv_timeout(Duration::from_secs(3)).is_ok();
        let _ = suelta_tx.send(()); // libera el callback pase lo que pase
        assert!(volvio, "close_all_detached quedó esperando al callback");
        assert!(m.lock().is_empty());
        assert!(job::wait_until(|| lock(&s.child)
            .try_wait()
            .unwrap()
            .is_some()));
    }

    /// Sesión con un proceso largo y un `on_end` que cuenta.
    fn open_contando(m: &PtyManager, cmd: &str) -> (String, Arc<AtomicUsize>) {
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        let launch = Launch {
            program: "cmd.exe".into(),
            args: vec!["/c".into(), cmd.into()],
            cwd: None,
            env: std::env::vars_os().collect(),
            on_end: Some(Box::new(move || {
                n2.fetch_add(1, Ordering::SeqCst);
            })),
        };
        let id = m
            .open_with(24, 80, launch, |_| true, attach_job)
            .expect("abrir");
        (id, n)
    }

    const LARGO: &str = "ping -n 8 127.0.0.1 >nul";

    #[test]
    fn on_end_corre_exactamente_una_vez_en_cada_cierre() {
        let m = PtyManager::default();
        let (id, n) = open_contando(&m, LARGO);
        m.close(&id).unwrap();
        m.close(&id).unwrap(); // idempotente
        assert_eq!(n.load(Ordering::SeqCst), 1, "close");

        let (_, n) = open_contando(&m, LARGO);
        m.close_all_detached();
        assert!(job::wait_until(|| n.load(Ordering::SeqCst) == 1));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(n.load(Ordering::SeqCst), 1, "close_all_detached");

        let (_, n) = open_contando(&m, LARGO);
        m.close_all_on_exit();
        assert_eq!(n.load(Ordering::SeqCst), 1, "close_all_on_exit");
    }

    #[test]
    fn on_end_una_vez_si_la_salida_natural_compite_con_close() {
        let m = PtyManager::default();
        for ms in [0u64, 20, 60, 150, 400] {
            let (id, n) = open_contando(&m, "exit 0");
            std::thread::sleep(Duration::from_millis(ms));
            m.close(&id).unwrap();
            assert!(job::wait_until(|| n.load(Ordering::SeqCst) >= 1));
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(n.load(Ordering::SeqCst), 1, "espera {ms} ms");
        }
    }

    #[test]
    fn exit_llega_despues_de_toda_la_data_y_sin_esperas() {
        let m = PtyManager::default();
        let (id, rx) = open_lento(&m);
        // 62674 solo aparece si el shell evaluó la cuenta (el eco dice 31337*2).
        m.write(
            &id,
            "for /l %i in (1,1,1500) do @echo relleno_%i\r\nset /a 31337*2\r\nexit\r\n",
        )
        .unwrap();
        let inicio = Instant::now();
        let (out, code) = pump(&m, &id, &rx, |_| false);
        assert_eq!(code, Some(0), "salida: {out:?}");
        assert!(out.contains("relleno_1500"), "falta el relleno");
        assert!(out.contains("62674"), "la data quedó después del exit");
        // El EOF llegó de verdad: no se agotó la espera de seguridad.
        assert!(inicio.elapsed() < EOF_TIMEOUT, "esperó al timeout");
        // Y no llega nada después del Exit.
        assert_sin_mas_eventos(&rx);
        assert!(job::wait_until(|| m.lock().is_empty()));
    }

    #[test]
    fn el_comando_se_ejecuta_y_su_resultado_llega() {
        // "62674" solo aparece si el shell evaluó la cuenta: el eco dice "31337*2".
        #[cfg(windows)]
        let cmd = "set /a 31337*2\r\n";
        #[cfg(not(windows))]
        let cmd = "echo $((31337*2))\n";
        let m = PtyManager::default();
        let (id, rx) = open_with_channel(&m);
        m.write(&id, cmd).unwrap();
        m.resize(&id, 30, 100).unwrap();
        let (out, _) = pump(&m, &id, &rx, |o| o.contains("62674"));
        m.close(&id).unwrap();
        assert!(out.contains("62674"), "salida: {out:?}");
    }

    #[test]
    fn el_mensaje_del_channel_tiene_exactamente_estos_campos() {
        fn keys(ev: PtyEvent) -> Vec<String> {
            let v = serde_json::to_value(ev).unwrap();
            let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
            k.sort();
            k
        }
        let data = PtyEvent::Data {
            data: "hola".into(),
        };
        assert_eq!(keys(data.clone()), ["data", "kind"]);
        assert_eq!(serde_json::to_value(data).unwrap()["kind"], "data");
        let exit = PtyEvent::Exit { code: 3 };
        assert_eq!(keys(exit.clone()), ["code", "kind"]);
        assert_eq!(serde_json::to_value(exit).unwrap()["kind"], "exit");
    }

    #[test]
    fn el_tope_es_un_error_tipado() {
        let m = PtyManager::with_max(0);
        let launch = Launch {
            program: "cmd.exe".into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            on_end: None,
        };
        let e = m
            .open_inner(24, 80, launch, |_| true, attach_job)
            .unwrap_err();
        assert!(matches!(e, OpenError::TooMany(_)), "{e:?}");
        // Otro fallo (tamano invalido) NO es el tope.
        let m = PtyManager::default();
        let e = m.open(0, 80, |_| true);
        assert!(e.is_err());
    }

    #[test]
    fn pin_exe_impide_borrar_y_renombrar_pero_no_leer() {
        let dir = std::env::temp_dir().join(format!("orquesta-pin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.exe");
        std::fs::write(&f, "x").unwrap();
        let pin = pin_exe(&f).expect("abrir");
        assert!(std::fs::remove_file(&f).is_err());
        assert!(std::fs::rename(&f, dir.join("b.exe")).is_err());
        assert!(std::fs::write(&f, "y").is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "x");
        drop(pin);
        assert!(std::fs::remove_file(&f).is_ok());
        // Una carpeta o un archivo que no existe no se abren como archivo.
        assert!(pin_exe(&dir).is_none());
        assert!(pin_exe(&dir.join("nada.exe")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
