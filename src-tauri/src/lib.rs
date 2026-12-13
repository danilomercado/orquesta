mod pty;

/// Nombre de la app, expuesto al front.
#[tauri::command]
fn app_name() -> &'static str {
    "Orquesta"
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(std::sync::Arc::new(pty::PtyManager::default()))
        .invoke_handler(tauri::generate_handler![
            app_name,
            pty::pty_open,
            pty::pty_write,
            pty::pty_resize,
            pty::pty_close
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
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
