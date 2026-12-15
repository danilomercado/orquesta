//! Archivo temporal de `--settings` por tarea: lleva el token, así que vive en la
//! carpeta de datos de la app (nunca en `.claude/` del proyecto) y se borra al
//! terminar la tarea. Nunca se loguea su contenido ni su ruta.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const DIR: &str = "hooks";

/// Los hooks http son sincrónicos: sin tope, si el servidor no contesta `claude`
/// esperaría el valor por defecto (decenas de segundos) en cada herramienta.
const HOOK_TIMEOUT_SECS: u32 = 5;

/// Los archivos más viejos que esto se consideran restos de una ejecución cortada.
const STALE_AFTER: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// `<data_dir>/hooks/<nonce>-<task_id>.json`. El `nonce` es de esta ejecución de
/// la app: dos instancias a la vez no pisan ni borran los archivos del otro.
pub fn settings_path(data_dir: &Path, nonce: &str, task_id: &str) -> PathBuf {
    data_dir.join(DIR).join(format!("{nonce}-{task_id}.json"))
}

/// El JSON se arma con `json!` (nunca concatenando texto): el token y la URL no
/// pueden romper la estructura. `127.0.0.1` y no `localhost`, que podría
/// resolver a otra cosa. `disableBypassPermissionsMode` es una segunda capa
/// contra el modo que se salta los permisos.
pub fn settings_json(port: u16, token: &str) -> Value {
    let hooks = json!([{
        "type": "http",
        "url": format!("http://127.0.0.1:{port}/hook"),
        "headers": { "X-Token": token },
        "timeout": HOOK_TIMEOUT_SECS,
    }]);
    json!({
        "hooks": {
            "PostToolUse": [{ "matcher": "*", "hooks": hooks }],
            "Stop": [{ "hooks": hooks }],
            "Notification": [{ "hooks": hooks }],
            "PermissionRequest": [{ "matcher": "*", "hooks": hooks }],
        },
        "permissions": { "disableBypassPermissionsMode": "disable" },
    })
}

/// Escribe el archivo de la tarea (atómico) y devuelve su ruta.
pub fn write(
    data_dir: &Path,
    nonce: &str,
    task_id: &str,
    port: u16,
    token: &str,
) -> std::io::Result<PathBuf> {
    let dir = data_dir.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let text = serde_json::to_string(&settings_json(port, token))?;
    crate::projects::atomic_write(&dir, &format!("{nonce}-{task_id}.json"), &text)?;
    Ok(settings_path(data_dir, nonce, task_id))
}

/// Borra el archivo; si ya no está, no pasa nada.
pub fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// Al arrancar: borra los `*.json` (y `*.json.tmp`) de más de 24 h que dejó una
/// ejecución cortada; los recientes pueden ser de otra instancia viva. Solo
/// archivos directos de `<data_dir>/hooks/`; `file_type` no sigue enlaces, así
/// que un enlace simbólico no se toca ni se atraviesa.
pub fn clean_stale(data_dir: &Path) {
    clean_older_than(data_dir, STALE_AFTER);
}

fn clean_older_than(data_dir: &Path, age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(data_dir.join(DIR)) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        let ours = name.ends_with(".json") || name.ends_with(".json.tmp");
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|d| d > age);
        if ours && old && e.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::testutil::TempDir;

    #[test]
    fn json_exacto() {
        let h = json!([{
            "type": "http",
            "url": "http://127.0.0.1:4321/hook",
            "headers": { "X-Token": "abc" },
            "timeout": 5
        }]);
        let esperado = json!({
            "hooks": {
                "PostToolUse": [{ "matcher": "*", "hooks": h }],
                "Stop": [{ "hooks": h }],
                "Notification": [{ "hooks": h }],
                "PermissionRequest": [{ "matcher": "*", "hooks": h }]
            },
            "permissions": { "disableBypassPermissionsMode": "disable" }
        });
        assert_eq!(settings_json(4321, "abc"), esperado);
        // Un token raro no rompe la estructura ni se cuela en la URL.
        let raro = settings_json(1, r#"a"b\c"#);
        assert_eq!(
            raro["hooks"]["Stop"][0]["hooks"][0]["headers"]["X-Token"],
            r#"a"b\c"#
        );
        assert!(!raro.to_string().contains("localhost"));
    }

    #[test]
    fn escribe_en_la_carpeta_de_datos_y_se_borra() {
        let t = TempDir::new();
        let p = write(t.path(), "abcd", "t-7", 99, "tok").unwrap();
        assert_eq!(p, t.path().join("hooks").join("abcd-t-7.json"));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v, settings_json(99, "tok"));
        assert!(!t.path().join("hooks").join("abcd-t-7.json.tmp").exists());
        remove(&p);
        assert!(!p.exists());
        remove(&p); // ya no está: sin pánico
    }

    fn viejo(p: &Path, horas: u64) {
        let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
        let t = std::time::SystemTime::now() - std::time::Duration::from_secs(horas * 3600);
        f.set_modified(t).unwrap();
    }

    #[test]
    fn la_limpieza_borra_solo_json_viejos_y_directos_de_esa_carpeta() {
        let t = TempDir::new();
        let hooks = t.path().join("hooks");
        std::fs::create_dir_all(hooks.join("sub")).unwrap();
        for f in ["a.json", "b.json.tmp", "c.txt", "reciente.json"] {
            std::fs::write(hooks.join(f), "x").unwrap();
        }
        std::fs::write(hooks.join("sub").join("d.json"), "x").unwrap();
        std::fs::write(t.path().join("e.json"), "x").unwrap();
        for p in [
            hooks.join("a.json"),
            hooks.join("b.json.tmp"),
            hooks.join("c.txt"),
            hooks.join("sub").join("d.json"),
            t.path().join("e.json"),
        ] {
            viejo(&p, 25);
        }
        clean_stale(t.path());
        assert!(!hooks.join("a.json").exists());
        assert!(!hooks.join("b.json.tmp").exists());
        assert!(hooks.join("c.txt").exists());
        assert!(hooks.join("sub").join("d.json").exists());
        assert!(t.path().join("e.json").exists());
        // Reciente: puede ser de otra instancia viva.
        assert!(hooks.join("reciente.json").exists());
        clean_stale(&t.path().join("no-existe")); // sin carpeta: sin pánico
    }
}
