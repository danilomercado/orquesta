//! Equipo de agentes por proyecto, guardado en `teams.json` dentro de la carpeta
//! de datos de la app (nunca en el proyecto del cliente).
//!
//! Formato persistido, versión 1:
//!
//! ```json
//! { "version": 1, "teams": [ { "path": "C:\\ruta\\proyecto", "members": [
//!   { "id": "a1", "name": "Sonnet", "model": "sonnet", "kind": "desarrolla",
//!     "role": "", "color": "#FF8A3D" } ] } ] }
//! ```
//!
//! La ruta es la canónica del proyecto; se busca sin distinguir mayúsculas.
//! Solo rutas y datos del equipo: nunca contenido de archivos. El `role` es texto
//! libre que NUNCA decide permisos (eso lo define `kind`).

use super::{ProjectError, TeamLock, blocking, data_dir, validate};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tauri::{AppHandle, Manager};

const FILE: &str = "teams.json";
const VERSION: u32 = 1;
pub const MAX_MEMBERS: usize = 6;
const MAX_NAME: usize = 24;
const MAX_ROLE: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    Sonnet,
    Opus,
    Haiku,
}

/// Tipo del agente: define permisos (quien audita corre siempre en modo plan).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Desarrolla,
    Audita,
}

/// Paleta fija de `DESIGN.md`; se serializa como el hex exacto en mayúsculas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Color {
    #[serde(rename = "#FF8A3D")]
    Naranja,
    #[serde(rename = "#5B7CFF")]
    Azul,
    #[serde(rename = "#F5C84B")]
    Amarillo,
    #[serde(rename = "#FF6FB5")]
    Rosa,
    #[serde(rename = "#4CC9F0")]
    Celeste,
    #[serde(rename = "#B7E35A")]
    Lima,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamMember {
    pub id: String,
    pub name: String,
    pub model: Model,
    pub kind: Kind,
    pub role: String,
    pub color: Color,
}

/// Lo que manda el front al guardar: sin `id` el miembro es nuevo.
#[derive(Debug, Clone, Deserialize)]
pub struct MemberInput {
    pub id: Option<String>,
    pub name: String,
    pub model: Model,
    pub kind: Kind,
    pub role: String,
    pub color: Color,
}

/// Motivo de rechazo: código fijo, nunca eco del texto del usuario.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamReason {
    Empty,
    TooMany,
    Name,
    NameDuplicate,
    Role,
    ColorDuplicate,
    UnknownId,
    IdDuplicate,
}

fn invalid(reason: TeamReason) -> ProjectError {
    ProjectError::InvalidTeam { reason }
}

/// Equipo de un proyecto tal como se guarda. `next_id` nunca baja: así un id
/// borrado no se reutiliza.
#[derive(Serialize, Deserialize)]
struct TeamEntry {
    path: String,
    next_id: u32,
    members: Vec<TeamMember>,
}

/// Las entradas se leen como `Value` y se interpretan una por una: una entrada
/// ilegible de otro proyecto no puede tirar abajo (ni borrar) las demás.
#[derive(Serialize, Deserialize)]
struct TeamsFile {
    version: u32,
    teams: Vec<serde_json::Value>,
}

/// Primer id que Rust asigna después del equipo por defecto (a1, a2).
const DEFAULT_NEXT_ID: u32 = 3;
const MAX_ID: u32 = 9999;

fn member(id: &str, name: &str, model: Model, kind: Kind, color: Color) -> TeamMember {
    TeamMember {
        id: id.into(),
        name: name.into(),
        model,
        kind,
        role: String::new(),
        color,
    }
}

/// Equipo por defecto (no se escribe a disco al devolverlo).
pub fn default_team() -> Vec<TeamMember> {
    vec![
        member(
            "a1",
            "Sonnet",
            Model::Sonnet,
            Kind::Desarrolla,
            Color::Naranja,
        ),
        member("a2", "Opus", Model::Opus, Kind::Audita, Color::Azul),
    ]
}

/// Caracteres de formato invisibles y separadores que no son de control pero
/// permiten esconder o reordenar texto (p. ej. U+202E invierte el sentido).
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{200B}'..='\u{200F}'
        | '\u{2028}' | '\u{2029}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{2069}'
        | '\u{FEFF}' | '\u{00AD}'
        // Caracteres de etiqueta ("ASCII smuggling"): invisibles que el modelo lee.
        | '\u{E0000}'..='\u{E007F}'
        | '\u{061C}' | '\u{180E}'
        | '\u{206A}'..='\u{206F}'
        | '\u{FFF9}'..='\u{FFFB}'
        // Selectores de variación.
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{E0100}'..='\u{E01EF}'
        // Rellenos que se ven en blanco.
        | '\u{034F}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
        | '\u{2800}' | '\u{3164}' | '\u{FFA0}'
        | '\u{1D173}'..='\u{1D17A}')
}

/// Un rol ya guardado sigue cumpliendo las reglas (T2.4 lo re-valida antes de
/// pasarlo a `claude`).
pub fn valid_role(role: &str) -> bool {
    clean(role, MAX_ROLE, 0).is_some_and(|t| t == role)
}

/// Texto de una sola línea: recortado, con largo en `min..=max` caracteres y sin
/// caracteres de control (incluye \n, \r, \t) ni invisibles. `None` si no cumple.
fn clean(text: &str, max: usize, min: usize) -> Option<String> {
    let t = text.trim();
    let n = t.chars().count();
    let ok = !t.chars().any(|c| c.is_control() || is_invisible(c));
    (n >= min && n <= max && ok).then(|| t.to_string())
}

/// Número de un id con forma `a<n>`: n decimal sin ceros a la izquierda, 1..=9999.
fn id_num(id: &str) -> Option<u32> {
    let n = id.strip_prefix('a')?;
    if n.is_empty() || n.starts_with('0') || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok().filter(|v| (1..=MAX_ID).contains(v))
}

/// Reglas del equipo ya normalizado (nombres y roles recortados).
fn check_team(members: &[TeamMember]) -> Result<(), TeamReason> {
    if members.is_empty() {
        return Err(TeamReason::Empty);
    }
    if members.len() > MAX_MEMBERS {
        return Err(TeamReason::TooMany);
    }
    for (i, m) in members.iter().enumerate() {
        if id_num(&m.id).is_none() {
            return Err(TeamReason::UnknownId);
        }
        if clean(&m.name, MAX_NAME, 1).as_deref() != Some(m.name.as_str()) {
            return Err(TeamReason::Name);
        }
        if clean(&m.role, MAX_ROLE, 0).as_deref() != Some(m.role.as_str()) {
            return Err(TeamReason::Role);
        }
        for o in &members[..i] {
            if o.id == m.id {
                return Err(TeamReason::IdDuplicate);
            }
            if o.name.to_lowercase() == m.name.to_lowercase() {
                return Err(TeamReason::NameDuplicate);
            }
            if o.color == m.color {
                return Err(TeamReason::ColorDuplicate);
            }
        }
    }
    Ok(())
}

/// Entrada válida: equipo correcto y `next_id` mayor que todo id existente (y que
/// todavía permita crear ids). Si no, se ignora como si no existiera.
fn parse_entry(v: &serde_json::Value) -> Option<TeamEntry> {
    let e: TeamEntry = serde_json::from_value(v.clone()).ok()?;
    check_team(&e.members).ok()?;
    let max = e.members.iter().filter_map(|m| id_num(&m.id)).max()?;
    (e.next_id > max && e.next_id <= MAX_ID + 1).then_some(e)
}

fn same_key(v: &serde_json::Value, lower: &str) -> bool {
    v.get("path")
        .and_then(|p| p.as_str())
        .is_some_and(|p| p.to_lowercase() == lower)
}

/// Estado del archivo en disco.
enum Stored {
    /// No existe: se crea al guardar.
    Missing,
    /// Existe pero no es `{version: 1, teams: [...]}` válido (o no se pudo
    /// leer): se lee como vacío y NUNCA se pisa.
    Unreadable,
    Teams(Vec<serde_json::Value>),
}

fn read_raw(dir: &Path) -> Stored {
    let text = match std::fs::read_to_string(dir.join(FILE)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Stored::Missing,
        Err(_) => return Stored::Unreadable,
    };
    match serde_json::from_str::<TeamsFile>(&text) {
        Ok(f) if f.version == VERSION => Stored::Teams(f.teams),
        _ => Stored::Unreadable,
    }
}

/// Equipo y próximo id de `key` (ruta canónica): el guardado si es válido; si no
/// hay o no pasa la validación, el de por defecto.
fn load_entry(stored: &Stored, key: &str) -> (Vec<TeamMember>, u32) {
    let lower = key.to_lowercase();
    if let Stored::Teams(teams) = stored {
        let found = teams
            .iter()
            .filter(|v| same_key(v, &lower))
            .find_map(parse_entry);
        if let Some(e) = found {
            return (e.members, e.next_id);
        }
    }
    (default_team(), DEFAULT_NEXT_ID)
}

/// Equipo guardado para `key` o el de por defecto.
pub fn load(dir: &Path, key: &str) -> Vec<TeamMember> {
    load_entry(&read_raw(dir), key).0
}

fn io_error() -> ProjectError {
    ProjectError::Io {
        message: "no se pudo guardar el equipo".into(),
    }
}

/// Reemplaza el equipo completo de `key`. Un `id` presente debe existir en el
/// equipo actual; sin `id` Rust crea `a{next_id}` y `next_id` sube. Las demás
/// entradas del archivo se conservan tal cual. Si el archivo existe pero no se
/// puede leer, no se sobrescribe. El que llama debe serializar las llamadas
/// (ver `TeamLock`).
pub fn save(
    dir: &Path,
    key: &str,
    inputs: Vec<MemberInput>,
) -> Result<Vec<TeamMember>, ProjectError> {
    let stored = read_raw(dir);
    if matches!(stored, Stored::Unreadable) {
        return Err(ProjectError::Io {
            message: "teams.json no se puede leer; no se sobrescribe".into(),
        });
    }
    let (current, mut next) = load_entry(&stored, key);
    let mut members = Vec::with_capacity(inputs.len());
    for i in inputs {
        let id = match i.id {
            Some(id) if current.iter().any(|m| m.id == id) => id,
            Some(_) => return Err(invalid(TeamReason::UnknownId)),
            None => {
                // Con 9999 ids ya repartidos no se crean más (no pasa en la
                // práctica; así `next` nunca desborda).
                if next > MAX_ID {
                    return Err(ProjectError::Io {
                        message: "se agotaron los ids del equipo".into(),
                    });
                }
                let id = format!("a{next}");
                next += 1;
                id
            }
        };
        members.push(TeamMember {
            id,
            // Si no pasa la limpieza se deja tal cual: `check_team` lo rechaza.
            name: clean(&i.name, MAX_NAME, 1).unwrap_or(i.name),
            model: i.model,
            kind: i.kind,
            role: clean(&i.role, MAX_ROLE, 0).unwrap_or(i.role),
            color: i.color,
        });
    }
    check_team(&members).map_err(invalid)?;
    let lower = key.to_lowercase();
    let mut teams = match stored {
        Stored::Teams(t) => t.into_iter().filter(|v| !same_key(v, &lower)).collect(),
        _ => Vec::new(),
    };
    let entry = TeamEntry {
        path: key.to_string(),
        next_id: next,
        members: members.clone(),
    };
    teams.push(serde_json::to_value(entry).map_err(|_| io_error())?);
    let json = serde_json::to_string_pretty(&TeamsFile {
        version: VERSION,
        teams,
    })
    .map_err(|_| io_error())?;
    std::fs::create_dir_all(dir).map_err(|_| io_error())?;
    super::recent::atomic_write(dir, FILE, &json).map_err(|_| io_error())?;
    Ok(members)
}

/// Por qué no se pudo armar la pareja de una tarea.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickError {
    DevNotFound,
    DevNotDeveloper,
    AuditorNotFound,
    AuditorNotAuditor,
}

/// Elige quiénes trabajan en una tarea: un `desarrolla` y, opcionalmente, un
/// `audita`. La firma ya impide más de uno de cada tipo. Lo usará T2.4.
#[allow(dead_code)]
pub fn pick_for_task(
    team: &[TeamMember],
    dev_id: &str,
    aud_id: Option<&str>,
) -> Result<(TeamMember, Option<TeamMember>), PickError> {
    let dev = team
        .iter()
        .find(|m| m.id == dev_id)
        .ok_or(PickError::DevNotFound)?;
    if dev.kind != Kind::Desarrolla {
        return Err(PickError::DevNotDeveloper);
    }
    let aud = match aud_id {
        None => None,
        Some(id) => {
            let a = team
                .iter()
                .find(|m| m.id == id)
                .ok_or(PickError::AuditorNotFound)?;
            if a.kind != Kind::Audita {
                return Err(PickError::AuditorNotAuditor);
            }
            Some(a.clone())
        }
    };
    Ok((dev.clone(), aud))
}

/// Valida la ruta (el front no puede pedir cualquiera) y lee el equipo.
fn get_in(dir: &Path, path: &str) -> Result<Vec<TeamMember>, ProjectError> {
    let project = validate(path)?;
    Ok(load(dir, &project.path))
}

fn save_in(
    dir: &Path,
    lock: &TeamLock,
    path: &str,
    inputs: Vec<MemberInput>,
) -> Result<Vec<TeamMember>, ProjectError> {
    let project = validate(path)?;
    let _g = lock.0.lock().unwrap_or_else(|e| e.into_inner());
    save(dir, &project.path, inputs)
}

#[tauri::command]
pub async fn team_get(app: AppHandle, path: String) -> Result<Vec<TeamMember>, ProjectError> {
    let dir = data_dir(&app)?;
    blocking(move || get_in(&dir, &path)).await
}

#[tauri::command]
pub async fn team_save(
    app: AppHandle,
    path: String,
    members: Vec<MemberInput>,
) -> Result<Vec<TeamMember>, ProjectError> {
    let dir = data_dir(&app)?;
    blocking(move || save_in(&dir, &app.state::<TeamLock>(), &path, members)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::testutil::TempDir;

    fn input(name: &str, kind: Kind, color: Color) -> MemberInput {
        MemberInput {
            id: None,
            name: name.into(),
            model: Model::Haiku,
            kind,
            role: String::new(),
            color,
        }
    }

    fn one() -> Vec<MemberInput> {
        vec![input("Ana", Kind::Desarrolla, Color::Lima)]
    }

    fn reason(r: Result<Vec<TeamMember>, ProjectError>) -> TeamReason {
        match r {
            Err(ProjectError::InvalidTeam { reason }) => reason,
            other => panic!("se esperaba invalid_team, vino {other:?}"),
        }
    }

    fn data(t: &TempDir) -> std::path::PathBuf {
        t.path().join("datos")
    }

    #[test]
    fn sin_archivo_da_el_equipo_por_defecto_y_no_escribe() {
        let t = TempDir::new();
        let team = load(&data(&t), "C:\\p");
        assert_eq!(team, default_team());
        assert_eq!(team[0].name, "Sonnet");
        assert_eq!(team[0].kind, Kind::Desarrolla);
        assert_eq!(team[0].color, Color::Naranja);
        assert_eq!(team[1].name, "Opus");
        assert_eq!(team[1].kind, Kind::Audita);
        assert_eq!(team[1].color, Color::Azul);
        assert!(!data(&t).exists());
    }

    #[test]
    fn guardar_y_volver_a_leer() {
        let t = TempDir::new();
        let saved = save(&data(&t), "C:\\p", one()).unwrap();
        assert_eq!(load(&data(&t), "C:\\p"), saved);
        assert_eq!(saved[0].name, "Ana");
    }

    #[test]
    fn otro_proyecto_no_ve_el_equipo() {
        let t = TempDir::new();
        let zoe = vec![input("Zoe", Kind::Audita, Color::Rosa)];
        save(&data(&t), "C:\\p", one()).unwrap();
        save(&data(&t), "C:\\q", zoe).unwrap();
        assert_eq!(load(&data(&t), "C:\\p")[0].name, "Ana");
        assert_eq!(load(&data(&t), "C:\\q")[0].name, "Zoe");
        assert_eq!(load(&data(&t), "C:\\otro"), default_team());
    }

    #[test]
    fn la_ruta_no_distingue_mayusculas() {
        let t = TempDir::new();
        save(&data(&t), "C:\\Proy", one()).unwrap();
        assert_eq!(load(&data(&t), "c:\\proy")[0].name, "Ana");
        let bo = vec![input("Bo", Kind::Audita, Color::Rosa)];
        save(&data(&t), "c:\\PROY", bo).unwrap();
        let text = std::fs::read_to_string(data(&t).join(FILE)).unwrap();
        let f: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(f["teams"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn modelo_kind_y_color_invalidos_fallan_al_deserializar() {
        let ok = r##"{"id":null,"name":"A","model":"sonnet","kind":"desarrolla","role":"","color":"#FF8A3D"}"##;
        assert!(serde_json::from_str::<MemberInput>(ok).is_ok());
        for (de, a) in [
            ("sonnet", "gpt"),
            ("desarrolla", "revisa"),
            ("#FF8A3D", "#ff8a3d"),
            ("#FF8A3D", "#000000"),
        ] {
            let mal = ok.replace(de, a);
            assert!(serde_json::from_str::<MemberInput>(&mal).is_err(), "{a}");
        }
    }

    #[test]
    fn color_repetido() {
        let t = TempDir::new();
        let v = vec![
            input("A", Kind::Desarrolla, Color::Lima),
            input("B", Kind::Audita, Color::Lima),
        ];
        assert_eq!(reason(save(&data(&t), "p", v)), TeamReason::ColorDuplicate);
    }

    #[test]
    fn nombres_invalidos() {
        let t = TempDir::new();
        for n in ["", "   ", &"x".repeat(25), "a\nb", "a\tb"] {
            let v = vec![input(n, Kind::Desarrolla, Color::Lima)];
            assert_eq!(reason(save(&data(&t), "p", v)), TeamReason::Name, "{n:?}");
        }
        // 24 caracteres (con ñ) y espacios alrededor: válido, queda recortado.
        let largo = format!("  {}  ", "ñ".repeat(24));
        let v = vec![input(&largo, Kind::Audita, Color::Rosa)];
        assert_eq!(save(&data(&t), "p", v).unwrap()[0].name, "ñ".repeat(24));
    }

    #[test]
    fn nombres_duplicados_sin_distinguir_mayusculas() {
        let t = TempDir::new();
        let v = vec![
            input("Ana", Kind::Desarrolla, Color::Lima),
            input("ANA", Kind::Audita, Color::Rosa),
        ];
        assert_eq!(reason(save(&data(&t), "p", v)), TeamReason::NameDuplicate);
    }

    #[test]
    fn roles_invalidos() {
        let t = TempDir::new();
        for r in ["x".repeat(61), "a\nb".to_string(), "a\rb".to_string()] {
            let mut v = one();
            v[0].role = r;
            assert_eq!(reason(save(&data(&t), "p", v)), TeamReason::Role);
        }
        let mut v = one();
        v[0].role = format!(" {} ", "y".repeat(60));
        assert_eq!(save(&data(&t), "p", v).unwrap()[0].role, "y".repeat(60));
        // Vacío y solo espacios son válidos y quedan "".
        for r in ["", "   "] {
            let mut v = one();
            v[0].role = r.into();
            assert_eq!(save(&data(&t), "p", v).unwrap()[0].role, "");
        }
    }

    #[test]
    fn invisibles_y_separadores_se_rechazan_en_nombre_y_rol() {
        let t = TempDir::new();
        for c in [
            '\u{2028}',
            '\u{202E}',
            '\u{200B}',
            '\u{FEFF}',
            '\u{00AD}',
            '\u{E0041}',
            '\u{FE0F}',
            '\u{061C}',
            '\u{180E}',
            '\u{206A}',
            '\u{FFF9}',
            '\u{E0100}',
            // Bordes de los rangos agregados.
            '\u{E0000}',
            '\u{E007F}',
            '\u{FE00}',
            '\u{FE0F}',
            '\u{E01EF}',
            '\u{206F}',
            '\u{FFFB}',
            // Rellenos.
            '\u{034F}',
            '\u{115F}',
            '\u{1160}',
            '\u{17B4}',
            '\u{17B5}',
            '\u{2800}',
            '\u{3164}',
            '\u{FFA0}',
            '\u{1D173}',
            '\u{1D17A}',
        ] {
            let mut v = one();
            v[0].name = format!("a{c}b");
            assert_eq!(reason(save(&data(&t), "p", v)), TeamReason::Name, "{c:?}");
            let mut v = one();
            v[0].role = format!("a{c}b");
            assert_eq!(reason(save(&data(&t), "p", v)), TeamReason::Role, "{c:?}");
        }
    }

    #[test]
    fn valid_role_rechaza_invisibles_y_largos() {
        assert!(valid_role(""));
        assert!(valid_role("escribe tests"));
        assert!(!valid_role("a\u{E0041}"));
        assert!(!valid_role(" con espacios"));
        assert!(!valid_role(&"x".repeat(61)));
    }

    #[test]
    fn cero_y_siete_miembros() {
        let t = TempDir::new();
        assert_eq!(reason(save(&data(&t), "p", vec![])), TeamReason::Empty);
        let colores = [
            Color::Naranja,
            Color::Azul,
            Color::Amarillo,
            Color::Rosa,
            Color::Celeste,
            Color::Lima,
            Color::Lima,
        ];
        let v: Vec<_> = colores
            .iter()
            .enumerate()
            .map(|(i, c)| input(&format!("m{i}"), Kind::Desarrolla, *c))
            .collect();
        assert_eq!(reason(save(&data(&t), "p", v.clone())), TeamReason::TooMany);
        assert_eq!(save(&data(&t), "p", v[..6].to_vec()).unwrap().len(), 6);
    }

    #[test]
    fn ids_desconocidos_nuevos_unicos_y_existentes_conservados() {
        let t = TempDir::new();
        let d = data(&t);
        let mut v = one();
        v[0].id = Some("zz".into());
        assert_eq!(reason(save(&d, "p", v)), TeamReason::UnknownId);

        // Parte del equipo por defecto (a1, a2): se conserva a2 y se agregan dos.
        let mut op = input("Opus", Kind::Audita, Color::Azul);
        op.id = Some("a2".into());
        let v = vec![
            op.clone(),
            input("N1", Kind::Desarrolla, Color::Lima),
            input("N2", Kind::Desarrolla, Color::Rosa),
        ];
        let s = save(&d, "p", v).unwrap();
        let ids: Vec<_> = s.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["a2", "a3", "a4"]);

        // Mismo id dos veces.
        let mut dup = op.clone();
        dup.name = "Otro".into();
        dup.color = Color::Celeste;
        assert_eq!(
            reason(save(&d, "p", vec![op, dup])),
            TeamReason::IdDuplicate
        );
    }

    #[test]
    fn archivo_corrupto_o_version_desconocida_da_default() {
        let t = TempDir::new();
        let d = data(&t);
        std::fs::create_dir_all(&d).unwrap();
        for malo in [
            "{ no es json",
            r#"{"version":2,"teams":[]}"#,
            r#"{"version":1,"teams":"x"}"#,
            r#"[1,2]"#,
        ] {
            std::fs::write(d.join(FILE), malo).unwrap();
            assert_eq!(load(&d, "p"), default_team());
            // Guardar NO pisa un archivo que no se puede leer.
            assert!(matches!(save(&d, "p", one()), Err(ProjectError::Io { .. })));
            assert_eq!(std::fs::read_to_string(d.join(FILE)).unwrap(), malo);
        }
    }

    fn entrada(path: &str, next_id: u32, ids: &[&str]) -> serde_json::Value {
        let cols = ["#FF8A3D", "#5B7CFF", "#F5C84B"];
        let members: Vec<_> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                serde_json::json!({"id":id,"name":format!("n{i}"),"model":"opus",
                "kind":"audita","role":"","color":cols[i]})
            })
            .collect();
        serde_json::json!({"path":path,"next_id":next_id,"members":members})
    }

    #[test]
    fn entrada_ilegible_de_otro_proyecto_se_conserva_al_guardar() {
        let t = TempDir::new();
        let d = data(&t);
        std::fs::create_dir_all(&d).unwrap();
        let rota = serde_json::json!({"path":"q","members":"basura"});
        let sin_path = serde_json::json!({"x":1});
        let invalida = entrada("r", 1, &["a1"]); // next_id <= id existente
        let buena = entrada("s", 3, &["a1", "a2"]);
        let file = serde_json::json!({"version":1,"teams":[rota,sin_path,invalida,buena]});
        std::fs::write(d.join(FILE), file.to_string()).unwrap();
        // Al leer, las ilegibles se ven como default y la buena como es.
        assert_eq!(load(&d, "q"), default_team());
        assert_eq!(load(&d, "r"), default_team());
        assert_eq!(load(&d, "s").len(), 2);
        save(&d, "p", one()).unwrap();
        let got: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(d.join(FILE)).unwrap()).unwrap();
        let teams = got["teams"].as_array().unwrap();
        assert_eq!(teams.len(), 5);
        assert_eq!(teams[..4], file["teams"].as_array().unwrap()[..]);
        assert_eq!(teams[4]["path"], "p");
    }

    #[test]
    fn ids_con_forma_invalida_hacen_invalida_la_entrada() {
        let t = TempDir::new();
        let d = data(&t);
        std::fs::create_dir_all(&d).unwrap();
        for id in ["a4294967295", "x1", "a0", "a01", "a10000", "a", "a-1"] {
            let f = serde_json::json!({"version":1,"teams":[entrada("p", 9999, &[id])]});
            std::fs::write(d.join(FILE), f.to_string()).unwrap();
            assert_eq!(load(&d, "p"), default_team(), "{id}");
        }
        // next_id desbordado o por debajo de un id existente.
        for n in [u32::MAX, 10_001, 2, 0] {
            let f = serde_json::json!({"version":1,"teams":[entrada("p", n, &["a1", "a2"])]});
            std::fs::write(d.join(FILE), f.to_string()).unwrap();
            assert_eq!(load(&d, "p"), default_team(), "{n}");
        }
    }

    #[test]
    fn id_borrado_no_se_reutiliza() {
        let t = TempDir::new();
        let d = data(&t);
        // Parte del default (a1, a2): se queda solo a1.
        let mut s = input("Sonnet", Kind::Desarrolla, Color::Naranja);
        s.id = Some("a1".into());
        save(&d, "p", vec![s.clone()]).unwrap();
        let v = vec![s, input("Nuevo", Kind::Audita, Color::Azul)];
        let r = save(&d, "p", v).unwrap();
        assert_eq!(r[1].id, "a3");
        // Y otra vez: borro a3, agrego otro: recibe a4.
        let mut s = input("Sonnet", Kind::Desarrolla, Color::Naranja);
        s.id = Some("a1".into());
        let v = vec![s, input("Otro", Kind::Audita, Color::Azul)];
        assert_eq!(save(&d, "p", v).unwrap()[1].id, "a4");
    }

    #[test]
    fn next_id_agotado_da_error_io() {
        let t = TempDir::new();
        let d = data(&t);
        std::fs::create_dir_all(&d).unwrap();
        let f = serde_json::json!({"version":1,"teams":[entrada("p", 10_000, &["a9999"])]});
        std::fs::write(d.join(FILE), f.to_string()).unwrap();
        assert_eq!(load(&d, "p").len(), 1);
        assert!(matches!(save(&d, "p", one()), Err(ProjectError::Io { .. })));
    }

    #[test]
    fn equipo_guardado_invalido_se_trata_como_ausente() {
        let t = TempDir::new();
        let d = data(&t);
        std::fs::create_dir_all(&d).unwrap();
        let json = r##"{"version":1,"teams":[{"path":"p","next_id":3,"members":[
          {"id":"a1","name":"A","model":"opus","kind":"audita","role":"","color":"#FF8A3D"},
          {"id":"a2","name":"B","model":"opus","kind":"audita","role":"","color":"#FF8A3D"}]},
          {"path":"q","next_id":1,"members":[]}]}"##;
        std::fs::write(d.join(FILE), json).unwrap();
        assert_eq!(load(&d, "p"), default_team());
        assert_eq!(load(&d, "q"), default_team());
    }

    #[test]
    fn json_hacia_el_front_tiene_exactamente_estos_campos() {
        let v = serde_json::to_value(&default_team()[0]).unwrap();
        let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["color", "id", "kind", "model", "name", "role"]);
        assert_eq!(v["color"], "#FF8A3D");
        assert_eq!(v["kind"], "desarrolla");
        assert_eq!(v["model"], "sonnet");
        let e = serde_json::to_value(invalid(TeamReason::NameDuplicate)).unwrap();
        assert_eq!(
            e,
            serde_json::json!({"kind":"invalid_team","reason":"name_duplicate"})
        );
    }

    #[test]
    fn formato_exacto_de_teams_json() {
        let t = TempDir::new();
        let d = data(&t);
        let mut v = one();
        v[0].role = "escribe tests".into();
        save(&d, "C:\\p", v).unwrap();
        let text = std::fs::read_to_string(d.join(FILE)).unwrap();
        let got: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            got,
            serde_json::json!({"version":1,"teams":[{"path":"C:\\p","next_id":4,"members":[
              {"id":"a3","name":"Ana","model":"haiku","kind":"desarrolla",
               "role":"escribe tests","color":"#B7E35A"}]}]})
        );
        assert!(!d.join("teams.json.tmp").exists());
    }

    #[test]
    fn pick_for_task_casos() {
        let team = default_team();
        let (d, a) = pick_for_task(&team, "a1", Some("a2")).unwrap();
        assert_eq!((d.id.as_str(), a.unwrap().id.as_str()), ("a1", "a2"));
        assert!(pick_for_task(&team, "a1", None).unwrap().1.is_none());
        assert_eq!(
            pick_for_task(&team, "a2", None),
            Err(PickError::DevNotDeveloper)
        );
        assert_eq!(
            pick_for_task(&team, "a1", Some("a1")),
            Err(PickError::AuditorNotAuditor)
        );
        assert_eq!(pick_for_task(&team, "x", None), Err(PickError::DevNotFound));
        assert_eq!(
            pick_for_task(&team, "a1", Some("x")),
            Err(PickError::AuditorNotFound)
        );
    }

    #[test]
    fn comandos_revalidan_la_ruta_y_usan_la_canonica() {
        let t = TempDir::new();
        let d = data(&t);
        let lock = TeamLock::default();
        // Carpeta que no es repo: se rechaza antes de tocar el equipo.
        let plain = t.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let p = plain.to_str().unwrap();
        assert!(get_in(&d, p).is_err());
        assert!(save_in(&d, &lock, p, one()).is_err());
        assert!(!d.exists());
        assert!(get_in(&d, "relativa").is_err());

        // Repo real con un commit.
        let repo = t.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let commit = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "i",
        ];
        for args in [&["init", "-q"][..], &commit[..]] {
            let out = crate::projects::git_command(&repo)
                .env("GIT_CONFIG_GLOBAL", "NUL")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success());
        }
        let r = repo.to_str().unwrap();
        assert_eq!(get_in(&d, r).unwrap(), default_team());
        let saved = save_in(&d, &lock, r, one()).unwrap();
        assert_eq!(get_in(&d, &r.to_uppercase()).unwrap(), saved);
    }
}
