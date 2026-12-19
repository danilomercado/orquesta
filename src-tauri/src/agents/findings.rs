//! Observaciones del auditor: se extraen del texto final del turno (hook `Stop`).
//!
//! Función pura: el texto entra, sale una lista validada o `invalido`. El texto
//! crudo nunca se guarda, se loguea ni sale de acá; solo salen campos ya validados.

use crate::projects::team::is_invisible;
use serde::{Deserialize, Serialize};

/// Más observaciones que esto = respuesta inválida (no se recorta en silencio: un
/// recorte esconde hallazgos sin que nadie se entere).
pub const MAX_FINDINGS: usize = 200;
const MAX_PATH: usize = 512;
const MAX_TEXT: usize = 2000;
const MAX_LINE: u64 = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Alta,
    Media,
    Baja,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Ok,
    Invalido,
}

/// Una observación ya validada (lo que ve el front).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// Ruta relativa con `/`.
    pub archivo: String,
    /// `None` si el auditor no sabe la línea.
    pub linea: Option<u32>,
    pub severidad: Severity,
    pub texto: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Findings {
    pub estado: State,
    pub observaciones: Vec<Finding>,
}

impl Findings {
    pub fn invalid() -> Self {
        Self {
            estado: State::Invalido,
            observaciones: Vec::new(),
        }
    }
}

/// Evento Tauri `audit-findings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuditFindingsEvent {
    pub task_id: String,
    pub estado: State,
    pub observaciones: Vec<Finding>,
}

impl AuditFindingsEvent {
    pub fn new(task_id: String, f: Findings) -> Self {
        Self {
            task_id,
            estado: f.estado,
            observaciones: f.observaciones,
        }
    }
}

// `deny_unknown_fields`: el prompt fija la forma exacta; un campo de más es una
// respuesta que no seguimos entendiendo, mejor "ver en la terminal" que adivinar.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawReport {
    observaciones: Vec<RawFinding>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFinding {
    archivo: String,
    // Ausente o null = "no sé la línea".
    #[serde(default)]
    linea: Option<u64>,
    severidad: Severity,
    texto: String,
}

/// El contenido del ÚLTIMO bloque ```json completo (cerco de línea propia).
fn last_json_block(text: &str) -> Option<String> {
    let text = text.replace("\r\n", "\n");
    let mut last = None;
    let mut cur: Option<Vec<&str>> = None;
    for line in text.lines() {
        let t = line.trim();
        match (&mut cur, t) {
            (None, "```json") => cur = Some(Vec::new()),
            (Some(buf), "```") => {
                last = Some(buf.join("\n"));
                cur = None;
            }
            (Some(buf), _) => buf.push(line),
            _ => {}
        }
    }
    last
}

fn bad_char(c: char) -> bool {
    c.is_control() || is_invisible(c)
}

/// Validación solo sintáctica (no toca el disco): un auditor puede comentar un
/// archivo borrado por la tarea, así que "existe" no es requisito. Quien abra el
/// archivo (T5.2b) canonicaliza dentro del worktree.
fn clean_path(p: &str) -> Option<String> {
    if p.is_empty()
        || p.chars().count() > MAX_PATH
        || p.chars().any(|c| bad_char(c) || ":<>\"|?*".contains(c))
        || p.starts_with(['/', '\\'])
    {
        return None;
    }
    let parts: Vec<&str> = p.split(['/', '\\']).collect();
    // Vacío (`a//b`), `.`, `..` y partes de solo puntos o espacios (Windows las recorta).
    if parts
        .iter()
        .any(|s| s.trim_end_matches(['.', ' ']).is_empty())
    {
        return None;
    }
    Some(parts.join("/"))
}

fn clean_text(t: &str) -> bool {
    !t.trim().is_empty()
        && t.chars().count() <= MAX_TEXT
        && !t.chars().any(|c| c != '\n' && bad_char(c))
}

fn validate(raw: RawReport) -> Option<Vec<Finding>> {
    if raw.observaciones.len() > MAX_FINDINGS {
        return None;
    }
    raw.observaciones
        .into_iter()
        .map(|o| {
            let linea = match o.linea {
                None => None,
                Some(n) if (1..=MAX_LINE).contains(&n) => Some(n as u32),
                Some(_) => return None,
            };
            if !clean_text(&o.texto) {
                return None;
            }
            Some(Finding {
                archivo: clean_path(&o.archivo)?,
                linea,
                severidad: o.severidad,
                texto: o.texto,
            })
        })
        .collect()
}

pub fn parse_findings(text: &str) -> Findings {
    let Some(block) = last_json_block(text) else {
        return Findings::invalid();
    };
    let Ok(raw) = serde_json::from_str::<RawReport>(&block) else {
        return Findings::invalid();
    };
    match validate(raw) {
        Some(observaciones) => Findings {
            estado: State::Ok,
            observaciones,
        },
        None => Findings::invalid(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap(json: &str) -> String {
        format!("Resumen.\n```json\n{json}\n```\n")
    }

    fn one(archivo: &str, linea: &str, sev: &str, texto: &str) -> String {
        wrap(&format!(
            r#"{{"observaciones":[{{"archivo":{archivo},"linea":{linea},"severidad":"{sev}","texto":{texto}}}]}}"#
        ))
    }

    fn ok_path(p: &str) -> bool {
        parse_findings(&one(
            &serde_json::to_string(p).unwrap(),
            "1",
            "alta",
            "\"t\"",
        ))
        .estado
            == State::Ok
    }

    #[test]
    fn valido() {
        let f = parse_findings(&one(
            "\"src\\\\a.rs\"",
            "12",
            "media",
            "\"Falta un test\\nlinea 2\"",
        ));
        assert_eq!(f.estado, State::Ok);
        assert_eq!(
            f.observaciones,
            [Finding {
                archivo: "src/a.rs".into(),
                linea: Some(12),
                severidad: Severity::Media,
                texto: "Falta un test\nlinea 2".into(),
            }]
        );
    }

    #[test]
    fn linea_nula_o_ausente_es_valida() {
        assert_eq!(
            parse_findings(&one("\"a.rs\"", "null", "baja", "\"x\"")).observaciones[0].linea,
            None
        );
        let sin = wrap(r#"{"observaciones":[{"archivo":"a.rs","severidad":"baja","texto":"x"}]}"#);
        assert_eq!(parse_findings(&sin).estado, State::Ok);
    }

    #[test]
    fn vacio_es_ok_con_lista_vacia() {
        let f = parse_findings(&wrap(r#"{"observaciones":[]}"#));
        assert_eq!((f.estado, f.observaciones.len()), (State::Ok, 0));
    }

    #[test]
    fn sin_bloque_json_roto_o_sin_cerrar_es_invalido() {
        for t in [
            "",
            "sin bloque",
            "```\n{\"observaciones\":[]}\n```",
            "```json\n{\"observaciones\":[]}",
            &wrap("{no es json"),
            &wrap("[]"),
            &wrap(r#"{"otra":[]}"#),
        ] {
            assert_eq!(parse_findings(t), Findings::invalid(), "{t}");
        }
    }

    #[test]
    fn varios_bloques_gana_el_ultimo_y_tolera_crlf() {
        let t = format!(
            "{}{}",
            one("\"a.rs\"", "1", "alta", "\"viejo\""),
            wrap(r#"{"observaciones":[]}"#)
        )
        .replace('\n', "\r\n");
        let f = parse_findings(&t);
        assert_eq!((f.estado, f.observaciones.len()), (State::Ok, 0));
        // Si el último está roto, no se cae al anterior.
        let t = format!("{}{}", one("\"a.rs\"", "1", "alta", "\"x\""), wrap("{roto"));
        assert_eq!(parse_findings(&t), Findings::invalid());
    }

    #[test]
    fn severidad_desconocida_o_en_mayusculas() {
        for s in ["critica", "Alta", ""] {
            assert_eq!(
                parse_findings(&one("\"a.rs\"", "1", s, "\"x\"")),
                Findings::invalid()
            );
        }
    }

    #[test]
    fn rutas() {
        for bien in ["a.rs", "src/a.rs", "src\\a.rs", ".claude/x.md", "a b/c.rs"] {
            assert!(ok_path(bien), "{bien}");
        }
        for mal in [
            "",
            "/etc/passwd",
            "\\a.rs",
            "C:\\a.rs",
            "C:a.rs",
            "c:/a.rs",
            "\\\\srv\\share\\a.rs",
            "//srv/share/a.rs",
            "../a.rs",
            "src/../../a.rs",
            "src\\..\\a.rs",
            "./a.rs",
            "a//b.rs",
            "a/...  /b.rs",
            "a.rs:flujo",
            "a\u{0}.rs",
            "a\n.rs",
            "a\u{202e}.rs",
            "a*.rs",
            &"x".repeat(MAX_PATH + 1),
        ] {
            assert!(!ok_path(mal), "{mal:?}");
        }
    }

    #[test]
    fn campos_de_mas_o_faltantes() {
        for j in [
            r#"{"observaciones":[],"extra":1}"#,
            r#"{"observaciones":[{"archivo":"a","linea":1,"severidad":"alta","texto":"x","mas":1}]}"#,
            r#"{"observaciones":[{"linea":1,"severidad":"alta","texto":"x"}]}"#,
            r#"{"observaciones":[{"archivo":"a","linea":1,"severidad":"alta"}]}"#,
        ] {
            assert_eq!(parse_findings(&wrap(j)), Findings::invalid(), "{j}");
        }
    }

    #[test]
    fn lineas_invalidas() {
        for l in [
            "0",
            "-1",
            "1.5",
            "\"3\"",
            "10000001",
            "99999999999999999999",
            "true",
        ] {
            assert_eq!(
                parse_findings(&one("\"a\"", l, "alta", "\"x\"")),
                Findings::invalid(),
                "{l}"
            );
        }
        assert_eq!(
            parse_findings(&one("\"a\"", "10000000", "alta", "\"x\"")).estado,
            State::Ok
        );
    }

    #[test]
    fn textos_invalidos() {
        let largo = format!("\"{}\"", "x".repeat(MAX_TEXT + 1));
        let justo = format!("\"{}\"", "x".repeat(MAX_TEXT));
        for t in [
            "\"\"",
            "\"  \\n \"",
            "\"a\\u0000b\"",
            "\"a\\tb\"",
            "\"a\\rb\"",
            &largo,
        ] {
            assert_eq!(
                parse_findings(&one("\"a\"", "1", "alta", t)),
                Findings::invalid(),
                "{t}"
            );
        }
        assert_eq!(
            parse_findings(&one("\"a\"", "1", "alta", &justo)).estado,
            State::Ok
        );
    }

    #[test]
    fn tope_de_observaciones() {
        let item = r#"{"archivo":"a","linea":1,"severidad":"baja","texto":"x"}"#;
        let con = |n: usize| {
            wrap(&format!(
                r#"{{"observaciones":[{}]}}"#,
                vec![item; n].join(",")
            ))
        };
        let f = parse_findings(&con(MAX_FINDINGS));
        assert_eq!((f.estado, f.observaciones.len()), (State::Ok, MAX_FINDINGS));
        assert_eq!(parse_findings(&con(MAX_FINDINGS + 1)), Findings::invalid());
    }

    #[test]
    fn json_exacto_del_evento() {
        let f = parse_findings(&one("\"a.rs\"", "3", "alta", "\"x\""));
        let v = serde_json::to_value(AuditFindingsEvent::new("a-1".into(), f)).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "task_id": "a-1",
                "estado": "ok",
                "observaciones": [
                    {"archivo": "a.rs", "linea": 3, "severidad": "alta", "texto": "x"}
                ]
            })
        );
        let inv = serde_json::to_value(AuditFindingsEvent::new("a-2".into(), Findings::invalid()))
            .unwrap();
        assert_eq!(
            inv,
            serde_json::json!({"task_id": "a-2", "estado": "invalido", "observaciones": []})
        );
    }
}
