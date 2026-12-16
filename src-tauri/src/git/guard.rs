//! Frenos antes de escribir: programas que la config local de git ejecutaría
//! (`git_programs`) y cambios bajo `.claude/` (`claude_dir`). Solo leen y avisan; nunca
//! tocan el repo ni `.claude/`.

use super::changes::{ChangesError, fields, git_out, utf8};
use crate::projects::{git_command, run};
use std::collections::BTreeSet;
use std::path::Path;

/// Tope de rutas que lleva `claude_dir` (el resto se omite; Danilo ve la lista completa
/// en los cambios).
const MAX_CLAUDE_PATHS: usize = 20;

/// ¿Esta clave de config hace que git ejecute un programa? `key` viene de
/// `git config --name-only`: sección y variable en minúscula, el medio (subsección) tal
/// cual. Se compara sin mayúsculas en sección y variable. Sin leer valores. Además de la
/// lista básica: `gpg.<fmt>.defaultKeyCommand` (la firma por ssh corre ese programa en
/// `commit` para obtener la clave).
fn is_program_key(key: &str) -> bool {
    let Some((section, rest)) = key.split_once('.') else {
        return false;
    };
    let section = section.to_ascii_lowercase();
    let (sub, var) = match rest.rsplit_once('.') {
        Some((sub, var)) => (Some(sub), var.to_ascii_lowercase()),
        None => (None, rest.to_ascii_lowercase()),
    };
    matches!(
        (section.as_str(), sub, var.as_str()),
        ("filter", Some(_), "clean" | "smudge" | "process")
            | ("merge", Some(_), "driver")
            | ("gpg", None, "program")
            | ("gpg", Some(_), "program" | "defaultkeycommand")
            | (
                "core",
                None,
                "fsmonitor" | "sshcommand" | "askpass" | "editor" | "pager"
            )
            | ("sequence", None, "editor")
            | ("diff", None, "external")
            | ("diff", Some(_), "textconv" | "command")
            | ("credential", None, "helper")
            | ("credential", Some(_), "helper")
            | ("include", None, "path")
            | ("includeif", Some(_), "path")
            // git-lfs lee de la config local: extensiones por archivo (`lfs.extension.<n>.clean|smudge`),
            // agentes de transferencia (`lfs.customtransfer.<n>.path`, `lfs.standalonetransferagent`).
            | ("lfs", Some(_), "clean" | "smudge" | "path")
            | ("lfs", None, "standalonetransferagent")
            // Con `submodule.recurse`, merge y restore entran a submódulos con su propia config
            // (`.git/modules/<n>/config`), que no se revisa; `core.worktree` redirige el árbol.
            | ("submodule", None, "recurse")
            | ("core", None, "worktree")
    )
}

/// Nombres de todas las claves de un ámbito de config (`--local` o `--worktree`),
/// sin valores. Salida 1 = ninguna clave.
fn config_keys(dir: &Path, scope: &str) -> Result<Vec<String>, ChangesError> {
    let out = run(git_command(dir).arg("config").args([
        scope,
        "--null",
        "--name-only",
        "--get-regexp",
        ".",
    ]))?;
    match out.status.code() {
        Some(0) => {}
        Some(1) => return Ok(Vec::new()),
        _ => return Err(ChangesError::GitError),
    }
    fields(&out.stdout)
        .into_iter()
        .map(|k| utf8(k).map(str::to_string).ok_or(ChangesError::GitError))
        .collect()
}

/// `extensions.worktreeConfig` activo: el worktree tiene su propia config.
fn has_worktree_config(dir: &Path) -> Result<bool, ChangesError> {
    let out = run(git_command(dir).args([
        "config",
        "--local",
        "--type=bool",
        "--get",
        "extensions.worktreeConfig",
    ]))?;
    match out.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&out.stdout).trim() == "true"),
        Some(1) => Ok(false),
        _ => Err(ChangesError::GitError),
    }
}

/// Claves de la config LOCAL de cada directorio que ejecutan programas; si hay alguna,
/// `git_programs` con los nombres (ordenados, sin repetir, sin valores). La config global
/// y la del sistema no se miran: ahí viven LFS y la firma de Danilo. Con `--local` git no
/// sigue `include.path`, por eso esas claves también cuentan: podrían traer cualquier cosa.
pub(super) fn check_programs(dirs: &[&Path]) -> Result<(), ChangesError> {
    let mut keys = BTreeSet::new();
    for dir in dirs {
        let mut all = config_keys(dir, "--local")?;
        if has_worktree_config(dir)? {
            all.extend(config_keys(dir, "--worktree")?);
        }
        keys.extend(all.into_iter().filter(|k| is_program_key(k)));
    }
    if keys.is_empty() {
        Ok(())
    } else {
        Err(ChangesError::GitPrograms {
            keys: keys.into_iter().collect(),
        })
    }
}

/// ¿Primer componente de una ruta que apunta a `.claude`? Sin distinguir mayúsculas, o el
/// nombre corto 8.3 de Windows (`CLAUDE~1`). Aparte, `valid_rel` ya frena esos nombres
/// con `links` en `check_components` (esa es la barrera principal: rechaza `~` + dígito).
/// Reconocer el 8.3 aquí es una segunda barrera PARCIAL: Windows genera nombres con hash
/// (`CL3F2A~1`) cuando hay nombres parecidos, y esos no se reconocen.
fn is_claude_component(c: &str) -> bool {
    let lower = c.to_ascii_lowercase();
    lower == ".claude"
        || lower
            .strip_prefix("claude~")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Rutas cuyo primer componente es `.claude` (ver `is_claude_component`): ordenadas, sin
/// repetir y con tope.
fn claude_paths<'a>(paths: impl Iterator<Item = &'a str>) -> Vec<String> {
    let set: BTreeSet<&str> = paths
        .filter(|p| p.split('/').next().is_some_and(is_claude_component))
        .collect();
    set.into_iter()
        .take(MAX_CLAUDE_PATHS)
        .map(str::to_string)
        .collect()
}

/// Frena con `claude_dir` si algo de lo que entraría al merge está bajo `.claude/`: lo
/// pendiente del worktree y lo que el agente ya commiteó respecto de la base. La app
/// nunca toca `.claude/`: Danilo lo resuelve a mano o descarta la tarea.
pub(super) fn check_claude_dir(
    wt: &Path,
    base: &str,
    pending: &[String],
) -> Result<(), ChangesError> {
    let out = git_out(
        wt,
        &[
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            base,
            "HEAD",
            "--",
        ],
    )?;
    let committed = fields(&out)
        .into_iter()
        .map(|p| utf8(p).ok_or(ChangesError::GitError))
        .collect::<Result<Vec<&str>, _>>()?;
    let todas = committed
        .into_iter()
        .chain(pending.iter().map(String::as_str));
    let paths = claude_paths(todas);
    if paths.is_empty() {
        Ok(())
    } else {
        Err(ChangesError::ClaudeDir { paths })
    }
}

#[cfg(test)]
mod tests {
    use super::super::actions::{Applied, apply_task, discard_worktree, reject_file};
    use super::super::changes::tests::{commit_all, g, put, setup};
    use super::super::changes::{locate, locate_dir};
    use super::*;
    use crate::projects::testutil::TempDir;
    use std::path::PathBuf;

    fn nadie(_: &Path) -> bool {
        false
    }

    fn salida(d: &Path, args: &[&str]) -> String {
        String::from_utf8(git_out(d, args).unwrap()).unwrap()
    }

    /// Repo con identidad y un worktree con un commit y un archivo sin commitear.
    fn con_pendiente(t: &TempDir) -> (PathBuf, PathBuf) {
        let (r, wt) = setup(t);
        g(&r, &["config", "user.name", "t"]);
        g(&r, &["config", "user.email", "t@t"]);
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "trabajo");
        put(&wt, "extra.txt", b"e\n");
        (r, wt)
    }

    fn ap(t: &TempDir, r: &Path) -> Result<Applied, ChangesError> {
        let hooks = t.path().join("hooks-vacios");
        let rama = crate::git::changes::current_branch(r).unwrap().unwrap();
        apply_task(&nadie, &hooks, r.to_str().unwrap(), "tarea", &rama)
    }

    /// Estado observable de la raíz y del worktree: nada de esto debe cambiar.
    fn estado(r: &Path, wt: &Path) -> Vec<String> {
        let mut v = Vec::new();
        for d in [r, wt] {
            v.push(salida(d, &["rev-parse", "HEAD"]));
            v.push(salida(d, &["ls-files", "-s"]));
            v.push(salida(d, &["status", "--porcelain", "-uall"]));
        }
        v
    }

    #[test]
    fn claves_que_ejecutan_programas() {
        for k in [
            "filter.lfs.smudge",
            "filter.lfs.clean",
            "filter.lfs.process",
            "merge.x.driver",
            "gpg.program",
            "gpg.ssh.program",
            "gpg.ssh.defaultkeycommand",
            "core.fsmonitor",
            "core.sshcommand",
            "core.askpass",
            "core.editor",
            "core.pager",
            "sequence.editor",
            "diff.external",
            "diff.ps.textconv",
            "diff.ps.command",
            "credential.helper",
            "credential.https://x.com.helper",
            "include.path",
            "includeif.gitdir:/a.b/.path",
            "FILTER.X.SMUDGE",
            "filter.MiXed.clean",
            "lfs.extension.x.clean",
            "lfs.extension.x.smudge",
            "lfs.customtransfer.t.path",
            "lfs.standalonetransferagent",
            "submodule.recurse",
            "core.worktree",
        ] {
            assert!(is_program_key(k), "{k}");
        }
        for k in [
            "user.name",
            "core.autocrlf",
            "filter.lfs.required",
            "merge.x.name",
            "gpg.format",
            "include.pathx",
            "filter.smudge",
            "core.hookspath",
            "lfs.url",
            "lfs.extension.x.priority",
            "submodule.sub.url",
            "sinpunto",
        ] {
            assert!(!is_program_key(k), "{k}");
        }
    }

    #[test]
    fn json_de_los_errores() {
        let e = ChangesError::GitPrograms {
            keys: vec!["filter.a.smudge".into()],
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            serde_json::json!({"kind": "git_programs", "keys": ["filter.a.smudge"]})
        );
        let e = ChangesError::ClaudeDir {
            paths: vec![".claude/x".into()],
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            serde_json::json!({"kind": "claude_dir", "paths": [".claude/x"]})
        );
    }

    #[test]
    fn rutas_bajo_claude_solo_por_el_primer_componente() {
        let todas = [
            ".claude/b",
            ".Claude/a",
            ".claude/b",
            "claude/x",
            "x/.claude/y",
            ".claudex/z",
            ".claude",
            "CLAUDE~1/y",
            "claude~12/z",
            "claude~/w",
            "claude~a/w",
        ];
        assert_eq!(
            claude_paths(todas.into_iter()),
            [
                ".Claude/a",
                ".claude",
                ".claude/b",
                "CLAUDE~1/y",
                "claude~12/z"
            ]
        );
        let muchas: Vec<String> = (0..30).map(|i| format!(".claude/f{i:02}")).collect();
        let n = claude_paths(muchas.iter().map(String::as_str)).len();
        assert_eq!(n, MAX_CLAUDE_PATHS);
    }

    #[test]
    fn cada_clave_representativa_frena_apply_sin_tocar_nada() {
        for (clave, valor, esperada) in [
            ("filter.lfs.smudge", "cat", "filter.lfs.smudge"),
            ("merge.mio.driver", "true", "merge.mio.driver"),
            ("gpg.program", "no-existe", "gpg.program"),
            ("include.path", "../x.cfg", "include.path"),
            ("filter.MiXed.clean", "cat", "filter.MiXed.clean"),
            ("Core.SshCommand", "ssh", "core.sshcommand"),
            ("lfs.extension.x.clean", "prog", "lfs.extension.x.clean"),
            (
                "lfs.customtransfer.t.path",
                "prog",
                "lfs.customtransfer.t.path",
            ),
            (
                "lfs.standalonetransferagent",
                "t",
                "lfs.standalonetransferagent",
            ),
            ("submodule.recurse", "true", "submodule.recurse"),
        ] {
            let t = TempDir::new();
            let (r, wt) = con_pendiente(&t);
            g(&r, &["config", clave, valor]);
            let antes = estado(&r, &wt);
            let keys = vec![esperada.to_string()];
            assert_eq!(
                ap(&t, &r),
                Err(ChangesError::GitPrograms { keys }),
                "{clave}"
            );
            assert_eq!(antes, estado(&r, &wt), "{clave}");
            assert!(wt.join("extra.txt").exists());
        }
    }

    #[test]
    fn la_lista_va_ordenada_sin_repetir_y_sin_valores() {
        let t = TempDir::new();
        let (r, _wt) = con_pendiente(&t);
        g(&r, &["config", "merge.zeta.driver", "valor-secreto"]);
        g(&r, &["config", "filter.alfa.clean", "valor-secreto"]);
        g(&r, &["config", "--add", "filter.alfa.clean", "otro"]);
        let e = ap(&t, &r).unwrap_err();
        let keys = vec!["filter.alfa.clean".into(), "merge.zeta.driver".into()];
        assert_eq!(e, ChangesError::GitPrograms { keys });
        assert!(!serde_json::to_string(&e).unwrap().contains("secreto"));
    }

    #[test]
    fn la_config_del_worktree_tambien_cuenta() {
        let t = TempDir::new();
        let (r, wt) = con_pendiente(&t);
        g(&r, &["config", "extensions.worktreeConfig", "true"]);
        g(&wt, &["config", "--worktree", "core.editor", "true"]);
        let antes = estado(&r, &wt);
        let keys = vec!["core.editor".to_string()];
        assert_eq!(ap(&t, &r), Err(ChangesError::GitPrograms { keys }));
        assert_eq!(antes, estado(&r, &wt));
    }

    #[test]
    fn config_local_limpia_no_frena_y_la_global_no_se_mira() {
        // Los tests no pueden simular la global: `git_command` borra todas las `GIT_*`
        // (incluida `GIT_CONFIG_GLOBAL`). Lo que garantiza que no se mira es `--local`.
        let t = TempDir::new();
        let (r, wt) = con_pendiente(&t);
        g(&r, &["config", "core.autocrlf", "false"]);
        assert_eq!(check_programs(&[&r, &wt]), Ok(()));
        assert!(ap(&t, &r).is_ok());
    }

    #[test]
    fn listar_y_leer_versiones_con_un_filtro_local_frenan() {
        // `changes_list` y `changes_file` pasan por `locate`: el `diff` contra el árbol de
        // trabajo ejecutaría `clean`/`process`.
        let t = TempDir::new();
        let (r, _wt) = con_pendiente(&t);
        let p = r.to_str().unwrap();
        assert!(locate(p, "tarea").is_ok());
        g(&r, &["config", "filter.lfs.clean", "cat"]);
        let keys = vec!["filter.lfs.clean".to_string()];
        assert_eq!(
            locate(p, "tarea").err(),
            Some(ChangesError::GitPrograms { keys })
        );
        // Descartar usa `locate_dir`: no se bloquea.
        assert!(locate_dir(p, "tarea").is_ok());
    }

    #[test]
    fn rechazar_con_un_filtro_local_frena_y_no_restaura() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mod.txt", b"cambiado\n");
        g(&r, &["config", "filter.lfs.smudge", "cat"]);
        let hooks = t.path().join("hooks-vacios");
        let res = reject_file(&nadie, &hooks, r.to_str().unwrap(), "tarea", "mod.txt");
        let keys = vec!["filter.lfs.smudge".to_string()];
        assert_eq!(res, Err(ChangesError::GitPrograms { keys }));
        let s = std::fs::read_to_string(wt.join("mod.txt")).unwrap();
        assert_eq!(s.replace("\r\n", "\n"), "cambiado\n");
    }

    #[test]
    fn descartar_con_un_filtro_local_sigue_andando() {
        let t = TempDir::new();
        let (r, wt) = con_pendiente(&t);
        g(&r, &["config", "filter.lfs.smudge", "cat"]);
        g(&r, &["config", "merge.mio.driver", "true"]);
        let hooks = t.path().join("hooks-vacios");
        let known = |_: &Path, _: &str| true;
        let res = discard_worktree(&nadie, &known, &hooks, r.to_str().unwrap(), "tarea");
        assert_eq!(res, Ok(()));
        assert!(!wt.exists());
        let ramas = salida(&r, &["branch", "--format=%(refname:short)"]);
        assert!(!ramas.contains("worktree-tarea"));
    }

    fn claude_dir(res: Result<Applied, ChangesError>, p: &[&str]) {
        let paths = p.iter().map(|s| s.to_string()).collect();
        assert_eq!(res, Err(ChangesError::ClaudeDir { paths }));
    }

    #[test]
    fn archivo_sin_seguimiento_bajo_claude_frena_sin_commitear() {
        let t = TempDir::new();
        let (r, wt) = con_pendiente(&t);
        put(&wt, ".claude/otro.json", b"{}\n");
        let antes = estado(&r, &wt);
        claude_dir(ap(&t, &r), &[".claude/otro.json"]);
        assert_eq!(antes, estado(&r, &wt));
        assert!(wt.join(".claude/otro.json").exists());
    }

    #[test]
    fn archivo_ya_commiteado_bajo_claude_frena() {
        let t = TempDir::new();
        let (r, wt) = con_pendiente(&t);
        put(&wt, ".claude/x", b"x\n");
        g(&wt, &["add", "-f", ".claude/x"]);
        g(&wt, &["commit", "-q", "-m", "claude"]);
        let antes = estado(&r, &wt);
        claude_dir(ap(&t, &r), &[".claude/x"]);
        assert_eq!(antes, estado(&r, &wt));
    }

    #[test]
    fn claude_con_otras_mayusculas_frena() {
        let t = TempDir::new();
        let (r, wt) = con_pendiente(&t);
        put(&wt, ".Claude/x", b"x\n");
        claude_dir(ap(&t, &r), &[".Claude/x"]);
    }

    #[test]
    fn claude_sin_punto_o_anidado_no_frena() {
        let t = TempDir::new();
        let (r, wt) = con_pendiente(&t);
        put(&wt, "claude/x", b"x\n");
        put(&wt, "x/.claude/y", b"y\n");
        assert!(ap(&t, &r).is_ok());
        assert!(r.join("claude/x").exists() && r.join("x/.claude/y").exists());
    }
}
