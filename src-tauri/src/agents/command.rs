//! Lógica pura para armar el comando `claude` de una tarea. No lanza nada:
//! devuelve el programa y la lista de argumentos. Nunca se arma una línea de
//! comandos como texto: cada argumento es un elemento propio del vector.

use crate::projects::team::{Kind, Model, TeamMember, valid_role};
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf, Prefix};

const MAX_PROMPT: usize = 8000;
const MAX_SLUG: usize = 40;
const MAX_WORDS: usize = 6;
const MAX_TRIES: u32 = 1000;

/// Motivo de rechazo: códigos fijos, nunca eco del prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandError {
    PromptEmpty,
    PromptTooLong,
    PromptNul,
    PromptHidden,
    InvalidSlug,
    InvalidRole,
    ClaudeNotFound,
    /// `build_args` es solo para quien desarrolla.
    NotDeveloper,
    /// `build_audit_args` es solo para quien audita.
    NotAuditor,
    /// La carpeta del diff no es absoluta, existente y limpia.
    InvalidDiffDir,
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::PromptEmpty => "El prompt está vacío.",
            Self::PromptTooLong => "El prompt supera los 8000 caracteres.",
            Self::PromptNul => "El prompt contiene un carácter nulo.",
            Self::PromptHidden => "El prompt contiene caracteres de etiqueta ocultos.",
            Self::InvalidSlug => "Nombre de worktree inválido.",
            Self::InvalidRole => "El rol del agente no es válido.",
            Self::NotDeveloper => "Este comando es solo para quien desarrolla.",
            Self::NotAuditor => "Este comando es solo para quien audita.",
            Self::InvalidDiffDir => "La carpeta del diff no es válida.",
            Self::ClaudeNotFound => {
                "No se encontró claude.exe en el PATH; instalá Claude Code con el instalador nativo."
            }
        })
    }
}

/// Recorta los extremos y exige 1 a 8000 caracteres sin NUL. Saltos de línea y
/// tabs se permiten: es el pedido de Danilo.
pub fn validate_prompt(prompt: &str) -> Result<String, CommandError> {
    let t = prompt.trim();
    if t.contains('\0') {
        return Err(CommandError::PromptNul);
    }
    // Caracteres de etiqueta: texto invisible que el modelo lee. Los demás
    // invisibles (p. ej. ZWJ de los emoji) se dejan pasar.
    if t.chars().any(|c| ('\u{E0000}'..='\u{E007F}').contains(&c)) {
        return Err(CommandError::PromptHidden);
    }
    match t.chars().count() {
        0 => Err(CommandError::PromptEmpty),
        n if n > MAX_PROMPT => Err(CommandError::PromptTooLong),
        _ => Ok(t.to_string()),
    }
}

/// Letra con tilde a su base ASCII; el resto de lo que no es `[a-z0-9]` es separador.
fn fold(c: char) -> char {
    match c {
        'á' | 'à' | 'ä' | 'â' | 'ã' | 'Á' | 'À' | 'Ä' | 'Â' | 'Ã' => 'a',
        'é' | 'è' | 'ë' | 'ê' | 'É' | 'È' | 'Ë' | 'Ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' | 'Í' | 'Ì' | 'Ï' | 'Î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' | 'Ó' | 'Ò' | 'Ö' | 'Ô' | 'Õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' | 'Ú' | 'Ù' | 'Ü' | 'Û' => 'u',
        'ñ' | 'Ñ' => 'n',
        'ç' | 'Ç' => 'c',
        c => c.to_ascii_lowercase(),
    }
}

/// Slug legible desde el prompt: `[a-z0-9]` y guiones, máx. 40, nunca vacío.
/// Se queda con las primeras 6 palabras para que el nombre del worktree sea corto.
pub fn slug_from_prompt(prompt: &str) -> String {
    let folded: String = prompt.chars().map(fold).collect();
    let words: Vec<&str> = folded
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|w| !w.is_empty())
        .take(MAX_WORDS)
        .collect();
    let joined = words.join("-");
    // Todo es ASCII: cortar por bytes es seguro.
    let cut = joined[..joined.len().min(MAX_SLUG)].trim_end_matches('-');
    if cut.is_empty() {
        "tarea".into()
    } else if is_reserved(cut) {
        format!("{cut}-tarea")
    } else {
        cut.into()
    }
}

/// Nombres de dispositivo de Windows (sin distinguir mayúsculas): como carpeta o rama darían
/// errores raros. Incluye `COM0`/`LPT0`, `COM¹ COM² COM³` y `LPT¹ LPT² LPT³` (superíndices
/// U+00B9, U+00B2, U+00B3) y `CONIN$`/`CONOUT$`.
pub(crate) fn is_reserved(s: &str) -> bool {
    let l = s.to_lowercase();
    if matches!(
        l.as_str(),
        "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
    ) {
        return true;
    }
    let mut c = l.chars();
    let (a, b, d, n) = (c.next(), c.next(), c.next(), c.next());
    let prefijo = matches!(
        (a, b, d),
        (Some('c'), Some('o'), Some('m')) | (Some('l'), Some('p'), Some('t'))
    );
    prefijo && c.next().is_none() && n.is_some_and(|n| matches!(n, '0'..='9' | '¹' | '²' | '³'))
}

/// `^[a-z0-9]+(-[a-z0-9]+)*$`, 1..=40, y no es un nombre reservado de Windows.
pub fn is_valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= MAX_SLUG
        && !is_reserved(slug)
        && slug.split('-').all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Primer slug libre: `base`, `base-2`, `base-3`… sin pasar de 40 (se recorta la
/// base para que entre el sufijo). `None` si agota los intentos.
pub fn unique_slug(base: &str, existe: impl Fn(&str) -> bool) -> Option<String> {
    // Además evita cortar por bytes en medio de un carácter no ASCII.
    if !is_valid_slug(base) {
        return None;
    }
    for n in 1..=MAX_TRIES {
        let candidate = if n == 1 {
            base.to_string()
        } else {
            let suffix = format!("-{n}");
            let keep = base.len().min(MAX_SLUG - suffix.len());
            let head = base[..keep].trim_end_matches('-');
            format!("{head}{suffix}")
        };
        if !existe(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Busca `claude.exe` en los directorios absolutos del PATH recibido, en orden.
/// Solo ese nombre exacto (sin distinguir mayúsculas): con `.cmd`/`.bat` Windows
/// pasa los argumentos por `cmd.exe` y un prompt con `&`, `|` o `%` ejecutaría
/// comandos (BatBadBut).
pub fn find_claude_exe(path_env: Option<&OsStr>) -> Result<PathBuf, CommandError> {
    let path_env = path_env.ok_or(CommandError::ClaudeNotFound)?;
    for dir in std::env::split_paths(path_env) {
        if !usable_path_dir(&dir) {
            continue;
        }
        // NTFS no distingue mayúsculas: `CLAUDE.EXE` también coincide.
        let exe = dir.join("claude.exe");
        if exe.is_file() {
            return Ok(exe);
        }
    }
    Err(CommandError::ClaudeNotFound)
}

/// Re-verificación justo antes de lanzar: `program` debe ser un archivo existente,
/// de nombre exactamente `claude.exe` (sin distinguir mayúsculas) y con ruta
/// absoluta con letra de unidad. Motivo: si la ruta desapareció entre la
/// búsqueda y el spawn, portable-pty prueba las extensiones de PATHEXT y podría
/// terminar lanzando un `claude.cmd` (BatBadBut: `cmd.exe` interpretaría `&`,
/// `|` o `%` del prompt).
pub fn verify_claude_exe(program: &Path) -> Result<(), CommandError> {
    let name_ok = program
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("claude.exe"));
    let dir_ok = program.parent().is_some_and(usable_path_dir);
    if name_ok && dir_ok && program.is_file() {
        Ok(())
    } else {
        Err(CommandError::ClaudeNotFound)
    }
}

/// Solo rutas con letra de unidad y raíz (`C:\...`). Descarta relativas,
/// `C:foo`, `\foo`, UNC (`\\srv\x`, `\\?\UNC\...`): no se busca en el cwd ni en red.
fn usable_path_dir(dir: &Path) -> bool {
    dir.is_absolute()
        && matches!(
            dir.components().next(),
            Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        )
}

fn model_arg(m: Model) -> &'static str {
    match m {
        Model::Sonnet => "sonnet",
        Model::Opus => "opus",
        Model::Haiku => "haiku",
    }
}

/// Argumentos de `claude` para una tarea. El prompt va al final, después de `--`,
/// para que un texto que empieza con `-` no se lea como opción.
pub fn build_args(
    member: &TeamMember,
    slug: &str,
    settings: &Path,
    prompt: &str,
) -> Result<Vec<OsString>, CommandError> {
    // Quien audita tiene su propio comando (`build_audit_args`): sin `--worktree`
    // y con herramientas de solo lectura. Por acá nunca se lanza.
    if member.kind != Kind::Desarrolla {
        return Err(CommandError::NotDeveloper);
    }
    if !is_valid_slug(slug) {
        return Err(CommandError::InvalidSlug);
    }
    if !valid_role(&member.role) {
        return Err(CommandError::InvalidRole);
    }
    let prompt = validate_prompt(prompt)?;
    let mut a: Vec<OsString> = vec![
        "--worktree".into(),
        slug.into(),
        "--model".into(),
        model_arg(member.model).into(),
    ];
    // Siempre explícito: la opción de línea de comandos le gana al `defaultMode`
    // de los settings del repo del cliente (que podría ser `bypassPermissions`).
    a.extend(["--permission-mode".into(), "default".into()]);
    // Hooks de esta tarea (archivo temporal propio, no `.claude/` del proyecto).
    a.extend(["--settings".into(), settings.as_os_str().to_owned()]);
    if !member.role.is_empty() {
        a.extend([
            "--append-system-prompt".into(),
            format!("Tu rol en este equipo: {}", member.role).into(),
        ]);
    }
    a.extend(["--".into(), prompt.into()]);
    Ok(a)
}

/// Herramientas del auditor: `--tools` las quita del contexto del modelo, así
/// que Edit, Write y Bash ni existen para él (el modo plan solo no alcanza).
const AUDIT_TOOLS: &str = "Read,Grep,Glob";
/// Nombre del diff dentro de la carpeta de la auditoría (lo crea la app, T5.1b).
pub const DIFF_FILE: &str = "cambios.diff";

/// Prompt fijo de auditoría: lo único variable es la ruta del diff.
fn audit_prompt(diff_file: &str) -> String {
    format!(
        "Sos un auditor de solo lectura. Revisá los cambios de una tarea de desarrollo.\n\
Los cambios están en el archivo {diff_file} (formato diff), dentro de la carpeta agregada con --add-dir.\n\
Podés leer archivos del worktree actual con Read, Grep y Glob para entender el contexto.\n\
No edites nada, no escribas archivos y no propongas ejecutar comandos.\n\
Buscá errores, riesgos de seguridad, casos sin cubrir y falta de tests.\n\
Terminá SIEMPRE tu respuesta con un único bloque de código ```json con esta forma exacta \
(lista vacía si no hay nada para observar):\n\
```json\n\
{{\"observaciones\":[{{\"archivo\":\"ruta/relativa\",\"linea\":12,\"severidad\":\"alta|media|baja\",\"texto\":\"...\"}}]}}\n\
```"
    )
}

/// La carpeta del diff: absoluta con letra de unidad (sin UNC), sin `..` ni
/// caracteres de control u ocultos (la ruta viaja dentro del prompt) y existente.
/// No se canonicaliza acá: la crea la app (T5.1b) y quien llama pasa la ruta
/// ya canónica; acá solo se rechaza lo dudoso.
fn valid_diff_dir(dir: &Path) -> bool {
    let Some(s) = dir.to_str() else {
        return false;
    };
    usable_path_dir(dir)
        && !s
            .chars()
            .any(|c| c.is_control() || ('\u{E0000}'..='\u{E007F}').contains(&c))
        && !dir.components().any(|c| matches!(c, Component::ParentDir))
        && dir.is_dir()
}

/// Argumentos de `claude` para el auditor. Sin `--worktree`: el proceso se lanza
/// con cwd en el worktree de la tarea. El prompt es fijo (no viene del front).
pub fn build_audit_args(
    member: &TeamMember,
    settings: &Path,
    diff_dir: &Path,
) -> Result<Vec<OsString>, CommandError> {
    if member.kind != Kind::Audita {
        return Err(CommandError::NotAuditor);
    }
    if !valid_role(&member.role) {
        return Err(CommandError::InvalidRole);
    }
    if !valid_diff_dir(diff_dir) {
        return Err(CommandError::InvalidDiffDir);
    }
    let prompt = audit_prompt(&diff_dir.join(DIFF_FILE).to_string_lossy());
    let mut a: Vec<OsString> = vec![
        "--model".into(),
        model_arg(member.model).into(),
        "--permission-mode".into(),
        "plan".into(),
        "--tools".into(),
        AUDIT_TOOLS.into(),
        "--add-dir".into(),
        diff_dir.as_os_str().to_owned(),
        "--settings".into(),
        settings.as_os_str().to_owned(),
        // El cwd es el worktree, que pudo escribir quien desarrolla: solo se
        // carga la configuración del usuario (no `.claude/settings*.json` del
        // worktree) y ningún servidor MCP salvo los de `--mcp-config` (no hay).
        "--setting-sources".into(),
        "user".into(),
        "--strict-mcp-config".into(),
        // Modo restringido: el auditor no lee fuera del worktree y de la carpeta del diff.
        "--restricted".into(),
    ];
    if !member.role.is_empty() {
        a.extend([
            "--append-system-prompt".into(),
            format!("Tu rol en este equipo: {}", member.role).into(),
        ]);
    }
    a.extend(["--".into(), prompt.into()]);
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::team::Color;
    use crate::projects::testutil::TempDir;

    fn member(kind: Kind, model: Model, role: &str) -> TeamMember {
        TeamMember {
            id: "a1".into(),
            name: "X".into(),
            model,
            kind,
            role: role.into(),
            color: Color::Naranja,
        }
    }

    fn strs(a: &[OsString]) -> Vec<String> {
        a.iter().map(|s| s.to_string_lossy().into_owned()).collect()
    }

    fn cfg() -> &'static Path {
        Path::new(r"C:\datos\hooks\t-1.json")
    }

    const MODELS: [Model; 3] = [Model::Sonnet, Model::Opus, Model::Haiku];

    #[test]
    fn desarrolla_nunca_lleva_flags_prohibidos_y_pide_permiso_por_defecto() {
        let kind = Kind::Desarrolla;
        for model in MODELS {
            for role in ["", "escribe tests"] {
                let a = strs(
                    &build_args(&member(kind, model, role), "mi-slug", cfg(), "hola").unwrap(),
                );
                let sep = a.iter().position(|x| x == "--").unwrap();
                // Solo se miran los argumentos antes de `--`: lo que va después
                // es el prompt, texto libre de Danilo.
                for x in &a[..sep] {
                    let x = x.to_lowercase();
                    assert!(!x.contains("dangerously-skip-permissions"));
                    assert!(!x.contains("bypasspermissions"));
                }
                // Exactamente un `--permission-mode` antes de `--`.
                let modos: Vec<_> = a[..sep]
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| *x == "--permission-mode")
                    .collect();
                assert_eq!(modos.len(), 1);
                assert_eq!(a[modos[0].0 + 1], "default");
                // `--settings` una sola vez y antes de `--`.
                let cfgs: Vec<_> = a
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| *x == "--settings")
                    .map(|(i, _)| i)
                    .collect();
                assert_eq!(cfgs.len(), 1);
                assert!(cfgs[0] + 1 < sep);
                assert_eq!(a[cfgs[0] + 1], cfg().to_str().unwrap());
                // La configuración del worktree y los MCP son del auditor, no de quien desarrolla.
                assert!(!a[..sep].iter().any(|x| {
                    [
                        "--setting-sources",
                        "--strict-mcp-config",
                        "--mcp-config",
                        "--restricted",
                    ]
                    .contains(&x.as_str())
                }));
                assert_eq!(a.len() - sep, 2);
                assert_eq!(a[sep + 1], "hola");
            }
        }
    }

    #[test]
    fn build_args_rechaza_al_auditor() {
        let aud = member(Kind::Audita, Model::Opus, "");
        assert_eq!(
            build_args(&aud, "s", cfg(), "hola"),
            Err(CommandError::NotDeveloper)
        );
    }

    fn pos(a: &[String], flag: &str) -> Vec<usize> {
        a.iter()
            .enumerate()
            .filter(|(_, x)| *x == flag)
            .map(|(i, _)| i)
            .collect()
    }

    #[test]
    fn auditor_comando_exacto_y_solo_lectura() {
        let t = TempDir::new();
        for model in MODELS {
            for role in ["", "revisa seguridad"] {
                let m = member(Kind::Audita, model, role);
                let a = strs(&build_audit_args(&m, cfg(), t.path()).unwrap());
                let sep = a.iter().position(|x| x == "--").unwrap();
                // Nada después de `--` salvo el prompt.
                assert_eq!(a.len() - sep, 2);
                let previos = &a[..sep];
                // Rol y modelo son de la lista; la ruta temporal no contiene
                // estos nombres (se mira el resto de los argumentos).
                for x in previos.iter().filter(|x| !x.contains("revisa")) {
                    let x = x.to_lowercase();
                    if x == t.path().to_str().unwrap().to_lowercase() {
                        continue;
                    }
                    for malo in [
                        "dangerously-skip-permissions",
                        "bypasspermissions",
                        "edit",
                        "write",
                        "bash",
                        "acceptedits",
                        "--worktree",
                    ] {
                        assert!(!x.contains(malo), "{x} contiene {malo}");
                    }
                }
                let modo = pos(previos, "--permission-mode");
                assert_eq!(modo.len(), 1);
                assert_eq!(a[modo[0] + 1], "plan");
                let tools = pos(previos, "--tools");
                assert_eq!(tools.len(), 1);
                assert_eq!(a[tools[0] + 1], "Read,Grep,Glob");
                let dirs = pos(previos, "--add-dir");
                assert_eq!(dirs.len(), 1);
                assert_eq!(a[dirs[0] + 1], t.path().to_str().unwrap());
                let cfgs = pos(previos, "--settings");
                assert_eq!(cfgs.len(), 1);
                assert_eq!(a[cfgs[0] + 1], cfg().to_str().unwrap());
                let fuentes = pos(previos, "--setting-sources");
                assert_eq!(fuentes.len(), 1);
                assert_eq!(a[fuentes[0] + 1], "user");
                assert_eq!(pos(previos, "--strict-mcp-config").len(), 1);
                assert!(pos(previos, "--mcp-config").is_empty());
                assert_eq!(pos(previos, "--restricted").len(), 1);
                let mods = pos(previos, "--model");
                assert_eq!(mods.len(), 1);
                assert_eq!(a[mods[0] + 1], model_arg(model));
                let roles = pos(previos, "--append-system-prompt");
                assert_eq!(roles.len(), usize::from(!role.is_empty()));
            }
        }
    }

    #[test]
    fn auditor_orden_exacto() {
        let t = TempDir::new();
        let m = member(Kind::Audita, Model::Haiku, "seguridad");
        let a = strs(&build_audit_args(&m, cfg(), t.path()).unwrap());
        let d = t.path().to_str().unwrap();
        assert_eq!(
            a[..a.len() - 1],
            [
                "--model",
                "haiku",
                "--permission-mode",
                "plan",
                "--tools",
                "Read,Grep,Glob",
                "--add-dir",
                d,
                "--settings",
                r"C:\datos\hooks\t-1.json",
                "--setting-sources",
                "user",
                "--strict-mcp-config",
                "--restricted",
                "--append-system-prompt",
                "Tu rol en este equipo: seguridad",
                "--"
            ]
        );
    }

    #[test]
    fn auditor_prompt_fijo_con_la_ruta_del_diff() {
        let t = TempDir::new();
        let m = member(Kind::Audita, Model::Sonnet, "");
        let p = strs(&build_audit_args(&m, cfg(), t.path()).unwrap())
            .pop()
            .unwrap();
        let diff = t.path().join("cambios.diff");
        assert!(p.contains(diff.to_str().unwrap()));
        assert!(p.contains("solo lectura"));
        assert!(p.contains("```json"));
        assert!(p.contains(
            r#"{"observaciones":[{"archivo":"ruta/relativa","linea":12,"severidad":"alta|media|baja","texto":"..."}]}"#
        ));
        // Con otra carpeta cambia solo la ruta.
        let t2 = TempDir::new();
        let p2 = strs(&build_audit_args(&m, cfg(), t2.path()).unwrap())
            .pop()
            .unwrap();
        let norm = |p: &str, t: &Path| p.replace(t.join("cambios.diff").to_str().unwrap(), "X");
        assert_eq!(norm(&p, t.path()), norm(&p2, t2.path()));
    }

    #[test]
    fn auditor_rechaza_desarrolla_rol_y_carpeta_invalida() {
        let t = TempDir::new();
        let dev = member(Kind::Desarrolla, Model::Sonnet, "");
        assert_eq!(
            build_audit_args(&dev, cfg(), t.path()),
            Err(CommandError::NotAuditor)
        );
        let mal_rol = member(Kind::Audita, Model::Sonnet, "a\u{E0041}");
        assert_eq!(
            build_audit_args(&mal_rol, cfg(), t.path()),
            Err(CommandError::InvalidRole)
        );
        let aud = member(Kind::Audita, Model::Sonnet, "");
        let con_punto_punto = t.path().join("..").join("x");
        let inexistente = t.path().join("no-existe");
        let archivo = t.path().join("f.txt");
        std::fs::write(&archivo, b"").unwrap();
        let salto = PathBuf::from(format!("{}\nx", t.path().display()));
        for d in [
            Path::new("relativa"),
            Path::new(r"\srv\x"),
            Path::new(r"\foo"),
            Path::new(""),
            &con_punto_punto,
            &inexistente,
            &archivo,
            &salto,
        ] {
            assert_eq!(
                build_audit_args(&aud, cfg(), d),
                Err(CommandError::InvalidDiffDir),
                "{d:?}"
            );
        }
    }

    #[test]
    fn orden_y_rol() {
        let a = strs(
            &build_args(
                &member(Kind::Desarrolla, Model::Opus, "documenta"),
                "x-1",
                cfg(),
                "hacé",
            )
            .unwrap(),
        );
        assert_eq!(
            a,
            [
                "--worktree",
                "x-1",
                "--model",
                "opus",
                "--permission-mode",
                "default",
                "--settings",
                r"C:\datos\hooks\t-1.json",
                "--append-system-prompt",
                "Tu rol en este equipo: documenta",
                "--",
                "hacé"
            ]
        );
    }

    #[test]
    fn prompt_peligroso_queda_como_un_solo_argumento_despues_de_separador() {
        let m = member(Kind::Desarrolla, Model::Sonnet, "");
        for p in [
            "--dangerously-skip-permissions",
            "-x --model opus",
            "a & b | %PATH%",
        ] {
            let a = strs(&build_args(&m, "s", cfg(), p).unwrap());
            assert_eq!(a[a.len() - 2], "--");
            assert_eq!(a[a.len() - 1], p);
            assert_eq!(a.iter().filter(|x| *x == p).count(), 1);
        }
    }

    #[test]
    fn rol_con_etiqueta_o_slug_malo_se_rechaza() {
        let bad = member(Kind::Desarrolla, Model::Sonnet, "a\u{E0041}");
        assert_eq!(
            build_args(&bad, "s", cfg(), "p"),
            Err(CommandError::InvalidRole)
        );
        let ok = member(Kind::Desarrolla, Model::Sonnet, "");
        for s in ["", "A", "a--b", "-a", "a-", "a b", "../x", &"a".repeat(41)] {
            assert_eq!(
                build_args(&ok, s, cfg(), "p"),
                Err(CommandError::InvalidSlug),
                "{s}"
            );
        }
    }

    #[test]
    fn prompt_limites() {
        assert_eq!(validate_prompt("   \n\t "), Err(CommandError::PromptEmpty));
        assert_eq!(
            validate_prompt(&"a".repeat(8001)),
            Err(CommandError::PromptTooLong)
        );
        assert_eq!(validate_prompt("a\0b"), Err(CommandError::PromptNul));
        assert!(validate_prompt(&"ñ".repeat(8000)).is_ok());
        assert_eq!(
            validate_prompt("  uno\ndos\ttres \n").unwrap(),
            "uno\ndos\ttres"
        );
    }

    #[test]
    fn slug_casos() {
        assert_eq!(
            slug_from_prompt("Arreglá el login ñandú!"),
            "arregla-el-login-nandu"
        );
        assert_eq!(slug_from_prompt("🚀 !!! ???"), "tarea");
        assert_eq!(slug_from_prompt(""), "tarea");
        assert_eq!(slug_from_prompt("a b c d e f g h"), "a-b-c-d-e-f");
        let largo = slug_from_prompt(&format!("{} {}", "a".repeat(39), "bbb"));
        assert_eq!(largo, "a".repeat(39));
        assert!(slug_from_prompt(&"x".repeat(500)).len() <= 40);
        assert!(is_valid_slug(&slug_from_prompt("ÁÉÍÓÚ Ü ç --- 123")));
    }

    #[test]
    fn slug_unico() {
        let tomados = ["a", "a-2"];
        assert_eq!(unique_slug("b", |s| tomados.contains(&s)).unwrap(), "b");
        assert_eq!(unique_slug("a", |s| tomados.contains(&s)).unwrap(), "a-3");
        let base = "a".repeat(40);
        let r = unique_slug(&base, |s| s == base).unwrap();
        assert_eq!(r, format!("{}-2", "a".repeat(38)));
        assert!(is_valid_slug(&r));
        // El recorte no deja un guión antes del sufijo.
        let base = format!("{}-b", "a".repeat(37));
        let r = unique_slug(&base, |s| s == base).unwrap();
        assert!(is_valid_slug(&r) && r.len() <= 40, "{r}");
        assert_eq!(unique_slug("a", |_| true), None);
        // Bases inválidas: no ASCII, demasiado larga o reservada.
        assert_eq!(unique_slug("ñandú", |_| false), None);
        assert_eq!(unique_slug(&"a".repeat(41), |_| false), None);
        assert_eq!(unique_slug("nul", |_| false), None);
    }

    #[test]
    fn nombres_reservados_de_windows() {
        for p in ["nul", "Con!", "AUX", "com1", "LPT9", "prn"] {
            let s = slug_from_prompt(p);
            assert!(is_valid_slug(&s), "{s}");
            assert!(s.ends_with("-tarea"), "{s}");
        }
        assert_eq!(slug_from_prompt("nul"), "nul-tarea");
        for r in ["con", "prn", "aux", "nul", "com1", "com9", "lpt1", "lpt9"] {
            assert!(!is_valid_slug(r), "{r}");
        }
        assert!(is_valid_slug("con-2"));
        assert!(!is_valid_slug("com0"));
        assert!(is_valid_slug("com10"));
        assert!(is_valid_slug("console"));
        let m = member(Kind::Desarrolla, Model::Sonnet, "");
        assert_eq!(
            build_args(&m, "nul", cfg(), "p"),
            Err(CommandError::InvalidSlug)
        );
    }

    #[test]
    fn is_reserved_cubre_cero_superindices_y_conin_sin_mayusculas() {
        for r in [
            "COM0", "lpt0", "COM¹", "com²", "Com³", "LPT¹", "lpt²", "LPT³", "CONIN$", "conout$",
            "CON", "Nul", "com1", "LPT9",
        ] {
            assert!(is_reserved(r), "{r}");
        }
        for r in [
            "com", "com10", "comx", "console", "conin", "conin$x", "lpt", "com¹¹", "com⁴", "",
        ] {
            assert!(!is_reserved(r), "{r}");
        }
        // Los slugs reservados se vuelven válidos con sufijo; el resto de los slugs no cambia.
        assert!(!is_valid_slug("com0") && !is_valid_slug("lpt0"));
        assert_eq!(slug_from_prompt("com0"), "com0-tarea");
        assert!(is_valid_slug("com0-2") && is_valid_slug("comunicar"));
    }

    #[test]
    fn prompt_rechaza_caracteres_de_etiqueta_pero_no_zwj() {
        assert_eq!(
            validate_prompt("hola\u{E0041}"),
            Err(CommandError::PromptHidden)
        );
        assert_eq!(
            validate_prompt("\u{E0000}x"),
            Err(CommandError::PromptHidden)
        );
        assert_eq!(
            validate_prompt("x\u{E007F}"),
            Err(CommandError::PromptHidden)
        );
        // ZWJ de un emoji compuesto sigue permitido.
        assert!(validate_prompt("👨\u{200D}💻").is_ok());
        assert!(validate_prompt("x\u{E0080}").is_ok());
    }

    #[test]
    fn usable_path_dir_casos() {
        assert!(usable_path_dir(Path::new(r"C:\x")));
        assert!(usable_path_dir(Path::new(r"C:\Users\a b")));
        for p in ["relativo", r"C:foo", r"\foo", r"\\srv\x", r"\\?\UNC\srv\x"] {
            assert!(!usable_path_dir(Path::new(p)), "{p}");
        }
    }

    fn touch(dir: &std::path::Path, name: &str) {
        std::fs::write(dir.join(name), b"").unwrap();
    }

    #[test]
    fn claude_exe_solo_exe() {
        let t = TempDir::new();
        let (d1, d2) = (t.path().join("uno"), t.path().join("dos"));
        std::fs::create_dir_all(&d1).unwrap();
        std::fs::create_dir_all(&d2).unwrap();
        touch(&d1, "claude.cmd");
        touch(&d1, "claude");
        touch(&d1, "claude.ps1");
        let solo_cmd = std::env::join_paths([&d1]).unwrap();
        assert_eq!(
            find_claude_exe(Some(&solo_cmd)),
            Err(CommandError::ClaudeNotFound)
        );
        touch(&d2, "CLAUDE.EXE");
        let ambos = std::env::join_paths([&d1, &d2]).unwrap();
        let r = find_claude_exe(Some(&ambos)).unwrap();
        assert!(r.starts_with(&d2));
        assert!(r.file_name().unwrap().eq_ignore_ascii_case("claude.exe"));
        assert_eq!(find_claude_exe(None), Err(CommandError::ClaudeNotFound));
    }

    #[test]
    fn claude_exe_ignora_directorios_relativos_y_carpetas() {
        let t = TempDir::new();
        // Una carpeta llamada claude.exe no cuenta.
        std::fs::create_dir_all(t.path().join("claude.exe")).unwrap();
        let rel = std::env::join_paths([std::path::Path::new("relativo"), t.path()]).unwrap();
        assert_eq!(
            find_claude_exe(Some(&rel)),
            Err(CommandError::ClaudeNotFound)
        );
    }
}
