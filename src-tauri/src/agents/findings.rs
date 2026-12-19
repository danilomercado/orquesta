//! Observaciones del auditor: se extraen del texto final del turno (hook `Stop`).
//!
//! Función pura: el texto entra, sale una lista validada o `invalido`. El texto
//! crudo nunca se guarda, se loguea ni sale de acá; solo salen campos ya validados.
//!
//! Lector tolerante: cada observación se valida por separado. Las buenas salen, las
//! malas se descartan y se cuentan en `descartadas` (el panel avisa "ver en la
//! terminal"); así una observación mal escrita no tira el informe entero.

use crate::agents::command::is_reserved;
use crate::projects::team::is_invisible;
use serde::{Deserialize, Serialize};

/// Se leen como mucho estas observaciones; las que sobran se suman a `descartadas`
/// (un solo contador: para el panel "no se muestra" es lo mismo que "inválida").
pub const MAX_FINDINGS: usize = 200;
const MAX_PATH: usize = 512;
const MAX_TEXT: usize = 2000;
const MAX_LINE: u64 = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
    /// Observaciones que no se pudieron mostrar (mal formadas o pasadas del tope).
    pub descartadas: u32,
}

impl Findings {
    pub fn invalid() -> Self {
        Self {
            estado: State::Invalido,
            observaciones: Vec::new(),
            descartadas: 0,
        }
    }
}

/// Evento Tauri `audit-findings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuditFindingsEvent {
    pub task_id: String,
    pub estado: State,
    pub observaciones: Vec<Finding>,
    pub descartadas: u32,
}

impl AuditFindingsEvent {
    pub fn new(task_id: String, f: Findings) -> Self {
        Self {
            task_id,
            estado: f.estado,
            observaciones: f.observaciones,
            descartadas: f.descartadas,
        }
    }
}

// Sin `deny_unknown_fields`: un campo de más se ignora y no se copia al resultado.
#[derive(Deserialize)]
struct RawReport {
    // Cada elemento se valida aparte (`Value`): uno malo no tira a los demás.
    observaciones: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawFinding {
    archivo: String,
    // Ausente o null = "no sé la línea".
    #[serde(default)]
    linea: Option<u64>,
    severidad: String,
    texto: String,
}

/// El contenido del ÚLTIMO bloque ```json (cerco de línea propia). Si después del
/// último cerrado se abrió otro sin cerrar, no hay informe confiable: `None`.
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
    if cur.is_some() {
        return None;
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
    // Vacío (`a//b`), `.`, `..`, y partes que terminan en punto o espacio (Windows
    // las recorta: `a.` abre `a`) o son dispositivos (`con`, `nul.txt`, `com1`).
    if parts.iter().any(|s| {
        let stem = s.split('.').next().unwrap_or("").to_ascii_lowercase();
        s.is_empty() || s.ends_with(['.', ' ']) || is_reserved(stem.trim_end_matches(' '))
    }) {
        return None;
    }
    Some(parts.join("/"))
}

fn clean_text(t: &str) -> bool {
    !t.trim().is_empty()
        && t.chars().count() <= MAX_TEXT
        && !t.chars().any(|c| c != '\n' && c != '\t' && bad_char(c))
}

fn severity(s: &str) -> Option<Severity> {
    match s.to_lowercase().as_str() {
        "alta" => Some(Severity::Alta),
        "media" => Some(Severity::Media),
        "baja" => Some(Severity::Baja),
        _ => None,
    }
}

fn validate_one(v: serde_json::Value) -> Option<Finding> {
    let o: RawFinding = serde_json::from_value(v).ok()?;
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
        severidad: severity(&o.severidad)?,
        texto: o.texto,
    })
}

/// `invalido` si falta el bloque o no parsea. Un error de sintaxis JSON en CUALQUIER parte
/// del bloque (anidamiento mayor que 128, número fuera de rango como `1e400`, surrogate
/// suelto) invalida el informe entero: sin JSON bien formado no hay dónde cortar cada
/// observación. Solo la forma equivocada de una observación suelta se descarta y se cuenta.
pub fn parse_findings(text: &str) -> Findings {
    let Some(block) = last_json_block(text) else {
        return Findings::invalid();
    };
    let Ok(raw) = serde_json::from_str::<RawReport>(&block) else {
        return Findings::invalid();
    };
    let total = raw.observaciones.len();
    let observaciones: Vec<Finding> = raw
        .observaciones
        .into_iter()
        .take(MAX_FINDINGS)
        .filter_map(validate_one)
        .collect();
    Findings {
        estado: State::Ok,
        // El bloque entra en MAX_MESSAGE bytes: `total` cabe de sobra en u32.
        descartadas: (total - observaciones.len()) as u32,
        observaciones,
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
        .observaciones
        .len()
            == 1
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
            // Uno cerrado y después otro abierto sin cerrar: no hay informe confiable.
            &format!(
                "{}\n```json\n{{\"observaciones\":[]",
                wrap(r#"{"observaciones":[]}"#)
            ),
            &wrap("{no es json"),
            &wrap("[]"),
            &wrap(r#"{"otra":[]}"#),
        ] {
            assert_eq!(parse_findings(t), Findings::invalid(), "{t}");
        }
    }

    /// Un error de SINTAXIS JSON en cualquier parte del bloque invalida el informe entero
    /// (no se puede saber dónde termina cada observación): no entra al lector tolerante, que
    /// solo descarta observaciones con la forma equivocada.
    #[test]
    fn un_error_de_sintaxis_json_en_cualquier_parte_invalida_todo() {
        let buena = r#"{"archivo":"a.rs","linea":1,"severidad":"alta","texto":"t"}"#;
        let anidada = format!("{}{}", "[".repeat(200), "]".repeat(200));
        for t in [
            // Anidamiento mayor que el límite de serde_json (128).
            format!(r#"{{"observaciones":[{buena},{anidada}]}}"#),
            // Número fuera de rango.
            format!(r#"{{"observaciones":[{buena},{{"linea":1e400}}]}}"#),
            // Surrogate suelto en un escape.
            format!(r#"{{"observaciones":[{buena},{{"texto":"\ud800"}}]}}"#),
        ] {
            assert_eq!(parse_findings(&wrap(&t)), Findings::invalid(), "{t}");
        }
        // Control: lo que es sintácticamente válido pero de forma equivocada solo se descarta.
        let f = parse_findings(&wrap(&format!(
            r#"{{"observaciones":[{buena},{{"linea":1}}]}}"#
        )));
        assert_eq!(
            (f.estado, f.observaciones.len(), f.descartadas),
            (State::Ok, 1, 1)
        );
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
    fn severidad_en_mayusculas_ok_y_desconocida_descartada() {
        for (s, esperada) in [
            ("Alta", Severity::Alta),
            ("MEDIA", Severity::Media),
            ("baja", Severity::Baja),
        ] {
            let f = parse_findings(&one("\"a.rs\"", "1", s, "\"x\""));
            assert_eq!(f.estado, State::Ok);
            assert_eq!(f.observaciones[0].severidad, esperada);
        }
        for s in ["critica", "", "alta "] {
            let f = parse_findings(&one("\"a.rs\"", "1", s, "\"x\""));
            assert_eq!(
                (f.estado, f.observaciones.len(), f.descartadas),
                (State::Ok, 0, 1)
            );
        }
    }

    #[test]
    fn una_mala_entre_buenas_se_descarta_y_se_cuenta() {
        let j = r#"{"observaciones":[
            {"archivo":"a.rs","linea":1,"severidad":"alta","texto":"uno"},
            {"archivo":"../b.rs","linea":1,"severidad":"alta","texto":"mala"},
            {"archivo":"c.rs","linea":2,"severidad":"baja","texto":"tres"},
            "no es un objeto",
            {"archivo":"d.rs","linea":"3","severidad":"baja","texto":"linea de tipo malo"}
        ]}"#;
        let f = parse_findings(&wrap(j));
        assert_eq!(f.estado, State::Ok);
        assert_eq!(f.descartadas, 3);
        let textos: Vec<_> = f.observaciones.iter().map(|o| o.texto.as_str()).collect();
        assert_eq!(textos, ["uno", "tres"]);
    }

    #[test]
    fn campo_extra_se_ignora_y_no_se_copia() {
        for j in [
            r#"{"observaciones":[],"extra":1}"#,
            r#"{"observaciones":[{"archivo":"a","linea":1,"severidad":"alta","texto":"x","mas":1}]}"#,
        ] {
            let f = parse_findings(&wrap(j));
            assert_eq!((f.estado, f.descartadas), (State::Ok, 0), "{j}");
            let v = serde_json::to_value(&f.observaciones).unwrap();
            assert!(!v.to_string().contains("mas"));
        }
    }

    #[test]
    fn rutas() {
        for bien in [
            "a.rs",
            "src/a.rs",
            "src\\a.rs",
            ".claude/x.md",
            "a b/c.rs",
            "console.rs",
            "src/comx/a.rs",
            "com10.rs",
        ] {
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
            "con",
            "CON.txt",
            "src/nul.txt",
            "a/AUX/b.rs",
            "PRN.tar.gz",
            "com1",
            "x/LPT9.log",
            "COM0",
            "lpt0.txt",
            "COM¹",
            "x/LPT³.log",
            "CONIN$",
            "conout$.txt",
            "con .txt",
            "a.",
            "a ",
            "src/a./b.rs",
            "src/dir /b.rs",
            "a.rs.",
            "a.rs ",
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
    fn campos_faltantes_descartan_la_observacion() {
        for j in [
            r#"{"observaciones":[{"linea":1,"severidad":"alta","texto":"x"}]}"#,
            r#"{"observaciones":[{"archivo":"a","linea":1,"severidad":"alta"}]}"#,
            r#"{"observaciones":[{"archivo":"a","linea":1,"texto":"x"}]}"#,
        ] {
            let f = parse_findings(&wrap(j));
            assert_eq!(
                (f.estado, f.observaciones.len(), f.descartadas),
                (State::Ok, 0, 1),
                "{j}"
            );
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
            let f = parse_findings(&one("\"a\"", l, "alta", "\"x\""));
            assert_eq!(
                (f.estado, f.observaciones.len(), f.descartadas),
                (State::Ok, 0, 1),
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
            "\"a\\rb\"",
            "\"a\\u202eb\"",
            &largo,
        ] {
            let f = parse_findings(&one("\"a\"", "1", "alta", t));
            assert_eq!(
                (f.estado, f.observaciones.len(), f.descartadas),
                (State::Ok, 0, 1),
                "{t}"
            );
        }
        assert_eq!(
            parse_findings(&one("\"a\"", "1", "alta", &justo)).estado,
            State::Ok
        );
        // El tab sirve para citar código.
        let f = parse_findings(&one("\"a\"", "1", "alta", "\"\\tfn x() {}\\n\\t}\""));
        assert_eq!(f.observaciones[0].texto, "\tfn x() {}\n\t}");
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
        assert_eq!(
            (f.estado, f.observaciones.len(), f.descartadas),
            (State::Ok, MAX_FINDINGS, 0)
        );
        // Pasado el tope: las primeras 200 y el resto contado.
        let f = parse_findings(&con(250));
        assert_eq!(
            (f.estado, f.observaciones.len(), f.descartadas),
            (State::Ok, MAX_FINDINGS, 50)
        );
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
                ],
                "descartadas": 0
            })
        );
        let inv = serde_json::to_value(AuditFindingsEvent::new("a-2".into(), Findings::invalid()))
            .unwrap();
        assert_eq!(
            inv,
            serde_json::json!({"task_id": "a-2", "estado": "invalido", "observaciones": [], "descartadas": 0})
        );
        // Con descartadas: lista exacta de campos del evento.
        let f = parse_findings(&wrap(
            r#"{"observaciones":[{"archivo":"a.rs","severidad":"baja","texto":"x"},{"archivo":"/x","severidad":"baja","texto":"y"}]}"#,
        ));
        let v = serde_json::to_value(AuditFindingsEvent::new("a-3".into(), f)).unwrap();
        let mut campos: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        campos.sort();
        assert_eq!(
            campos,
            ["descartadas", "estado", "observaciones", "task_id"]
        );
        assert_eq!(v["descartadas"], 1);
        assert_eq!(v["observaciones"][0]["linea"], serde_json::Value::Null);
    }
}
