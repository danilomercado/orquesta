//! Proyectos recientes, guardados en `recent.json` dentro de la carpeta de datos
//! de la app.
//!
//! Formato persistido, versión 1 (primer formato de la app; si cambia, se sube
//! `version` y se migra o se descarta):
//!
//! ```json
//! { "version": 1, "projects": [ { "path": "C:\\ruta\\proyecto", "opened_at": 1765700000 } ] }
//! ```
//!
//! `opened_at` son segundos Unix. Más reciente primero, máximo 10, sin duplicados
//! (sin distinguir mayúsculas, como Windows). Solo rutas: nunca contenido.
//! Todo recibe la carpeta de datos como `&Path` para poder probarlo sin Tauri.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;

const FILE: &str = "recent.json";
const VERSION: u32 = 1;
pub const MAX_RECENT: usize = 10;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub opened_at: u64,
}

#[derive(Serialize, Deserialize)]
struct RecentFile {
    version: u32,
    projects: Vec<Entry>,
}

/// Lee la lista de disco, sin duplicados (sin distinguir mayúsculas; queda la
/// primera, la más reciente) y con tope. Archivo ausente, JSON corrupto o versión
/// desconocida dan lista vacía: el próximo guardado lo reemplaza.
fn read_raw(dir: &Path) -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(dir.join(FILE)) else {
        return Vec::new();
    };
    let Ok(f) = serde_json::from_str::<RecentFile>(&text) else {
        return Vec::new();
    };
    if f.version != VERSION {
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::new();
    let mut list: Vec<Entry> = f
        .projects
        .into_iter()
        .filter(|e| seen.insert(e.path.to_lowercase()))
        .collect();
    list.truncate(MAX_RECENT);
    list
}

/// Lista para mostrar: descarta las rutas de forma no permitida (un archivo
/// editado a mano con una ruta UNC dispararía una conexión SMB en cada arranque;
/// por eso se filtra ANTES de tocar el disco) y las carpetas que ya no existen.
pub fn load(dir: &Path) -> Vec<Entry> {
    read_raw(dir)
        .into_iter()
        .filter(|e| {
            let p = Path::new(&e.path);
            super::check_shape(p).is_ok() && p.is_dir()
        })
        .collect()
}

/// Agrega `path` al principio (quitando un duplicado previo) y guarda.
/// El que llama debe serializar las llamadas (ver `RecentLock`).
pub fn add(dir: &Path, path: &str, now: u64) -> Result<(), String> {
    let key = path.to_lowercase();
    let mut list: Vec<Entry> = read_raw(dir)
        .into_iter()
        .filter(|e| e.path.to_lowercase() != key)
        .collect();
    list.insert(
        0,
        Entry {
            path: path.to_string(),
            opened_at: now,
        },
    );
    list.truncate(MAX_RECENT);
    write(dir, &list)
}

/// Escritura atómica: se escribe un `.tmp` completo, se fuerza a disco
/// (`sync_all`, para que un corte de luz no deje el rename apuntando a un archivo
/// vacío) y se renombra encima. Si la app se corta a mitad, queda el archivo
/// viejo intacto, nunca uno a medias.
fn write(dir: &Path, list: &[Entry]) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("no se pudo crear la carpeta de datos: {e}"))?;
    let file = RecentFile {
        version: VERSION,
        projects: list.to_vec(),
    };
    let json = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    atomic_write(dir, FILE, &json).map_err(|e| format!("no se pudo guardar recientes: {e}"))
}

/// Escribe `dir/file` de forma atómica (tmp + `sync_all` + rename). Compartido
/// con `team.rs`. La carpeta debe existir.
pub(crate) fn atomic_write(dir: &Path, file: &str, json: &str) -> std::io::Result<()> {
    let tmp = dir.join(format!("{file}.tmp"));
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(json.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, dir.join(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::testutil::TempDir;

    /// Crea carpetas reales (load descarta las que no existen).
    fn mkdirs(t: &TempDir, names: &[&str]) -> Vec<String> {
        names
            .iter()
            .map(|n| {
                let p = t.path().join(n);
                std::fs::create_dir_all(&p).unwrap();
                p.to_string_lossy().into_owned()
            })
            .collect()
    }

    #[test]
    fn sin_archivo_da_lista_vacia() {
        let t = TempDir::new();
        assert!(load(&t.path().join("datos")).is_empty());
    }

    #[test]
    fn agregar_y_orden_mas_reciente_primero() {
        let t = TempDir::new();
        let d = t.path().join("datos");
        let p = mkdirs(&t, &["a", "b", "c"]);
        for (i, x) in p.iter().enumerate() {
            add(&d, x, i as u64).unwrap();
        }
        let paths: Vec<_> = load(&d).into_iter().map(|e| e.path).collect();
        assert_eq!(paths, vec![p[2].clone(), p[1].clone(), p[0].clone()]);
    }

    #[test]
    fn duplicado_con_otra_capitalizacion_se_reemplaza() {
        let t = TempDir::new();
        let d = t.path().join("datos");
        let p = mkdirs(&t, &["a", "b"]);
        add(&d, &p[0], 1).unwrap();
        add(&d, &p[1], 2).unwrap();
        add(&d, &p[0].to_uppercase(), 3).unwrap();
        let raw = read_raw(&d);
        assert_eq!(raw.len(), 2);
        assert_eq!(raw[0].path, p[0].to_uppercase());
        assert_eq!(raw[0].opened_at, 3);
    }

    #[test]
    fn tope_de_diez() {
        let t = TempDir::new();
        let d = t.path().join("datos");
        let names: Vec<String> = (0..12).map(|i| format!("p{i}")).collect();
        let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let p = mkdirs(&t, &refs);
        for (i, x) in p.iter().enumerate() {
            add(&d, x, i as u64).unwrap();
        }
        let list = load(&d);
        assert_eq!(list.len(), MAX_RECENT);
        assert_eq!(list[0].path, p[11]);
        assert_eq!(list[9].path, p[2]);
    }

    #[test]
    fn json_corrupto_da_lista_vacia_y_el_guardado_lo_reemplaza() {
        let t = TempDir::new();
        let d = t.path().join("datos");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(FILE), "{ esto no es json").unwrap();
        assert!(load(&d).is_empty());
        let p = mkdirs(&t, &["a"]);
        add(&d, &p[0], 1).unwrap();
        assert_eq!(load(&d).len(), 1);
    }

    #[test]
    fn version_desconocida_da_lista_vacia() {
        let t = TempDir::new();
        let d = t.path().join("datos");
        std::fs::create_dir_all(&d).unwrap();
        let p = mkdirs(&t, &["a"]);
        let json = serde_json::json!({
            "version": 99,
            "projects": [{ "path": p[0], "opened_at": 1 }]
        });
        std::fs::write(d.join(FILE), json.to_string()).unwrap();
        assert!(load(&d).is_empty());
    }

    #[test]
    fn load_aplica_dedup_y_tope_a_un_archivo_con_50_entradas() {
        let t = TempDir::new();
        let d = t.path().join("datos");
        std::fs::create_dir_all(&d).unwrap();
        let names: Vec<String> = (0..12).map(|i| format!("p{i}")).collect();
        let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let p = mkdirs(&t, &refs);
        let mut projects = Vec::new();
        for i in 0..50usize {
            // Repeticiones, alternando capitalización.
            let ruta = if i % 2 == 0 {
                p[i % 12].clone()
            } else {
                p[i % 12].to_uppercase()
            };
            projects.push(serde_json::json!({ "path": ruta, "opened_at": 100 - i }));
        }
        let json = serde_json::json!({ "version": 1, "projects": projects });
        std::fs::write(d.join(FILE), json.to_string()).unwrap();
        let list = load(&d);
        assert_eq!(list.len(), MAX_RECENT);
        let mut claves: Vec<_> = list.iter().map(|e| e.path.to_lowercase()).collect();
        claves.sort();
        claves.dedup();
        assert_eq!(claves.len(), MAX_RECENT);
    }

    #[test]
    fn load_descarta_rutas_de_forma_no_permitida() {
        let t = TempDir::new();
        let d = t.path().join("datos");
        std::fs::create_dir_all(&d).unwrap();
        let p = mkdirs(&t, &["ok"]);
        let json = serde_json::json!({ "version": 1, "projects": [
            { "path": r"\\host\x", "opened_at": 3 },
            { "path": "relativa", "opened_at": 2 },
            { "path": p[0], "opened_at": 1 },
        ]});
        std::fs::write(d.join(FILE), json.to_string()).unwrap();
        let paths: Vec<_> = load(&d).into_iter().map(|e| e.path).collect();
        assert_eq!(paths, vec![p[0].clone()]);
    }

    #[test]
    fn entrada_que_ya_no_existe_se_descarta() {
        let t = TempDir::new();
        let d = t.path().join("datos");
        let p = mkdirs(&t, &["a", "b"]);
        add(&d, &p[0], 1).unwrap();
        add(&d, &p[1], 2).unwrap();
        std::fs::remove_dir(&p[1]).unwrap();
        let paths: Vec<_> = load(&d).into_iter().map(|e| e.path).collect();
        assert_eq!(paths, vec![p[0].clone()]);
    }

    #[test]
    fn escritura_deja_archivo_valido_sin_tmp() {
        let t = TempDir::new();
        let d = t.path().join("datos");
        let p = mkdirs(&t, &["a"]);
        add(&d, &p[0], 7).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(d.join(FILE)).unwrap()).unwrap();
        assert_eq!(v["version"], 1);
        assert_eq!(v["projects"][0]["opened_at"], 7);
        assert!(!d.join("recent.json.tmp").exists());
    }

    #[test]
    fn carpeta_de_datos_imposible_da_error() {
        let t = TempDir::new();
        // `datos` es un archivo: create_dir_all falla.
        let d = t.path().join("datos");
        std::fs::write(&d, "x").unwrap();
        assert!(add(&d, "C:\\x", 1).is_err());
    }
}
