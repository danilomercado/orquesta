//! Gestor de terminales (PTY). La lógica no depende de Tauri: la salida
//! llega por un callback. Los comandos Tauri son una capa fina encima.
//! Nunca se loguea ni la salida ni lo escrito.

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::{AppHandle, Emitter, State};

/// Cada parte tiene su propio lock: el lock global solo protege el mapa.
struct Session {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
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
    if rows == 0 || cols == 0 {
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
    /// Abre una terminal con el programa fijo. `on_output(id, texto)` se
    /// llama desde un hilo propio con UTF-8 sin caracteres cortados.
    pub fn open<F>(&self, rows: u16, cols: u16, on_output: F) -> Result<String, String>
    where
        F: Fn(&str, &str) + Send + 'static,
    {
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
        let child = pair
            .slave
            .spawn_command(test_program())
            .map_err(|e| format!("no se pudo lanzar el programa: {e}"))?;
        drop(pair.slave);

        let id = format!("pty-{}", self.next_id.fetch_add(1, Ordering::Relaxed) + 1);
        let thread_id = id.clone();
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
                    on_output(&thread_id, &String::from_utf8_lossy(&pending[..valid]));
                    pending.drain(..valid);
                }
            }
        });

        let session = Session {
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            child: Mutex::new(child),
        };
        self.lock().insert(id.clone(), Arc::new(session));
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
            let mut child = lock(&s.child);
            let _ = child.kill();
            let _ = child.wait();
        } // al soltar la sesión se cierra el master y el hilo lector termina
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Arc<Session>>> {
        lock(&self.sessions)
    }
}

fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Drop for PtyManager {
    fn drop(&mut self) {
        let ids: Vec<String> = self.lock().keys().cloned().collect();
        for id in ids {
            let _ = self.close(&id);
        }
    }
}

#[derive(Clone, serde::Serialize)]
struct OutputEvent {
    id: String,
    data: String,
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
pub async fn pty_open(
    app: AppHandle,
    state: State<'_, Arc<PtyManager>>,
    rows: u16,
    cols: u16,
) -> Result<String, String> {
    let m = state.inner().clone();
    blocking(move || {
        m.open(rows, cols, move |id, text| {
            let _ = app.emit(
                "pty-output",
                OutputEvent {
                    id: id.to_string(),
                    data: text.to_string(),
                },
            );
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
    use std::time::{Duration, Instant};

    fn open_with_channel(m: &PtyManager) -> (String, mpsc::Receiver<String>) {
        let (tx, rx) = mpsc::channel();
        let id = m
            .open(24, 80, move |_, t| {
                let _ = tx.send(t.to_string());
            })
            .expect("abrir");
        (id, rx)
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
        assert!(m.open(0, 80, |_, _| {}).is_err());
        let (id, _rx) = open_with_channel(&m);
        assert!(m.resize(&id, 0, 0).is_err());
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
    fn el_comando_se_ejecuta_y_su_resultado_llega() {
        // "42" solo aparece si el shell evaluó la cuenta: el eco de lo tipeado dice "40+2".
        #[cfg(windows)]
        let cmd = "set /a 40+2\r\n";
        #[cfg(not(windows))]
        let cmd = "echo $((40+2))\n";
        let m = PtyManager::default();
        let (id, rx) = open_with_channel(&m);
        m.write(&id, cmd).unwrap();
        m.resize(&id, 30, 100).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut out = String::new();
        let mut replied = false;
        while Instant::now() < deadline && !out.contains("42") {
            if let Ok(t) = rx.recv_timeout(Duration::from_millis(200)) {
                out.push_str(&t);
                // ConPTY pide la posición del cursor y espera respuesta (xterm.js la da).
                if !replied && out.contains("\x1b[6n") {
                    replied = true;
                    m.write(&id, "\x1b[1;1R").unwrap();
                }
            }
        }
        m.close(&id).unwrap();
        assert!(out.contains("42"), "salida: {out:?}");
    }
}
