//! Selector nativo de carpeta, abierto DESDE Rust con opciones fijas. El front no
//! tiene permisos de `dialog`: así no puede pasar un `defaultPath` UNC (Windows
//! mandaría el hash NTLM al abrir el selector) ni agregar scopes de fs/asset.

use super::ProjectError;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::{DialogExt, FilePath};

/// Evita dos selectores a la vez (estado de Tauri).
#[derive(Default)]
pub struct PickBusy(AtomicBool);

/// Guard RAII: mientras vive, `PickBusy` está tomado; al soltarlo (también si hay
/// error o panic) se libera.
struct PickGuard<'a>(&'a AtomicBool);

impl PickBusy {
    fn try_begin(&self) -> Option<PickGuard<'_>> {
        self.0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| PickGuard(&self.0))
    }
}

impl Drop for PickGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Convierte lo que devuelve el selector. Cancelar = `None`. Una ruta no UTF-8 o
/// que no es de disco (URL) es `unsupported`. NO valida la carpeta: de eso se
/// ocupa `project_open` (así `no_repo` conserva la ruta para `project_init`).
fn to_result(picked: Option<FilePath>) -> Result<Option<String>, ProjectError> {
    let Some(fp) = picked else {
        return Ok(None);
    };
    let path = fp.into_path().map_err(|_| ProjectError::Unsupported)?;
    path.to_str()
        .map(|s| Some(s.to_string()))
        .ok_or(ProjectError::Unsupported)
}

/// Abre el selector (solo carpetas, una sola, título fijo, sin carpeta inicial),
/// modal sobre la ventana `main`. Si esa ventana no existe se abre sin padre: el
/// selector sigue siendo seguro y no vale la pena fallar por eso.
/// `blocking_pick_folder` bloquea hasta que el usuario elige: por eso corre en
/// `spawn_blocking` (hilo aparte) y no en el hilo de UI ni en el de async. Una
/// segunda llamada mientras hay un selector abierto devuelve `Ok(None)`.
#[tauri::command]
pub async fn project_pick(
    app: AppHandle,
    busy: State<'_, PickBusy>,
) -> Result<Option<String>, ProjectError> {
    let Some(_guard) = busy.try_begin() else {
        return Ok(None);
    };
    let picked = tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app.dialog().file().set_title("Elegir carpeta del proyecto");
        if let Some(win) = app.get_webview_window("main") {
            dialog = dialog.set_parent(&win);
        }
        dialog.blocking_pick_folder()
    })
    .await
    .map_err(|_| ProjectError::Io {
        message: "No se pudo abrir el selector de carpetas".to_string(),
    })?;
    to_result(picked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn segundo_intento_falla_hasta_soltar_el_guard() {
        let busy = PickBusy::default();
        let g = busy.try_begin();
        assert!(g.is_some());
        assert!(busy.try_begin().is_none());
        drop(g);
        assert!(busy.try_begin().is_some());
    }

    #[test]
    fn el_guard_se_libera_aunque_haya_panic() {
        let busy = PickBusy::default();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _g = busy.try_begin().unwrap();
            panic!("falla");
        }));
        assert!(r.is_err());
        assert!(busy.try_begin().is_some());
    }

    #[test]
    fn cancelar_es_none() {
        assert_eq!(to_result(None), Ok(None));
    }

    #[test]
    fn ruta_valida_pasa_tal_cual() {
        let r = to_result(Some(FilePath::Path(PathBuf::from(r"C:\proyectos\app"))));
        assert_eq!(r, Ok(Some(r"C:\proyectos\app".to_string())));
    }

    #[test]
    fn url_es_unsupported() {
        let url = "file:///tmp/x".parse().unwrap();
        assert_eq!(
            to_result(Some(FilePath::Url(url))),
            Err(ProjectError::Unsupported)
        );
    }

    #[cfg(windows)]
    #[test]
    fn no_utf8_es_unsupported() {
        use std::os::windows::ffi::OsStringExt;
        let os = std::ffi::OsString::from_wide(&[0x43, 0x3a, 0x5c, 0xd800]);
        assert_eq!(
            to_result(Some(FilePath::Path(PathBuf::from(os)))),
            Err(ProjectError::Unsupported)
        );
    }
}
