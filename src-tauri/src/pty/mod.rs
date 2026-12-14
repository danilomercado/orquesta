//! Gestor de terminales (PTY). La lógica no depende de Tauri: los eventos
//! llegan por un callback. Los comandos Tauri son una capa fina que lo
//! conecta a un `Channel` por terminal.
//! Nunca se loguea ni la salida ni lo escrito.

#[cfg(not(windows))]
compile_error!("Orquesta solo compila en Windows");

#[cfg(windows)]
mod job;

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tauri::State;
use tauri::ipc::Channel;

const MAX_ROWS: u16 = 500;
const MAX_COLS: u16 = 1000;
const MAX_WRITE_BYTES: usize = 64 * 1024;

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

type Callback = Arc<dyn Fn(PtyEvent) + Send + Sync>;

/// Cada parte tiene su propio lock: el lock global solo protege el mapa.
struct Session {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    /// Job Object del árbol de procesos. Soltarlo (`take`) mata a todos.
    #[cfg(windows)]
    job: Mutex<Option<job::Job>>,
    /// La app la cerró: el vigilante no avisa de salida.
    closed: AtomicBool,
}

#[derive(Default)]
pub struct PtyManager {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    next_id: AtomicU32,
}

/// Programa fijo de prueba (T1.3). No viene del front.
fn test_program() -> CommandBuilder {
    #[cfg(windows)]
    let prog = "cmd.exe";
    #[cfg(not(windows))]
    let prog = "sh";
    CommandBuilder::new(prog)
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
    /// Abre una terminal con el programa fijo. `on_event` se llama desde
    /// hilos propios con la salida y, si el programa termina solo, el aviso.
    pub fn open<F>(&self, rows: u16, cols: u16, on_event: F) -> Result<String, String>
    where
        F: Fn(PtyEvent) + Send + Sync + 'static,
    {
        self.open_with(rows, cols, on_event, attach_job)
    }

    /// `open` con la asignación al job inyectable (para probar el error).
    fn open_with<F, A>(
        &self,
        rows: u16,
        cols: u16,
        on_event: F,
        attach: A,
    ) -> Result<String, String>
    where
        F: Fn(PtyEvent) + Send + Sync + 'static,
        A: FnOnce(&job::Job, &(dyn Child + Send + Sync)) -> Result<(), String>,
    {
        let on_event: Callback = Arc::new(on_event);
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
            .spawn_command(test_program())
            .map_err(|e| format!("no se pudo lanzar el programa: {e}"))?;
        drop(pair.slave);
        // Hay una ventana mínima entre el spawn y la asignación: portable-pty
        // llama a CreateProcessW sin CREATE_SUSPENDED, así que el hijo corre
        // un instante fuera del job. Con cmd.exe es inocuo (no lanza nada
        // hasta recibir input y el front aún no tiene el id). Con `claude`
        // (T2.4) hay que verificar con un test que los procesos de arranque
        // quedan dentro del job.
        #[cfg(windows)]
        let attached = attach(&job, &*child);
        #[cfg(windows)]
        abort_on_err(&mut child, attached)?;

        let id = format!("pty-{}", self.next_id.fetch_add(1, Ordering::Relaxed) + 1);
        let session = Arc::new(Session {
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            child: Mutex::new(child),
            #[cfg(windows)]
            job: Mutex::new(Some(job)),
            closed: AtomicBool::new(false),
        });
        self.lock().insert(id.clone(), session.clone());

        let out = on_event.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut pending: Vec<u8> = Vec::new();
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                pending.extend_from_slice(&buf[..n]);
                // Si el final es un carácter incompleto, se espera al próximo bloque.
                let valid = match std::str::from_utf8(&pending) {
                    Err(e) if e.error_len().is_none() => e.valid_up_to(),
                    _ => pending.len(),
                };
                if valid > 0 {
                    out(PtyEvent::Data {
                        data: String::from_utf8_lossy(&pending[..valid]).into_owned(),
                    });
                    pending.drain(..valid);
                }
            }
        });
        // Vigilante: en Windows el lector puede no ver EOF al salir el hijo,
        // así que se consulta el estado del proceso.
        std::thread::spawn(move || {
            while !session.closed.load(Ordering::SeqCst) {
                let status = lock(&session.child).try_wait();
                match status {
                    Ok(Some(st)) => {
                        // Deja que el lector entregue lo último que escribió el programa.
                        std::thread::sleep(Duration::from_millis(150));
                        if !session.closed.load(Ordering::SeqCst) {
                            on_event(PtyEvent::Exit {
                                code: st.exit_code(),
                            });
                        }
                        return;
                    }
                    Ok(None) => {}
                    Err(_) => return,
                }
                std::thread::sleep(Duration::from_millis(100));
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
            .resize(new_size)
            .map_err(|e| format!("no se pudo redimensionar: {e}"))
    }

    /// Cierra la terminal. Idempotente: un id ya cerrado o desconocido
    /// devuelve `Ok(())`.
    pub fn close(&self, id: &str) -> Result<(), String> {
        let removed = self.lock().remove(id);
        if let Some(s) = removed {
            kill(&s);
        } // al soltar la sesión se cierra el master y el hilo lector termina
        Ok(())
    }

    /// Cierra todas las terminales (al salir de la app).
    pub fn close_all(&self) {
        let all: Vec<Arc<Session>> = self.lock().drain().map(|(_, s)| s).collect();
        for s in all {
            kill(&s);
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Arc<Session>>> {
        lock(&self.sessions)
    }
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
    s.closed.store(true, Ordering::SeqCst);
    // Cierra el job: Windows mata el árbol entero (hijo y nietos).
    #[cfg(windows)]
    drop(lock(&s.job).take());
    let mut child = lock(&s.child);
    let _ = child.kill();
    let _ = child.wait();
}

fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Drop for PtyManager {
    fn drop(&mut self) {
        self.close_all();
    }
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

/// El front pasa el `Channel` (ya suscrito) y recibe el id como respuesta.
#[tauri::command]
pub async fn pty_open(
    state: State<'_, Arc<PtyManager>>,
    rows: u16,
    cols: u16,
    on_event: Channel<PtyEvent>,
) -> Result<String, String> {
    let m = state.inner().clone();
    blocking(move || {
        m.open(rows, cols, move |ev| {
            let _ = on_event.send(ev);
        })
    })
    .await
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
            .open(24, 80, move |ev| {
                let _ = lock(&tx).send(ev);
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
    fn id_inexistente_devuelve_error() {
        let m = PtyManager::default();
        assert!(m.write("nope", "x").is_err());
        assert!(m.resize("nope", 10, 10).is_err());
    }

    #[test]
    fn tamano_cero_es_error() {
        let m = PtyManager::default();
        assert!(m.open(0, 80, |_| {}).is_err());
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
        assert!(m.open(MAX_ROWS + 1, 80, |_| {}).is_err());
        assert!(m.open(24, MAX_COLS + 1, |_| {}).is_err());
        m.close(&id).unwrap();
    }

    #[test]
    fn tope_de_escritura_en_el_limite() {
        let m = PtyManager::default();
        let (id, _rx) = open_with_channel(&m);
        assert!(m.write(&id, &"a".repeat(MAX_WRITE_BYTES)).is_ok());
        assert!(m.write(&id, &"a".repeat(MAX_WRITE_BYTES + 1)).is_err());
        // Fuera de tope falla aunque el id no exista, sin tocar nada.
        assert!(m.write("nope", &"a".repeat(MAX_WRITE_BYTES + 1)).is_err());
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
        let writers: Vec<_> = (0..4)
            .map(|_| {
                let (m, id) = (m.clone(), id.clone());
                std::thread::spawn(move || {
                    for _ in 0..50 {
                        let _ = m.write(&id, "x");
                    }
                })
            })
            .collect();
        let closer = {
            let (m, id) = (m.clone(), id.clone());
            std::thread::spawn(move || m.close(&id))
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
            |_| {},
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

    #[test]
    fn cerrar_no_avisa_salida() {
        let m = PtyManager::default();
        let (id, rx) = open_with_channel(&m);
        m.close(&id).unwrap();
        let until = Instant::now() + Duration::from_millis(600);
        while Instant::now() < until {
            if let Ok(PtyEvent::Exit { .. }) = rx.recv_timeout(Duration::from_millis(100)) {
                panic!("Exit tras close");
            }
        }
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
}
