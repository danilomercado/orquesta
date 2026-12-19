use tauri::{Emitter, Manager};

mod agents;
mod git;
mod hooks;
mod projects;
mod pty;

/// Nombre de la app, expuesto al front.
#[tauri::command]
fn app_name() -> &'static str {
    "Orquesta"
}

/// Limpia los settings que dejó una ejecución cortada y arranca el servidor de
/// hooks. Cada evento saneado sale al front como `hook-event`; si `emit` falla
/// (la app se está cerrando) se ignora.
fn start_hooks(app: &tauri::AppHandle) -> hooks::HooksState {
    if let Ok(dir) = projects::data_dir(app) {
        hooks::settings::clean_stale(&dir);
    }
    let handle = app.clone();
    let findings = app.clone();
    let server = hooks::Hooks::start_with_findings(
        move |payload| {
            let _ = handle.emit("hook-event", payload);
        },
        move |f| {
            let _ = findings.emit("audit-findings", f);
        },
    );
    hooks::HooksState(server.ok().map(std::sync::Arc::new))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(std::sync::Arc::new(pty::PtyManager::default()))
        .manage(std::sync::Arc::new(agents::SlugRegistry::default()))
        .manage(std::sync::Arc::new(git::actions::ProjectLocks::default()))
        .manage(projects::RecentLock::default())
        .manage(projects::TeamLock::default())
        .manage(projects::pick::PickBusy::default())
        .setup(|app| {
            // Si falla algo, la app abre igual y `task_start` responde `hooks`.
            app.manage(start_hooks(app.handle()));
            Ok(())
        })
        // Hoy hay una sola ventana: se cierran todas las terminales. Con más
        // webviews habría que cerrar solo las de `webview.label()`. Esto corre en el
        // hilo de UI: no puede esperar a la compuerta de eventos (ver `emit`).
        .on_page_load(|webview, payload| {
            if pty::should_close_on_page_load(payload.event()) {
                webview
                    .state::<std::sync::Arc<pty::PtyManager>>()
                    .close_all_detached();
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_name,
            agents::task_start,
            agents::task_preview,
            agents::audit_run::audit_start,
            pty::pty_write,
            pty::pty_resize,
            pty::pty_close,
            projects::project_open,
            projects::project_recent,
            projects::team::team_get,
            projects::team::team_save,
            projects::init::project_init,
            projects::pick::project_pick,
            git::changes::changes_list,
            git::versions::changes_file,
            git::hunks::changes_hunks,
            git::hunks::changes_reject_hunk,
            git::actions::changes_reject,
            git::actions::changes_discard,
            git::actions::changes_apply
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");
    // El Drop no corre al salir (los hilos lectores mantienen vivo el Arc):
    // se cierran las terminales explícitamente.
    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event {
            handle
                .state::<std::sync::Arc<pty::PtyManager>>()
                .close_all_on_exit();
            if let Some(h) = &handle.state::<hooks::HooksState>().0 {
                h.shutdown();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::app_name;

    #[test]
    fn app_name_es_orquesta() {
        assert_eq!(app_name(), "Orquesta");
    }

    #[test]
    fn app_name_no_esta_vacio() {
        assert!(!app_name().is_empty());
    }
}
