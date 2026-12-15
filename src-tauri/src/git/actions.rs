//! Acciones sobre el worktree de una tarea. Hoy solo rechazar un archivo: dejarlo
//! igual que en la base. Solo toca el worktree de la tarea (su carpeta y su índice),
//! nunca la raíz del proyecto, `main` ni los refs. Sin contenido en logs ni errores.

use super::changes::{ChangesError, Located, fields, gather, git_out, is_sha, locate, utf8};
use super::versions::valid_rel;
use crate::hooks::HooksState;
use crate::projects::{canonical, data_dir, git_command, run, same_path};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tauri::{AppHandle, State};

/// Carpeta vacía y absoluta para `core.hooksPath`: un repo puede tener hooks que
/// serían código ajeno. Se crea si falta y tiene que estar vacía (mismo patrón que
/// `project_init`).
fn check_empty_hooks(dir: &Path) -> Result<(), ChangesError> {
    if !dir.is_absolute() || std::fs::create_dir_all(dir).is_err() {
        return Err(ChangesError::GitError);
    }
    let vacia = std::fs::read_dir(dir).is_ok_and(|mut it| it.next().is_none());
    if vacia {
        Ok(())
    } else {
        Err(ChangesError::GitError)
    }
}

/// Comando de escritura: mismo `git_command` que las lecturas (sin `GIT_*` heredadas,
/// `fsmonitor` apagado), sin hooks, sin red y con rutas literales (`[`, `*` y `?` de
/// un nombre de archivo no son comodines).
fn write_git(wt: &Path, hooks: &Path, args: &[&str]) -> Result<(), ChangesError> {
    let hooks = hooks.to_str().ok_or(ChangesError::GitError)?;
    let out = run(git_command(wt)
        .env("GIT_NO_LAZY_FETCH", "1")
        .arg("--no-optional-locks")
        .arg("-c")
        .arg(format!("core.hooksPath={hooks}"))
        .arg("--literal-pathspecs")
        .args(args)
        .stdin(Stdio::null()))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(ChangesError::GitError)
    }
}

/// ¿Está `file` en la base? Solo un blob común (`100644`/`100755`) se restaura;
/// un enlace o submódulo en la base no se toca (`file`). Una carpeta cuenta como
/// ausente.
fn in_base(loc: &Located, file: &str) -> Result<bool, ChangesError> {
    let out = git_out(&loc.worktree, &["ls-tree", "-z", &loc.base, "--", file])?;
    let entry = fields(&out)
        .into_iter()
        .filter_map(utf8)
        .filter_map(|e| e.split_once('\t'))
        .find(|(_, p)| *p == file);
    let Some((meta, _)) = entry else {
        return Ok(false);
    };
    let parts: Vec<&str> = meta.split(' ').collect();
    match parts[..] {
        [_, "tree", _] => Ok(false),
        ["100644" | "100755", "blob", sha] if is_sha(sha) => Ok(true),
        _ => Err(ChangesError::File),
    }
}

/// Ruta en disco de `file`, verificada: el ancestro existente más cercano,
/// canonicalizado, tiene que ser exactamente el que corresponde dentro del worktree
/// (una junction intermedia lo llevaría afuera o a otra carpeta), y si el archivo
/// existe tiene que ser un archivo común (ni enlace ni carpeta) con esa misma ruta.
fn safe_path(worktree: &Path, file: &str) -> Result<PathBuf, ChangesError> {
    let mut full = worktree.to_path_buf();
    full.extend(file.split('/'));
    let mut dir = full.parent().ok_or(ChangesError::File)?;
    while std::fs::symlink_metadata(dir).is_err() {
        dir = dir.parent().ok_or(ChangesError::File)?;
        if !dir.starts_with(worktree) {
            return Err(ChangesError::File);
        }
    }
    // Tiene que ser una carpeta: un archivo `dir` donde la base tiene `dir/x.txt` no.
    let es_carpeta = std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir());
    if !es_carpeta
        || !dir.starts_with(worktree)
        || !canonical(dir).is_ok_and(|c| same_path(&c, dir))
    {
        return Err(ChangesError::File);
    }
    match std::fs::symlink_metadata(&full) {
        Ok(m) if m.is_file() && canonical(&full).is_ok_and(|c| same_path(&c, &full)) => {}
        Ok(_) => return Err(ChangesError::File),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(ChangesError::File),
    }
    Ok(full)
}

/// Deja `file` igual que en la base. Orden: forma de la ruta, proyecto/slug/worktree,
/// tarea terminada, lista blanca (una de las rutas de `gather`, como `changes_file`).
/// En la base: `restore --source=<base> --staged --worktree`. No está: se saca del
/// índice y se borra del disco. `busy` dice si el worktree tiene una tarea viva.
fn reject_file(
    busy: &dyn Fn(&Path) -> bool,
    hooks: &Path,
    path: &str,
    slug: &str,
    file: &str,
) -> Result<(), ChangesError> {
    if !valid_rel(file) {
        return Err(ChangesError::File);
    }
    let loc = locate(path, slug)?;
    if busy(&loc.worktree) {
        return Err(ChangesError::Busy);
    }
    if !gather(&loc)?.contains_key(file) {
        return Err(ChangesError::File);
    }
    let existe = in_base(&loc, file)?;
    let full = safe_path(&loc.worktree, file)?;
    check_empty_hooks(hooks)?;
    if existe {
        let source = format!("--source={}", loc.base);
        return write_git(
            &loc.worktree,
            hooks,
            &["restore", &source, "--staged", "--worktree", "--", file],
        );
    }
    write_git(
        &loc.worktree,
        hooks,
        &["rm", "-q", "-f", "--cached", "--ignore-unmatch", "--", file],
    )?;
    // Ya salió del índice: si borrar falla (p. ej. solo lectura) queda a medias, pero el
    // archivo sigue en la lista como sin seguimiento y reintentar lo completa.
    match std::fs::remove_file(&full) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(ChangesError::GitError),
    }
}

/// Rechaza un archivo de la tarea: vuelve a la base. Sin confirmación (se puede
/// volver a pedir el cambio al agente). Solo con la tarea terminada.
#[tauri::command]
pub async fn changes_reject(
    app: AppHandle,
    hooks: State<'_, HooksState>,
    path: String,
    slug: String,
    file: String,
) -> Result<(), ChangesError> {
    let hooks_dir = data_dir(&app)?.join("empty-hooks");
    let live = hooks.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let busy = |dir: &Path| live.as_ref().is_some_and(|h| h.worktree_busy(dir));
        reject_file(&busy, &hooks_dir, &path, &slug, &file)
    })
    .await
    .map_err(|_| ChangesError::GitError)?
}

#[cfg(test)]
mod tests {
    use super::super::changes::tests::{commit_all, g, put, setup, setup_with};
    use super::*;
    use crate::projects::testutil::TempDir;

    fn nadie(_: &Path) -> bool {
        false
    }

    fn rej(t: &TempDir, r: &Path, file: &str) -> Result<(), ChangesError> {
        let hooks = t.path().join("hooks-vacios");
        reject_file(&nadie, &hooks, r.to_str().unwrap(), "tarea", file)
    }

    fn listados(r: &Path) -> Vec<String> {
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        gather(&loc).unwrap().into_keys().collect()
    }

    fn leer(p: &Path) -> String {
        // Con `core.autocrlf` del usuario, `restore` escribe CRLF: se compara sin eso.
        std::fs::read_to_string(p).unwrap().replace("\r\n", "\n")
    }

    fn salida(dir: &Path, args: &[&str]) -> String {
        String::from_utf8(git_out(dir, args).unwrap()).unwrap()
    }

    #[test]
    fn modificado_vuelve_a_la_base_tambien_en_el_indice() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mod.txt", b"1\nDOS\n3\n");
        g(&wt, &["add", "mod.txt"]);
        put(&wt, "mod.txt", b"otra vez\n"); // staged y además modificado después
        put(&wt, "a.txt", b"uno\nDOS\n");
        rej(&t, &r, "mod.txt").unwrap();
        assert_eq!(leer(&wt.join("mod.txt")), "1\n2\n3\n");
        assert_eq!(listados(&r), ["a.txt"]);
        assert_eq!(salida(&wt, &["diff", "--cached", "--name-only"]), "");
        assert_eq!(leer(&wt.join("a.txt")), "uno\nDOS\n"); // lo demás, intacto
    }

    #[test]
    fn modificado_y_commiteado_en_la_rama_vuelve_a_la_base() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mod.txt", b"cambio\n");
        commit_all(&wt, "cambio");
        rej(&t, &r, "mod.txt").unwrap();
        assert_eq!(leer(&wt.join("mod.txt")), "1\n2\n3\n");
        assert!(listados(&r).is_empty());
    }

    #[test]
    fn nuevo_sin_seguimiento_y_nuevo_en_el_indice_se_borran() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "suelto.txt", b"s\n");
        put(&wt, "sub/indexado.txt", b"i\n");
        g(&wt, &["add", "sub/indexado.txt"]);
        put(&wt, "sub/commiteado.txt", b"c\n");
        commit_all(&wt, "nuevo");
        for f in ["suelto.txt", "sub/indexado.txt", "sub/commiteado.txt"] {
            rej(&t, &r, f).unwrap();
            assert!(!wt.join(f).exists(), "{f}");
        }
        assert!(listados(&r).is_empty());
        assert_eq!(salida(&wt, &["ls-files"]), "a.txt\nborrar.txt\nmod.txt\n");
    }

    #[test]
    fn borrado_vuelve_incluso_en_una_carpeta_que_ya_no_existe() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, "dir/x.txt", b"base\n");
            commit_all(r, "dir");
        });
        std::fs::remove_file(wt.join("borrar.txt")).unwrap();
        std::fs::remove_dir_all(wt.join("dir")).unwrap();
        rej(&t, &r, "borrar.txt").unwrap();
        rej(&t, &r, "dir/x.txt").unwrap();
        assert_eq!(leer(&wt.join("borrar.txt")), "x\ny\n");
        assert_eq!(leer(&wt.join("dir/x.txt")), "base\n");
        assert!(listados(&r).is_empty());
    }

    #[test]
    fn fuera_de_la_lista_blanca_se_rechaza_sin_tocar_nada() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mod.txt", b"cambio\n");
        for f in ["a.txt", "no-existe.txt", "sub", ""] {
            assert_eq!(rej(&t, &r, f), Err(ChangesError::File), "{f}");
        }
        assert_eq!(leer(&wt.join("mod.txt")), "cambio\n");
        assert_eq!(leer(&wt.join("a.txt")), "uno\ndos\n");
    }

    #[test]
    fn rutas_con_punto_punto_absolutas_o_raras_se_rechazan() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mod.txt", b"cambio\n");
        put(&r, "a.txt", b"raiz cambiada\n");
        let abs = wt.join("mod.txt").to_string_lossy().into_owned();
        for f in [
            "../a.txt",
            "../../../a.txt",
            "sub/../mod.txt",
            "./mod.txt",
            "/mod.txt",
            r"C:\x.txt",
            "C:/x.txt",
            r"..\a.txt",
            "mod.txt/",
            "mod.txt.",
            "a\0b",
            &abs,
        ] {
            assert_eq!(rej(&t, &r, f), Err(ChangesError::File), "{f:?}");
        }
        assert_eq!(leer(&wt.join("mod.txt")), "cambio\n");
        assert_eq!(leer(&r.join("a.txt")), "raiz cambiada\n");
    }

    #[test]
    fn worktree_inexistente_o_slug_invalido() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        let hooks = t.path().join("h");
        let p = r.to_str().unwrap();
        let ir = |slug: &str| reject_file(&nadie, &hooks, p, slug, "mod.txt");
        assert_eq!(ir("otra"), Err(ChangesError::NoWorktree));
        assert_eq!(ir("../x"), Err(ChangesError::Slug));
        assert!(matches!(
            reject_file(&nadie, &hooks, "C:/no/existe/xyz", "tarea", "mod.txt"),
            Err(ChangesError::Project { .. })
        ));
    }

    #[test]
    fn con_la_tarea_viva_es_busy_y_no_toca_nada() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mod.txt", b"cambio\n");
        let hooks = t.path().join("h");
        let viva = |d: &Path| same_path(d, &wt);
        let res = reject_file(&viva, &hooks, r.to_str().unwrap(), "tarea", "mod.txt");
        assert_eq!(res, Err(ChangesError::Busy));
        assert_eq!(leer(&wt.join("mod.txt")), "cambio\n");
        // Terminada la tarea, sí.
        rej(&t, &r, "mod.txt").unwrap();
        assert_eq!(leer(&wt.join("mod.txt")), "1\n2\n3\n");
    }

    #[test]
    fn la_raiz_el_head_y_la_rama_principal_quedan_intactos() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mod.txt", b"cambio\n");
        put(&wt, "nuevo.txt", b"n\n");
        std::fs::remove_file(wt.join("borrar.txt")).unwrap();
        let estado = |r: &Path| {
            (
                salida(r, &["rev-parse", "HEAD", "worktree-tarea"]),
                salida(r, &["status", "--porcelain", "-uall"]),
                salida(r, &["ls-files", "-s"]),
                leer(&r.join("a.txt")),
                leer(&r.join("mod.txt")),
            )
        };
        let antes = estado(&r);
        for f in ["mod.txt", "nuevo.txt", "borrar.txt"] {
            rej(&t, &r, f).unwrap();
        }
        assert_eq!(antes, estado(&r));
    }

    #[test]
    fn los_nombres_se_toman_literales_no_como_comodines() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(
                r, "a1.txt", b"base
",
            );
            put(
                r,
                "a[1].txt",
                b"base corchetes
",
            );
            commit_all(r, "a1");
        });
        let indice = |f: &str| salida(&wt, &["ls-files", "-s", "--", f]);

        // `rm --cached`: `a[1].txt` como comodín sacaría `a1.txt` del índice.
        put(
            &wt,
            "a1.txt",
            b"cambiado
",
        );
        g(&wt, &["add", "a1.txt"]);
        put(
            &wt,
            "suelto[1].txt",
            b"s
",
        );
        put(
            &wt,
            "suelto1.txt",
            b"s1
",
        );
        g(&wt, &["add", "suelto1.txt"]);
        let antes = indice("a1.txt");
        rej(&t, &r, "suelto[1].txt").unwrap();
        assert!(!wt.join("suelto[1].txt").exists());
        assert_eq!(indice("suelto1.txt").lines().count(), 1); // sigue en el índice
        assert_eq!(indice("a1.txt"), antes);

        // `restore`: `a[1].txt` como comodín también restauraría `a1.txt`.
        put(
            &wt,
            "a[1].txt",
            b"cambiado corchetes
",
        );
        rej(&t, &r, "a[1].txt").unwrap();
        assert_eq!(
            leer(&wt.join("a[1].txt")),
            "base corchetes
"
        );
        assert_eq!(
            leer(&wt.join("a1.txt")),
            "cambiado
"
        ); // en disco
        assert_eq!(indice("a1.txt"), antes); // y en el índice
    }

    #[test]
    fn los_hooks_del_repo_no_se_ejecutan() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let marca = t.path().join("marca");
        let marca_ctl = t.path().join("marca-control");
        // `post-index-change` corre cuando una orden escribe el índice.
        let hook = |m: &Path| {
            format!(
                "#!/bin/sh\necho x > '{}'\n",
                m.to_string_lossy().replace('\\', "/")
            )
        };
        let hook_path = r.join(".git").join("hooks").join("post-index-change");
        std::fs::create_dir_all(hook_path.parent().unwrap()).unwrap();

        // Control: con el hook puesto y sin aislar, git SÍ lo ejecuta.
        std::fs::write(&hook_path, hook(&marca_ctl)).unwrap();
        put(&wt, "mod.txt", b"x\n");
        g(&wt, &["add", "mod.txt"]);
        assert!(
            marca_ctl.exists(),
            "el hook de control no corrió: test vacío"
        );

        std::fs::write(&hook_path, hook(&marca)).unwrap();
        put(&wt, "mod.txt", b"y\n");
        put(&wt, "nuevo.txt", b"n\n");
        g(&wt, &["add", "nuevo.txt"]);
        let _ = std::fs::remove_file(&marca);
        rej(&t, &r, "mod.txt").unwrap();
        rej(&t, &r, "nuevo.txt").unwrap();
        assert!(!marca.exists(), "se ejecutó un hook del repo");
        assert_eq!(leer(&wt.join("mod.txt")), "1\n2\n3\n");
    }

    #[test]
    fn la_carpeta_de_hooks_con_algo_adentro_o_relativa_se_rechaza() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mod.txt", b"cambio\n");
        let sucia = t.path().join("sucia");
        put(&sucia, "pre-commit", b"x");
        let p = r.to_str().unwrap();
        for h in [sucia.as_path(), Path::new("relativa")] {
            let res = reject_file(&nadie, h, p, "tarea", "mod.txt");
            assert_eq!(res, Err(ChangesError::GitError));
        }
        assert_eq!(leer(&wt.join("mod.txt")), "cambio\n");
    }

    #[test]
    fn enlace_o_submodulo_en_la_base_no_se_tocan() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            let tmp = r.parent().unwrap().join("blob.tmp");
            std::fs::write(&tmp, b"destino").unwrap();
            let out = git_out(r, &["hash-object", "-w", tmp.to_str().unwrap()]).unwrap();
            let blob = String::from_utf8(out).unwrap().trim().to_string();
            let commit = salida(r, &["rev-parse", "HEAD"]).trim().to_string();
            for (modo, sha, ruta) in [("120000", &blob, "link"), ("160000", &commit, "sub")] {
                g(
                    r,
                    &[
                        "update-index",
                        "--add",
                        "--cacheinfo",
                        &format!("{modo},{sha},{ruta}"),
                    ],
                );
            }
            g(r, &["commit", "-q", "-m", "enlaces"]);
        });
        g(&wt, &["rm", "-q", "-f", "link", "sub"]);
        put(
            &wt, "mod.txt", b"cambio
",
        );
        let estado = || {
            (
                salida(&wt, &["ls-files", "-s"]),
                salida(&wt, &["status", "--porcelain"]),
                leer(&wt.join("mod.txt")),
            )
        };
        let antes = estado();
        for f in ["link", "sub"] {
            assert!(listados(&r).contains(&f.to_string()), "{f}");
            assert_eq!(rej(&t, &r, f), Err(ChangesError::File), "{f}");
        }
        assert_eq!(antes, estado());
    }

    #[cfg(windows)]
    #[test]
    fn si_no_se_puede_borrar_queda_a_medias_y_reintentar_lo_completa() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(
            &wt,
            "nuevo.txt",
            b"n
",
        );
        g(&wt, &["add", "nuevo.txt"]);
        let p = wt.join("nuevo.txt");
        // Abierto sin compartir el borrado (como un proceso del agente): no se puede borrar.
        let abierto = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(&p)
            .unwrap();
        assert_eq!(rej(&t, &r, "nuevo.txt"), Err(ChangesError::GitError));
        assert!(p.exists());
        assert_eq!(salida(&wt, &["ls-files", "--", "nuevo.txt"]), ""); // ya fuera del índice
        drop(abierto);
        rej(&t, &r, "nuevo.txt").unwrap(); // sigue en la lista: reintentar lo completa
        assert!(!p.exists());
    }

    #[test]
    fn archivo_donde_la_base_tiene_una_carpeta_no_se_borra() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(
                r,
                "dir/x.txt",
                b"base
",
            );
            commit_all(r, "dir");
        });
        std::fs::remove_dir_all(wt.join("dir")).unwrap();
        put(
            &wt,
            "dir",
            b"ahora soy un archivo
",
        );
        assert!(listados(&r).contains(&"dir/x.txt".to_string()));
        assert_eq!(rej(&t, &r, "dir/x.txt"), Err(ChangesError::File));
        assert_eq!(
            leer(&wt.join("dir")),
            "ahora soy un archivo
"
        );
    }

    #[test]
    fn junction_intermedia_hacia_afuera_se_rechaza() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, "dir/x.txt", b"base\n");
            commit_all(r, "dir");
        });
        let fuera = t.path().join("fuera");
        put(&fuera, "x.txt", b"AFUERA\n");
        std::fs::remove_dir_all(wt.join("dir")).unwrap();
        let st = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(wt.join("dir"))
            .arg(&fuera)
            .output();
        if !st.is_ok_and(|o| o.status.success()) {
            eprintln!("no se pudo crear la junction: test omitido");
            return;
        }
        let wt = canonical(&wt).unwrap();
        assert_eq!(safe_path(&wt, "dir/x.txt"), Err(ChangesError::File));
        assert_eq!(rej(&t, &r, "dir/x.txt"), Err(ChangesError::File));
        assert_eq!(leer(&fuera.join("x.txt")), "AFUERA\n");
    }

    #[test]
    fn safe_path_acepta_archivos_comunes_y_carpetas_que_faltan() {
        let t = TempDir::new();
        let (_, wt) = setup(&t);
        let wt = canonical(&wt).unwrap();
        put(&wt, "sub/ok.txt", b"x");
        assert!(safe_path(&wt, "sub/ok.txt").is_ok());
        assert!(safe_path(&wt, "no/esta/aun.txt").is_ok());
        assert_eq!(safe_path(&wt, "sub"), Err(ChangesError::File)); // carpeta
    }
}
