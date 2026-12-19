//! Acciones sobre el worktree de una tarea. Hoy solo rechazar un archivo: dejarlo
//! igual que en la base. Solo toca el worktree de la tarea (su carpeta y su índice),
//! nunca la raíz del proyecto, `main` ni los refs. Sin contenido en logs ni errores.

use super::changes::{
    ChangesError, Located, current_branch, fields, gather, git_out, is_sha, locate, locate_dir,
    utf8,
};
use super::guard::check_claude_dir;
use super::versions::valid_rel;
use crate::agents::SlugRegistry;
use crate::agents::command::is_valid_slug;
use crate::hooks::HooksState;
use crate::projects::{self, canonical, data_dir, git_command, run, same_path};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, State};

/// Proyectos con una acción de escritura en curso (estado de Tauri). Aplicar, descartar y
/// rechazar escriben en el repo (índice, refs, `packed-refs`, el merge de la raíz); dos a la
/// vez sobre la misma raíz se pisan (el `reset --merge` de una tras un merge fallido puede
/// deshacer el merge de la otra a medio escribir). Se guarda el conjunto de claves tomadas y
/// no un `Mutex` por proyecto: así se toma sin esperar y el guard suelta la clave solo,
/// incluso si la acción entra en pánico.
#[derive(Default)]
pub struct ProjectLocks(Mutex<HashSet<String>>);

/// Clave tomada de un proyecto; la suelta al salir de alcance.
pub struct ProjectGuard {
    locks: Arc<ProjectLocks>,
    key: String,
}

impl ProjectLocks {
    /// Toma el proyecto sin esperar: `None` si ya está tomado. La clave va en minúsculas
    /// (Windows no distingue mayúsculas: `C:\Repo` y `c:\repo` son la misma carpeta). Un
    /// `Mutex` envenenado (otro hilo entró en pánico con él tomado) se recupera con
    /// `into_inner`: el conjunto de claves no queda a medias y no recuperarlo dejaría los
    /// proyectos bloqueados para siempre. Esto vale sin `panic = "abort"` (dev y test); en
    /// release un pánico cierra la app.
    pub fn try_acquire(self: &Arc<Self>, root: &str) -> Option<ProjectGuard> {
        let key = root.to_lowercase();
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        held.insert(key.clone()).then(|| ProjectGuard {
            locks: Arc::clone(self),
            key,
        })
    }
}

impl Drop for ProjectGuard {
    fn drop(&mut self) {
        let mut held = self.locks.0.lock().unwrap_or_else(|e| e.into_inner());
        held.remove(&self.key);
    }
}

/// Toma el proyecto de `path` sin esperar. Se toma DESPUÉS de validar (`projects::validate`
/// y `git_common_dir` solo leen) y ANTES de cualquier lectura o git de la acción: el estado
/// que la acción lee (HEAD, rama, índice) no puede cambiar bajo sus pies.
/// La clave es el `.git` común canónico: dos carpetas de trabajo pueden compartirlo y lo que
/// se pisa son sus refs y `packed-refs`. Si está tomado devuelve `ProjectBusy` sin tocar
/// nada. No se espera: la pantalla permite una acción a la vez, así que esperar solo
/// escondería un bloqueo. El guard suelta la clave al salir de alcance.
pub(crate) fn lock_project(
    locks: &Arc<ProjectLocks>,
    path: &str,
) -> Result<ProjectGuard, ChangesError> {
    let project = projects::validate(path)?;
    let common = projects::git_common_dir(Path::new(&project.path))?;
    let key = common.to_str().ok_or(ChangesError::GitError)?;
    locks.try_acquire(key).ok_or(ChangesError::ProjectBusy)
}

/// Corre `action` con el proyecto tomado (ver `lock_project`) hasta que `action` termina.
pub(super) fn with_project<T>(
    locks: &Arc<ProjectLocks>,
    path: &str,
    action: impl FnOnce() -> Result<T, ChangesError>,
) -> Result<T, ChangesError> {
    let _guard = lock_project(locks, path)?;
    action()
}

/// Carpeta vacía y absoluta para `core.hooksPath`: un repo puede tener hooks que
/// serían código ajeno. Se crea si falta y tiene que estar vacía (mismo patrón que
/// `project_init`).
pub(crate) fn check_empty_hooks(dir: &Path) -> Result<(), ChangesError> {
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
    write_git_in(wt, hooks, args, None)
}

/// Como `write_git`, con `input` por stdin (lista de rutas para `--pathspec-from-file=-`).
pub(super) fn write_git_in(
    wt: &Path,
    hooks: &Path,
    args: &[&str],
    input: Option<&[u8]>,
) -> Result<(), ChangesError> {
    use std::io::Write;
    let hooks = hooks.to_str().ok_or(ChangesError::GitError)?;
    let mut cmd = git_command(wt);
    cmd.env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_EDITOR", "true") // nunca abre un editor
        .arg("--no-optional-locks")
        .arg("-c")
        .arg(format!("core.hooksPath={hooks}"))
        .arg("--literal-pathspecs")
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => ChangesError::GitMissing,
        _ => ChangesError::GitError,
    })?;
    // Se escribe en un hilo: si git llena la pipe de salida mientras nosotros seguimos
    // escribiendo, los dos se esperarían para siempre. El stdin se cierra al soltarlo;
    // un `BrokenPipe` (git murió antes de leer) lo dice el estado de salida.
    let writer = match (input, child.stdin.take()) {
        (Some(data), Some(mut stdin)) => {
            let data = data.to_vec();
            Some(std::thread::spawn(move || {
                let _ = stdin.write_all(&data);
            }))
        }
        _ => None,
    };
    let out = child.wait_with_output();
    if let Some(w) = writer {
        let _ = w.join();
    }
    let out = out.map_err(|_| ChangesError::GitError)?;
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
pub(super) fn safe_path(worktree: &Path, file: &str) -> Result<PathBuf, ChangesError> {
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
pub(super) fn reject_file(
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
    locks: State<'_, Arc<ProjectLocks>>,
    path: String,
    slug: String,
    file: String,
) -> Result<(), ChangesError> {
    let hooks_dir = data_dir(&app)?.join("empty-hooks");
    let live = hooks.0.clone();
    let locks = locks.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let busy = |dir: &Path| live.as_ref().is_some_and(|h| h.worktree_busy(dir));
        with_project(&locks, &path, || {
            reject_file(&busy, &hooks_dir, &path, &slug, &file)
        })
    })
    .await
    .map_err(|_| ChangesError::GitError)?
}

/// Un worktree de `git worktree list --porcelain -z`.
struct Entry {
    path: PathBuf,
    /// `refs/heads/...`; `None` en HEAD suelto.
    branch: Option<String>,
    locked: bool,
}

/// Registros de `worktree list --porcelain -z`: campos terminados en NUL y un campo
/// vacío entre registros. El primero es el worktree principal.
fn worktree_entries(root: &Path) -> Result<Vec<Entry>, ChangesError> {
    let out = git_out(root, &["worktree", "list", "--porcelain", "-z"])?;
    let (mut v, mut cur) = (Vec::new(), None::<Entry>);
    for f in out.split(|b| *b == 0) {
        if f.is_empty() {
            v.extend(cur.take());
        } else if let Some(p) = f.strip_prefix(b"worktree ") {
            v.extend(cur.take());
            let path = std::str::from_utf8(p)
                .map(PathBuf::from)
                .unwrap_or_default();
            cur = Some(Entry {
                path,
                branch: None,
                locked: false,
            });
        } else if let Some(e) = cur.as_mut() {
            if let Some(b) = f.strip_prefix(b"branch ") {
                e.branch = std::str::from_utf8(b).ok().map(str::to_string);
            } else if f == b"locked" || f.starts_with(b"locked ") {
                e.locked = true;
            }
        }
    }
    v.extend(cur);
    Ok(v)
}

/// `.claude` y `.claude\worktrees` tienen que ser carpetas reales, sin enlaces: un borrado
/// recursivo por una junction ahí saldría del proyecto.
fn check_parents(root: &Path) -> Result<PathBuf, ChangesError> {
    let claude = root.join(".claude");
    let worktrees = claude.join("worktrees");
    for d in [&claude, &worktrees] {
        let real_dir = std::fs::symlink_metadata(d).is_ok_and(|m| m.is_dir());
        if !real_dir || !canonical(d).is_ok_and(|c| same_path(&c, d)) {
            return Err(ChangesError::NoWorktree);
        }
    }
    Ok(worktrees)
}

/// El worktree tiene que estar exactamente en `<raíz>\.claude\worktrees\<slug>` sin
/// pasar por enlaces (ni él mismo). `locate` ya lo exige; acá se repite justo antes de
/// borrar.
fn check_location(loc: &Located, slug: &str) -> Result<(), ChangesError> {
    let esperado = check_parents(&loc.root)?.join(slug);
    let real_dir = std::fs::symlink_metadata(&esperado).is_ok_and(|m| m.is_dir());
    let canonico = canonical(&esperado).is_ok_and(|c| same_path(&c, &esperado));
    if real_dir && canonico && same_path(&esperado, &loc.worktree) {
        Ok(())
    } else {
        Err(ChangesError::NoWorktree)
    }
}

/// ¿Sigue `esperado` en la lista de worktrees? (por texto de la ruta: la carpeta puede
/// no existir).
fn listed(entries: &[Entry], esperado: &Path) -> bool {
    entries.iter().skip(1).any(|e| is_at(&e.path, esperado))
}

/// ¿Es `p` (ruta que imprime git, con `/`, tal vez sin canonicalizar y tal vez ya
/// inexistente) la ruta `esperado`? Se canonicaliza la carpeta que la contiene, que sí
/// existe, y se compara el último componente.
fn is_at(p: &Path, esperado: &Path) -> bool {
    let mismo_nombre = p
        .file_name()
        .zip(esperado.file_name())
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
    mismo_nombre
        && projects::check_shape(p).is_ok()
        && p.parent()
            .zip(esperado.parent())
            .is_some_and(|(a, b)| canonical(a).is_ok_and(|c| same_path(&c, b)))
}

/// Entrada de `worktree list` que corresponde al worktree existente `wt`. Antes de
/// canonicalizar (tocar el disco) se exige forma de ruta de disco: una entrada UNC
/// puesta en `.git/worktrees/*/gitdir` abriría SMB y filtraría NTLM. `canon` se inyecta
/// para poder probarlo.
fn find_mine(
    entries: &[Entry],
    wt: &Path,
    canon: &dyn Fn(&Path) -> Option<PathBuf>,
) -> Option<usize> {
    let ok = |e: &Entry| {
        projects::check_shape(&e.path).is_ok() && canon(&e.path).is_some_and(|c| same_path(&c, wt))
    };
    (1..entries.len()).find(|&i| ok(&entries[i]))
}

/// Lo que `discard` y `apply` comprueban igual: proyecto, slug, ubicación, tarea viva,
/// raíz y rama exacta. `loc` es `None` si la carpeta del worktree ya no existe.
struct Task {
    root: PathBuf,
    esperado: PathBuf,
    loc: Option<Located>,
    entries: Vec<Entry>,
    /// Índice (en `entries`) de la entrada de este worktree.
    mine: Option<usize>,
    branch: String,
    full: String,
}

/// Valida sin tocar nada: proyecto, slug, ubicación sin enlaces (`check_location`),
/// tarea viva (`busy`) y rama exacta `worktree-<slug>` (si no, `branch`: nunca se
/// opera sobre otra rama; el worktree principal tampoco puede tenerla). `with_base`
/// calcula el `merge-base` (`apply`); `discard` no lo necesita: una rama huérfana
/// también se descarta.
fn inspect(
    busy: &dyn Fn(&Path) -> bool,
    path: &str,
    slug: &str,
    with_base: bool,
) -> Result<Task, ChangesError> {
    let project = projects::validate(path)?;
    if !is_valid_slug(slug) {
        return Err(ChangesError::Slug);
    }
    let root = PathBuf::from(&project.path);
    let esperado = root.join(".claude").join("worktrees").join(slug);
    let loc = if std::fs::symlink_metadata(&esperado).is_ok() {
        let loc = if with_base {
            locate(path, slug)?
        } else {
            locate_dir(path, slug)?.0
        };
        check_location(&loc, slug)?;
        Some(loc)
    } else {
        check_parents(&root)?;
        None
    };
    if busy(&esperado) {
        return Err(ChangesError::Busy);
    }
    let branch = format!("worktree-{slug}");
    let full = format!("refs/heads/{branch}");
    let entries = worktree_entries(&root)?;
    // El principal es el primero: no puede tener la rama de la tarea.
    if entries
        .first()
        .is_none_or(|m| m.branch.as_deref() == Some(&full))
    {
        return Err(ChangesError::Branch);
    }
    let mine = match &loc {
        Some(l) => find_mine(&entries, &l.worktree, &|p| canonical(p).ok()),
        None => (1..entries.len()).find(|&i| is_at(&entries[i].path, &esperado)),
    };
    if mine.is_some_and(|i| entries[i].branch.as_deref() != Some(&full)) {
        return Err(ChangesError::Branch);
    }
    Ok(Task {
        root,
        esperado,
        loc,
        entries,
        mine,
        branch,
        full,
    })
}

/// Quita el `.git` del worktree sin seguir enlaces: archivo (lo normal) o enlace/junction
/// se quitan como entrada; una carpeta se borra entera (`remove_dir_all` no sigue enlaces
/// de adentro). Ausente no es error.
fn quitar_dot_git(dot_git: &Path) -> Result<(), ChangesError> {
    let meta = match std::fs::symlink_metadata(dot_git) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(ChangesError::GitError),
    };
    let r = if meta.file_type().is_symlink() {
        // Enlace a archivo: `remove_file`; en Windows un enlace o junction a carpeta
        // se quita con `remove_dir` (solo el enlace, no el destino).
        std::fs::remove_file(dot_git).or_else(|_| std::fs::remove_dir(dot_git))
    } else if meta.is_dir() {
        std::fs::remove_dir_all(dot_git)
    } else {
        std::fs::remove_file(dot_git)
    };
    r.map_err(|_| ChangesError::GitError)
}

/// Quita el worktree de la tarea y su rama. `rama`: `-D` (descartar: los cambios se
/// pierden, la UI ya pidió confirmación) o `-d` (después de un merge: solo borra si la
/// rama está mergeada). Orden:
/// 1. primero se borra su `.git` y después la carpeta, con `remove_dir_all` y NO con
///    `git worktree remove`: git 2.48 en Windows sigue las junctions de adentro del worktree y vacía lo que hay afuera
///    (por ejemplo `node_modules` enlazados), mientras que `remove_dir_all` de Rust
///    borra por handle y una junction se quita como enlace, sin tocar el destino;
/// 2. `worktree unlock` solo si está bloqueado (`claude` lo deja así), ya con la carpeta
///    ausente;
/// 3. `git worktree remove` SIN `--force`, ya con la carpeta ausente: solo borra la
///    entrada administrativa de esta tarea (no `prune`, que limpiaría las de todos los
///    worktrees con la carpeta ausente), y se verifica que ya no esté;
/// 4. `branch -D` o `-d`.
///
/// Si algo falla a mitad (un archivo abierto, git), es `git_error` y reintentar lo
/// completa.
fn teardown(task: &Task, hooks: &Path, rama: &str) -> Result<(), ChangesError> {
    let root = &task.root;
    let dir = task.esperado.to_str().ok_or(ChangesError::GitError)?;
    if let Some(l) = &task.loc {
        // Primero el `.git`: si `remove_dir_all` falla a mitad, la carpeta que queda ya no
        // es un worktree. `locate` (y con él `audit_start`) se apoya en eso para no operar
        // sobre una tarea con la limpieza a medias.
        quitar_dot_git(&l.worktree.join(".git"))?;
        std::fs::remove_dir_all(&l.worktree).map_err(|_| ChangesError::GitError)?;
    }
    if task.mine.is_some() {
        // El desbloqueo va DESPUÉS de borrar la carpeta: si el borrado falla a mitad, la
        // entrada sigue bloqueada y un `prune` no se la lleva.
        if task.mine.is_some_and(|i| task.entries[i].locked) {
            write_git(root, hooks, &["worktree", "unlock", dir])?;
        }
        write_git(root, hooks, &["worktree", "remove", dir])?;
        if listed(&worktree_entries(root)?, &task.esperado) {
            return Err(ChangesError::GitError);
        }
    }
    write_git(root, hooks, &["branch", rama, &task.branch])
}

/// Borra el worktree de la tarea y su rama `worktree-<slug>` (ver `inspect` y
/// `teardown`). Reintentar completa lo que quedó a medias: la carpeta a medias, la
/// carpeta ya borrada con la entrada todavía en la lista, o solo la rama. Esa rama sin
/// carpeta ni entrada solo se borra si `known` dice que el slug lo entregó esta
/// ejecución de la app (si no, puede ser una rama que Danilo hizo a mano): después de
/// reiniciar la app se limpia a mano.
pub(super) fn discard_worktree(
    busy: &dyn Fn(&Path) -> bool,
    known: &dyn Fn(&Path, &str) -> bool,
    hooks: &Path,
    path: &str,
    slug: &str,
) -> Result<(), ChangesError> {
    let task = inspect(busy, path, slug, false)?;
    if task.mine.is_none() {
        // Sin carpeta ni entrada: solo queda la rama (un reintento que falló en
        // `branch -D`). Nadie la tiene en uso (`branch -D` además se niega) y la entregó
        // esta ejecución; si no, `branch` y no se toca.
        let solo_rama = task.loc.is_none()
            && git_out(&task.root, &["rev-parse", "--verify", "-q", &task.full]).is_ok()
            && !task
                .entries
                .iter()
                .any(|e| e.branch.as_deref() == Some(&task.full));
        if !solo_rama {
            return Err(ChangesError::NoWorktree);
        }
        if !known(&task.root, slug) {
            return Err(ChangesError::Branch);
        }
    }
    check_empty_hooks(hooks)?;
    teardown(&task, hooks, "-D")
}

/// Respuesta de `changes_apply`: el merge ya está hecho; `cleaned` dice si también se
/// pudo quitar el worktree y la rama (si no, se puede descartar después).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Applied {
    pub cleaned: bool,
}

/// Última comprobación antes del merge: la raíz sigue en la rama que Danilo vio y HEAD no se
/// movió desde las validaciones. Achica la ventana de carrera (queda la de los pocos
/// milisegundos entre esta lectura y el `merge`). Si no coincide no se toca la raíz; solo
/// puede quedar el commit que `commit_pending` ya hizo en el worktree.
fn still_on(root: &Path, branch: &str, head_before: &str) -> Result<(), ChangesError> {
    if current_branch(root)?.as_deref() != Some(branch) || rev(root, "HEAD")? != head_before {
        return Err(ChangesError::BranchChanged);
    }
    Ok(())
}

/// ¿Hay una operación a medias en la raíz (merge, cherry-pick, revert, rebase, secuencia)?
fn in_progress(root: &Path) -> Result<bool, ChangesError> {
    for name in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
    ] {
        let out = git_out(root, &["rev-parse", "--git-path", name])?;
        let rel = String::from_utf8_lossy(&out).trim().to_string();
        if root.join(rel).exists() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `git var` sale con error si no puede armar la identidad (mismo criterio que
/// `project_init`: por el código de salida, no por el texto).
fn has_identity(root: &Path) -> Result<bool, ChangesError> {
    for var in ["GIT_COMMITTER_IDENT", "GIT_AUTHOR_IDENT"] {
        if !run(git_command(root).args(["var", var]))?.status.success() {
            return Ok(false);
        }
    }
    Ok(true)
}

fn rev(root: &Path, r: &str) -> Result<String, ChangesError> {
    let out = git_out(root, &["rev-parse", "--verify", r])?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// HEAD de la raíz es `head_before` y no hay cambios en archivos con seguimiento.
fn settled(root: &Path, head_before: &str) -> Result<bool, ChangesError> {
    let status = ["status", "--porcelain", "-z", "--untracked-files=no"];
    Ok(rev(root, "HEAD")? == head_before && git_out(root, &status)?.is_empty())
}

/// Recorre `p` (relativa, con `/`) componente por componente desde `base`:
/// - `links`: la ruta no es válida (`valid_rel`) o algún componente que existe es un
///   reparse point (git escribiría o leería afuera). Con `core.protectNTFS=false` git
///   acepta `\` o `..` en el árbol: `x\algo.txt` sería un solo componente y se
///   saltearía el chequeo de la junction `x`;
/// - `would_overwrite` (solo con `files_block`): un componente que no es el último
///   existe y no es carpeta; git lo borraría para crear la carpeta (`.env` ignorado
///   contra una rama que agrega `.env/x`).
fn check_components(base: &Path, p: &str, files_block: bool) -> Result<(), ChangesError> {
    if !valid_rel(p) {
        return Err(ChangesError::Links);
    }
    let mut cur = base.to_path_buf();
    let mut partes = p.split('/').peekable();
    while let Some(c) = partes.next() {
        cur.push(c);
        match std::fs::symlink_metadata(&cur) {
            Ok(m) if m.is_symlink() => return Err(ChangesError::Links),
            Ok(m) if files_block && partes.peek().is_some() && !m.is_dir() => {
                return Err(ChangesError::WouldOverwrite);
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Ok(())
}

/// Lo que el merge va a escribir en la raíz: `diff --name-status` entre la base y la
/// rama. Antes de mergear (si no, el merge escribiría igual):
/// - `links`: algún componente que ya existe en la raíz es un reparse point (una junction
///   en la raíz haría que git escriba afuera del proyecto);
/// - `would_overwrite`: una ruta que la rama agrega o cambia no está en HEAD de la raíz
///   pero existe en disco (sin seguimiento o ignorada): git pisaría el archivo de Danilo.
fn check_merge_paths(root: &Path, base: &str, full: &str) -> Result<(), ChangesError> {
    let out = git_out(
        root,
        &["diff", "--name-status", "-z", "--no-renames", base, full],
    )?;
    let campos = fields(&out);
    let mut items = Vec::new();
    for par in campos.as_chunks::<2>().0 {
        // Una ruta que no es UTF-8 no se puede revisar: no se sigue.
        let (st, p) = (utf8(par[0]), utf8(par[1]));
        items.push(st.zip(p).ok_or(ChangesError::GitError)?);
    }
    if items.len() * 2 != campos.len() {
        return Err(ChangesError::GitError);
    }
    for (_, p) in &items {
        check_components(root, p, true)?;
    }
    let nuevas: Vec<&str> = items
        .iter()
        .filter(|(st, _)| !st.starts_with('D'))
        .map(|(_, p)| *p)
        .collect();
    for lote in nuevas.chunks(100) {
        let mut args = vec!["--literal-pathspecs", "ls-tree", "-r", "-z", "--name-only"];
        args.extend(["HEAD", "--"]);
        args.extend(lote);
        let en_head = git_out(root, &args)?;
        let en_head: std::collections::HashSet<&[u8]> = fields(&en_head).into_iter().collect();
        for p in lote {
            let ya_esta = en_head.contains(p.as_bytes());
            if !ya_esta && std::fs::symlink_metadata(root.join(p)).is_ok() {
                return Err(ChangesError::WouldOverwrite);
            }
        }
    }
    Ok(())
}

/// El merge falló: devuelve el error a informar dejando la raíz como estaba.
/// - Con MERGE_HEAD (conflicto, o commit que falló) solo se aborta si es NUESTRO merge (MERGE_HEAD es el sha
///   de la rama que leímos antes); si no, `in_progress` y no se toca.
/// - Sin MERGE_HEAD, git pudo haber escrito el índice y archivos antes de morir (firma
///   fallida, hook): si la raíz quedó sucia, `reset --merge` a HEAD de antes.
///
/// Si después no quedó HEAD de antes y limpia, `root_dirty_after_error`, para avisar fuerte.
fn after_failed_merge(
    root: &Path,
    hooks: &Path,
    head_before: &str,
    branch_sha: &str,
) -> ChangesError {
    let r = (|| -> Result<ChangesError, ChangesError> {
        if in_progress(root)? {
            if rev(root, "MERGE_HEAD")? != branch_sha {
                return Ok(ChangesError::InProgress);
            }
            // Conflicto = hay rutas sin resolver; si no, el merge salió bien pero falló
            // el commit (firma, hook): es un fallo de git, no un conflicto.
            let conflicto = !git_out(root, &["ls-files", "-u", "-z"])?.is_empty();
            write_git(root, hooks, &["merge", "--abort"])?;
            return Ok(match (settled(root, head_before)?, conflicto) {
                (false, _) => ChangesError::RootDirtyAfterError,
                (true, true) => ChangesError::Conflict,
                (true, false) => ChangesError::GitError,
            });
        }
        if !settled(root, head_before)? && rev(root, "HEAD")? == head_before {
            write_git(root, hooks, &["reset", "-q", "--merge", head_before])?;
        }
        Ok(if settled(root, head_before)? {
            ChangesError::GitError
        } else {
            ChangesError::RootDirtyAfterError
        })
    })();
    r.unwrap_or(ChangesError::RootDirtyAfterError)
}

/// Rutas con cambios sin commitear del worktree, sin tope: distintas de HEAD (incluye lo
/// ya en el índice y los borrados) y sin seguimiento. Con un repo anidado sin seguimiento
/// (`sub/`) es `uncommitted`.
fn pending_paths(wt: &Path) -> Result<Vec<String>, ChangesError> {
    let tracked = git_out(
        wt,
        &[
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "HEAD",
            "--",
        ],
    )?;
    let others = git_out(wt, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let mut set = std::collections::BTreeSet::new();
    for p in fields(&tracked).into_iter().chain(fields(&others)) {
        // Un repo anidado sin seguimiento sale como `sub/` (git no entra a otro repo):
        // no se puede commitear y la limpieza lo borraría. Se corta sin tocar nada.
        if p.ends_with(b"/") {
            return Err(ChangesError::Uncommitted);
        }
        set.insert(utf8(p).ok_or(ChangesError::GitError)?.to_string());
    }
    Ok(set.into_iter().collect())
}

/// Commitea en el worktree exactamente `paths` (los cambios que Danilo vio):
/// 1. ninguna ruta atraviesa un reparse point (`links`): `add` seguiría la junction;
/// 2. staging explícito `add -A --pathspec-from-file=- --pathspec-file-nul` (rutas por
///    stdin separadas por NUL: sin límite de largo ni problemas con nombres raros);
/// 3. cinturón: lo que quedó en el índice tiene que ser el mismo conjunto (si no,
///    `git_error`);
/// 4. commit sin `-a` ni pathspec, con hooks aislados.
///
/// Si algo falla después del staging, `reset -q` deja el índice del worktree limpio
/// (los archivos no se tocan nunca).
fn commit_pending(
    wt: &Path,
    hooks: &Path,
    slug: &str,
    paths: &[String],
) -> Result<(), ChangesError> {
    for p in paths {
        check_components(wt, p, false)?;
    }
    let input = paths.join("\0");
    let add = ["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"];
    let r = (|| {
        write_git_in(wt, hooks, &add, Some(input.as_bytes()))?;
        let staged = git_out(
            wt,
            &[
                "diff",
                "--cached",
                "--name-only",
                "-z",
                "--no-renames",
                "HEAD",
                "--",
            ],
        )?;
        let staged: std::collections::BTreeSet<&[u8]> = fields(&staged).into_iter().collect();
        let want: std::collections::BTreeSet<&[u8]> = paths.iter().map(|p| p.as_bytes()).collect();
        if staged != want {
            return Err(ChangesError::GitError);
        }
        let msg = format!("Cambios de la tarea {slug} (Orquesta)");
        write_git(wt, hooks, &["commit", "-q", "-m", &msg])
    })();
    if r.is_err() {
        let _ = write_git(wt, hooks, &["reset", "-q"]);
    }
    r
}

/// Nombre de rama que manda el front: no vacío, de largo razonable y sin caracteres de
/// control. No dice si existe: eso lo compara `apply_task` con la rama real.
fn valid_branch_arg(b: &str) -> bool {
    !b.is_empty() && b.len() <= 255 && !b.chars().any(char::is_control)
}

/// Aplica la tarea a la rama actual de la raíz: merge `--no-ff` de `worktree-<slug>` y
/// después `teardown` con `branch -d`. Nada se toca si falla una validación:
/// `inspect`, identidad de git (`git_identity`), raíz en una rama (no `detached`) que
/// no es la de la tarea, sin operación en curso (`in_progress`), sin cambios en archivos
/// con seguimiento (`dirty`: los archivos sin seguimiento no cuentan, `.claude/worktrees/`
/// aparece así). Si el worktree tiene cambios sin commitear se commitean (`commit_pending`:
/// `links`, `git_error`; `uncommitted` solo si lo pendiente no es un archivo). Con al menos un
/// commit respecto de la base (`empty`) y sin enlaces ni archivos de Danilo que el merge
/// pise (`check_merge_paths`). Si el merge falla, `after_failed_merge` deja la raíz como
/// estaba (`conflict`, `git_error`) o avisa si no pudo (`root_dirty_after_error`). Si el
/// merge salió bien y la limpieza falla, no es un error: `cleaned: false`. Las carreras
/// con ediciones de Danilo en la raíz mientras corre son un riesgo aceptado.
///
/// `branch` es la rama que Danilo vio en la pantalla: se verifica al principio y de nuevo
/// justo antes del merge (`still_on`); si cambió, `branch_changed` sin tocar la raíz. Pasada
/// la primera verificación, el worktree puede haber quedado con el commit automático de lo
/// pendiente (igual que con `empty` o `would_overwrite`).
pub(super) fn apply_task(
    busy: &dyn Fn(&Path) -> bool,
    hooks: &Path,
    path: &str,
    slug: &str,
    branch: &str,
) -> Result<Applied, ChangesError> {
    // El argumento viene del front: se valida antes de tocar nada.
    if !valid_branch_arg(branch) {
        return Err(ChangesError::BranchChanged);
    }
    let task = inspect(busy, path, slug, true)?;
    let (Some(loc), Some(_)) = (&task.loc, task.mine) else {
        return Err(ChangesError::NoWorktree);
    };
    let root = &task.root;
    // La rama que Danilo vio en la pantalla tiene que ser la actual: si alguien cambió de
    // rama en el medio, el merge iría a otro lado. HEAD suelto: `detached`.
    let actual = match current_branch(root)? {
        None => return Err(ChangesError::Detached),
        Some(actual) if actual != branch => return Err(ChangesError::BranchChanged),
        Some(actual) => actual,
    };
    if !has_identity(root)? {
        return Err(ChangesError::GitIdentity);
    }
    if actual == task.branch {
        return Err(ChangesError::Branch);
    }
    if in_progress(root)? {
        return Err(ChangesError::InProgress);
    }
    let head_before = rev(root, "HEAD")?;
    if !settled(root, &head_before)? {
        return Err(ChangesError::Dirty);
    }
    // Todo lo anterior no toca nada: recién ahora se commitea en el worktree.
    let pending = pending_paths(&loc.worktree)?;
    check_claude_dir(&loc.worktree, &loc.base, &pending)?;
    if !pending.is_empty() {
        check_empty_hooks(hooks)?;
        commit_pending(&loc.worktree, hooks, slug, &pending)?;
    }
    // Lo que no entró (submódulo sucio, lo que `pending` no vio): no se mergea. Si ya se
    // commiteó, el worktree queda con ese commit.
    if !git_out(&loc.worktree, &["status", "--porcelain", "-z"])?.is_empty() {
        return Err(ChangesError::Uncommitted);
    }
    let rango = format!("{}..{}", loc.base, task.full);
    let n = git_out(root, &["rev-list", "--count", &rango])?;
    if String::from_utf8_lossy(&n).trim() == "0" {
        return Err(ChangesError::Empty);
    }
    check_merge_paths(root, &loc.base, &task.full)?;
    check_empty_hooks(hooks)?;
    still_on(root, branch, &head_before)?;
    let branch_sha = rev(root, &task.full)?;
    let msg = format!("Merge {} (tarea Orquesta)", task.branch);
    let args = ["merge", "--no-ff", "--no-edit", "-m", &msg, &task.full];
    if write_git(root, hooks, &args).is_err() {
        return Err(after_failed_merge(root, hooks, &head_before, &branch_sha));
    }
    Ok(Applied {
        cleaned: teardown(&task, hooks, "-d").is_ok(),
    })
}

/// Descarta la tarea: borra su worktree y su rama. Solo con la tarea terminada; la
/// confirmación la pide la UI.
#[tauri::command]
pub async fn changes_discard(
    app: AppHandle,
    hooks: State<'_, HooksState>,
    slugs: State<'_, std::sync::Arc<SlugRegistry>>,
    locks: State<'_, Arc<ProjectLocks>>,
    path: String,
    slug: String,
) -> Result<(), ChangesError> {
    let hooks_dir = data_dir(&app)?.join("empty-hooks");
    let live = hooks.0.clone();
    let slugs = slugs.inner().clone();
    let locks = locks.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let busy = |dir: &Path| live.as_ref().is_some_and(|h| h.worktree_busy(dir));
        let known = |root: &Path, slug: &str| slugs.has(root, slug);
        with_project(&locks, &path, || {
            discard_worktree(&busy, &known, &hooks_dir, &path, &slug)
        })
    })
    .await
    .map_err(|_| ChangesError::GitError)?
}

/// Aplica la tarea a la rama actual del proyecto (merge `--no-ff`) y limpia el
/// worktree. Solo con la tarea terminada; la confirmación la pide la UI.
#[tauri::command]
pub async fn changes_apply(
    app: AppHandle,
    hooks: State<'_, HooksState>,
    locks: State<'_, Arc<ProjectLocks>>,
    path: String,
    slug: String,
    branch: String,
) -> Result<Applied, ChangesError> {
    let hooks_dir = data_dir(&app)?.join("empty-hooks");
    let live = hooks.0.clone();
    let locks = locks.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let busy = |dir: &Path| live.as_ref().is_some_and(|h| h.worktree_busy(dir));
        with_project(&locks, &path, || {
            apply_task(&busy, &hooks_dir, &path, &slug, &branch)
        })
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

    /// Todo slug cuenta como entregado por esta ejecución de la app.
    fn siempre(_: &Path, _: &str) -> bool {
        true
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
            put(r, "a1.txt", b"base\n");
            put(r, "a[1].txt", b"base corchetes\n");
            commit_all(r, "a1");
        });
        let indice = |f: &str| salida(&wt, &["ls-files", "-s", "--", f]);

        // `rm --cached`: `a[1].txt` como comodín sacaría `a1.txt` del índice.
        put(&wt, "a1.txt", b"cambiado\n");
        g(&wt, &["add", "a1.txt"]);
        put(&wt, "suelto[1].txt", b"s\n");
        put(&wt, "suelto1.txt", b"s1\n");
        g(&wt, &["add", "suelto1.txt"]);
        let antes = indice("a1.txt");
        rej(&t, &r, "suelto[1].txt").unwrap();
        assert!(!wt.join("suelto[1].txt").exists());
        assert_eq!(indice("suelto1.txt").lines().count(), 1); // sigue en el índice
        assert_eq!(indice("a1.txt"), antes);

        // `restore`: `a[1].txt` como comodín también restauraría `a1.txt`.
        put(&wt, "a[1].txt", b"cambiado corchetes\n");
        rej(&t, &r, "a[1].txt").unwrap();
        assert_eq!(leer(&wt.join("a[1].txt")), "base corchetes\n");
        assert_eq!(leer(&wt.join("a1.txt")), "cambiado\n"); // en disco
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
        put(&wt, "mod.txt", b"cambio\n");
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
        put(&wt, "nuevo.txt", b"n\n");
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
            put(r, "dir/x.txt", b"base\n");
            commit_all(r, "dir");
        });
        std::fs::remove_dir_all(wt.join("dir")).unwrap();
        put(&wt, "dir", b"ahora soy un archivo\n");
        assert!(listados(&r).contains(&"dir/x.txt".to_string()));
        assert_eq!(rej(&t, &r, "dir/x.txt"), Err(ChangesError::File));
        assert_eq!(leer(&wt.join("dir")), "ahora soy un archivo\n");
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

    // ---- descartar ----

    fn desc(t: &TempDir, r: &Path, slug: &str) -> Result<(), ChangesError> {
        let hooks = t.path().join("hooks-vacios");
        discard_worktree(&nadie, &siempre, &hooks, r.to_str().unwrap(), slug)
    }

    /// `mklink /J`; si falla, el test falla (no se saltea en verde).
    fn junction(link: &Path, destino: &Path) -> bool {
        let ok = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(destino)
            .output()
            .is_ok_and(|o| o.status.success());
        assert!(ok, "mklink /J falló: {link:?}");
        ok
    }

    fn ramas(r: &Path) -> String {
        salida(r, &["branch", "--format=%(refname:short)"])
    }

    #[test]
    fn descartar_borra_worktree_y_rama_y_deja_la_raiz_y_otras_ramas() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        g(&r, &["branch", "otra"]);
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "en la rama"); // commits en la rama
        put(&wt, "mod.txt", b"sin commitear\n"); // y cambios sin commitear
        put(&wt, "suelto.txt", b"s\n");
        let estado = |r: &Path| {
            (
                salida(r, &["rev-parse", "HEAD", "otra"]),
                salida(r, &["ls-files", "-s"]),
                leer(&r.join("a.txt")),
                leer(&r.join("mod.txt")),
            )
        };
        let antes = estado(&r);
        let ramas_antes = ramas(&r);
        desc(&t, &r, "tarea").unwrap();
        assert!(!wt.exists());
        // Solo desaparece `worktree-tarea`: las demás ramas quedan.
        let esperadas: String = ramas_antes
            .lines()
            .filter(|b| *b != "worktree-tarea")
            .map(|b| format!("{b}{}", char::from(10)))
            .collect();
        assert_eq!(ramas(&r), esperadas);
        assert!(ramas(&r).contains("otra"));
        assert_eq!(antes, estado(&r));
        let lista = salida(&r, &["worktree", "list", "--porcelain"]);
        assert_eq!(lista.matches("worktree ").count(), 1);
        // Descartada: ya no existe.
        assert_eq!(desc(&t, &r, "tarea"), Err(ChangesError::NoWorktree));
    }

    #[test]
    fn mientras_audita_aplicar_descartar_y_rechazar_son_busy() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mod.txt", b"cambio\n");
        let hooks = t.path().join("h");
        let h = crate::hooks::Hooks::start(|_| {}).unwrap();
        let root = Path::new(r.to_str().unwrap());
        h.reserve_audit("a-1", root, &wt, "a2").unwrap();
        let busy = |d: &Path| h.worktree_busy(d);
        let p = r.to_str().unwrap();
        assert_eq!(
            reject_file(&busy, &hooks, p, "tarea", "mod.txt"),
            Err(ChangesError::Busy)
        );
        assert_eq!(
            discard_worktree(&busy, &siempre, &hooks, p, "tarea"),
            Err(ChangesError::Busy)
        );
        assert_eq!(
            apply_task(&busy, &hooks, p, "tarea", "master"),
            Err(ChangesError::Busy)
        );
        assert!(wt.exists());
        h.release_task("a-1");
        assert!(!busy(&wt));
    }

    #[test]
    fn descartar_con_la_tarea_viva_es_busy_y_no_borra_nada() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let hooks = t.path().join("h");
        let viva = |d: &Path| same_path(d, &wt);
        let res = discard_worktree(&viva, &siempre, &hooks, r.to_str().unwrap(), "tarea");
        assert_eq!(res, Err(ChangesError::Busy));
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn descartar_slug_invalido_proyecto_o_worktree_inexistente() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        assert_eq!(desc(&t, &r, "../x"), Err(ChangesError::Slug));
        assert_eq!(desc(&t, &r, "Tarea 1"), Err(ChangesError::Slug));
        assert_eq!(desc(&t, &r, "otra"), Err(ChangesError::NoWorktree));
        let hooks = t.path().join("h");
        let res = discard_worktree(&nadie, &siempre, &hooks, "C:/no/existe/xyz", "tarea");
        assert!(matches!(res, Err(ChangesError::Project { .. })));
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn descartar_con_otra_rama_o_head_suelto_da_branch_y_no_borra_nada() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        g(&wt, &["checkout", "-q", "-b", "otra-rama"]);
        assert_eq!(desc(&t, &r, "tarea"), Err(ChangesError::Branch));
        g(&wt, &["checkout", "-q", "--detach"]);
        assert_eq!(desc(&t, &r, "tarea"), Err(ChangesError::Branch));
        assert!(wt.exists());
        let b = ramas(&r);
        assert!(b.contains("worktree-tarea") && b.contains("otra-rama"));
    }

    #[test]
    fn descartar_con_la_rama_de_la_tarea_en_la_raiz_da_branch() {
        // El worktree de la tarea y la raíz no pueden tener la misma rama a la vez:
        // se simula con un worktree cuya rama es otra y la raíz sobre `worktree-tarea`.
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        g(&wt, &["checkout", "-q", "--detach"]);
        g(&r, &["checkout", "-q", "worktree-tarea"]);
        assert_eq!(desc(&t, &r, "tarea"), Err(ChangesError::Branch));
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn descartar_con_claude_como_junction_hacia_afuera_no_borra_nada_de_afuera() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let fuera = t.path().join("fuera");
        put(&wt, "marca.txt", b"m\n");
        std::fs::rename(r.join(".claude"), &fuera).unwrap();
        if !junction(&r.join(".claude"), &fuera) {
            eprintln!("no se pudo crear la junction: test omitido");
            return;
        }
        assert!(desc(&t, &r, "tarea").is_err());
        assert_eq!(leer(&fuera.join("worktrees/tarea/marca.txt")), "m\n");
        assert!(ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn descartar_con_worktrees_como_junction_hacia_afuera_no_borra_nada_de_afuera() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let fuera = t.path().join("fuera");
        put(&wt, "marca.txt", b"m\n");
        std::fs::rename(r.join(".claude").join("worktrees"), &fuera).unwrap();
        if !junction(&r.join(".claude").join("worktrees"), &fuera) {
            eprintln!("no se pudo crear la junction: test omitido");
            return;
        }
        assert!(desc(&t, &r, "tarea").is_err());
        assert_eq!(leer(&fuera.join("tarea/marca.txt")), "m\n");
        assert!(ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn check_location_rechaza_enlaces_en_claude_y_en_worktrees() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let loc = locate(r.to_str().unwrap(), "tarea").unwrap();
        assert_eq!(check_location(&loc, "tarea"), Ok(()));
        let fuera = t.path().join("fuera");
        std::fs::rename(&wt, t.path().join("movido")).unwrap();
        put(&fuera, "tarea/marca.txt", b"m\n");
        let wts = r.join(".claude").join("worktrees");
        std::fs::remove_dir_all(&wts).unwrap();
        if !junction(&wts, &fuera) {
            eprintln!("no se pudo crear la junction: test omitido");
            return;
        }
        let afuera = Located {
            worktree: canonical(&fuera.join("tarea")).unwrap(),
            base: loc.base.clone(),
            root: loc.root.clone(),
        };
        assert_eq!(
            check_location(&afuera, "tarea"),
            Err(ChangesError::NoWorktree)
        );
        assert_eq!(leer(&fuera.join("tarea/marca.txt")), "m\n");
    }

    #[test]
    fn descartar_no_sigue_una_junction_de_adentro_del_worktree() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let fuera = t.path().join("fuera");
        put(&fuera, "precioso.txt", b"no me borres\n");
        put(&fuera, "sub/otro.txt", b"tampoco\n");
        if !junction(&wt.join("enlace"), &fuera) {
            eprintln!("no se pudo crear la junction: test omitido");
            return;
        }
        desc(&t, &r, "tarea").unwrap();
        assert!(!wt.exists());
        assert_eq!(leer(&fuera.join("precioso.txt")), "no me borres\n");
        assert_eq!(leer(&fuera.join("sub/otro.txt")), "tampoco\n");
    }

    #[test]
    fn descartar_un_worktree_bloqueado_lo_desbloquea_y_lo_borra() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        g(
            &r,
            &[
                "worktree",
                "lock",
                "--reason",
                "claude",
                wt.to_str().unwrap(),
            ],
        );
        assert!(salida(&r, &["worktree", "list", "--porcelain"]).contains("locked"));
        desc(&t, &r, "tarea").unwrap();
        assert!(!wt.exists());
        assert!(!ramas(&r).contains("worktree-tarea"));
    }

    /// Con el `.git` borrado el worktree sigue en `worktree list`, pero git parado ahí subiría al
    /// repo principal: ni listar, ni aplicar, ni rechazar tocan nada; Descartar lo limpia.
    #[test]
    fn sin_su_git_el_worktree_no_es_tarea_y_solo_queda_descartar() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"n\n");
        std::fs::remove_file(wt.join(".git")).unwrap();
        let antes = salida(&r, &["status", "--porcelain"]);
        let rama = salida(&r, &["rev-parse", "HEAD"]);
        let p = r.to_str().unwrap();
        assert!(matches!(locate(p, "tarea"), Err(ChangesError::NoWorktree)));
        assert_eq!(rej(&t, &r, "mod.txt"), Err(ChangesError::NoWorktree));
        assert_eq!(ap(&t, &r), Err(ChangesError::NoWorktree));
        assert_eq!(salida(&r, &["status", "--porcelain"]), antes);
        assert_eq!(salida(&r, &["rev-parse", "HEAD"]), rama);
        desc(&t, &r, "tarea").unwrap();
        assert!(!wt.exists() && !ramas(&r).contains("worktree-tarea"));
    }

    /// Un `.git` que es carpeta (no archivo) tampoco es un worktree, y Descartar avanza.
    #[test]
    fn descartar_con_el_git_reemplazado_por_una_carpeta() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        std::fs::remove_file(wt.join(".git")).unwrap();
        put(&wt, ".git/dentro.txt", b"x\n");
        assert!(matches!(
            locate(r.to_str().unwrap(), "tarea"),
            Err(ChangesError::NoWorktree)
        ));
        desc(&t, &r, "tarea").unwrap();
        assert!(!wt.exists() && !ramas(&r).contains("worktree-tarea"));
    }

    /// El `.git` como junction se quita como enlace: el destino queda intacto.
    #[test]
    fn descartar_con_el_git_como_junction_no_toca_el_destino() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let fuera = t.path().join("fuera-git");
        put(&fuera, "intacto.txt", b"i\n");
        std::fs::remove_file(wt.join(".git")).unwrap();
        if !junction(&wt.join(".git"), &fuera) {
            return;
        }
        desc(&t, &r, "tarea").unwrap();
        assert!(!wt.exists());
        assert_eq!(leer(&fuera.join("intacto.txt")), "i\n");
    }

    /// `worktree unlock` se hace con la carpeta ya ausente: tiene que funcionar igual.
    #[test]
    fn descartar_bloqueado_con_la_carpeta_ya_ausente() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        g(
            &r,
            &[
                "worktree",
                "lock",
                "--reason",
                "claude",
                wt.to_str().unwrap(),
            ],
        );
        std::fs::remove_dir_all(&wt).unwrap();
        desc(&t, &r, "tarea").unwrap();
        assert!(!salida(&r, &["worktree", "list", "--porcelain"]).contains("tarea"));
        assert!(!ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn descartar_no_ejecuta_los_hooks_del_repo() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let marca = t.path().join("marca");
        let marca_ctl = t.path().join("marca-control");
        // `reference-transaction` corre en cada cambio de refs (crear o borrar ramas).
        let hook = |m: &Path| {
            format!(
                "#!/bin/sh\necho x > '{}'\n",
                m.to_string_lossy().replace('\\', "/")
            )
        };
        let hook_path = r.join(".git").join("hooks").join("reference-transaction");
        std::fs::create_dir_all(hook_path.parent().unwrap()).unwrap();
        std::fs::write(&hook_path, hook(&marca_ctl)).unwrap();
        g(&r, &["branch", "control"]); // sin aislar, git SÍ lo ejecuta
        assert!(
            marca_ctl.exists(),
            "el hook de control no corrió: test vacío"
        );

        std::fs::write(&hook_path, hook(&marca)).unwrap();
        desc(&t, &r, "tarea").unwrap();
        assert!(!marca.exists(), "se ejecutó un hook del repo");
        assert!(!wt.exists() && !ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn descartar_no_sigue_una_junction_hacia_la_raiz_del_propio_proyecto() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&r, "src/importante.txt", b"del proyecto\n");
        g(&r, &["add", "src/importante.txt"]);
        g(&r, &["commit", "-q", "-m", "src"]);
        if !junction(&wt.join("a-la-raiz"), &r.join("src")) {
            eprintln!("no se pudo crear la junction: test omitido");
            return;
        }
        desc(&t, &r, "tarea").unwrap();
        assert!(!wt.exists());
        assert_eq!(leer(&r.join("src/importante.txt")), "del proyecto\n");
        assert_eq!(leer(&r.join("a.txt")), "uno\ndos\n");
        assert_eq!(
            salida(&r, &["status", "--porcelain", "--", "src", "a.txt"]),
            ""
        );
    }

    #[cfg(windows)]
    #[test]
    fn si_el_borrado_falla_a_mitad_reintentar_lo_completa() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "uno.txt", b"1\n");
        put(&wt, "sub/dos.txt", b"2\n");
        // Un archivo abierto sin compartir el borrado (un proceso del agente).
        let abierto = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(wt.join("sub/dos.txt"))
            .unwrap();
        assert_eq!(desc(&t, &r, "tarea"), Err(ChangesError::GitError));
        // No se borró la rama ni se pasó a prune: sigue todo registrado.
        assert!(ramas(&r).contains("worktree-tarea"));
        assert!(salida(&r, &["worktree", "list", "--porcelain"]).contains("tarea"));
        drop(abierto);
        desc(&t, &r, "tarea").unwrap(); // la carpeta quedó a medias: se completa
        assert!(!wt.exists() && !ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn reintentar_cuando_la_carpeta_ya_no_existe_o_solo_quedo_la_rama() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        // La carpeta ya no está pero la entrada de git sigue (prunable).
        std::fs::remove_dir_all(&wt).unwrap();
        desc(&t, &r, "tarea").unwrap();
        assert!(!ramas(&r).contains("worktree-tarea"));
        assert_eq!(
            salida(&r, &["worktree", "list", "--porcelain"])
                .matches("worktree ")
                .count(),
            1
        );

        // Sin carpeta ni entrada pero con la rama (falló `branch -D`): se borra la rama.
        g(&r, &["branch", "worktree-sobra"]);
        assert_eq!(desc(&t, &r, "sobra"), Ok(()));
        assert!(!ramas(&r).contains("worktree-sobra"));

        // Ya no queda nada: no existe.
        assert_eq!(desc(&t, &r, "sobra"), Err(ChangesError::NoWorktree));
        assert_eq!(desc(&t, &r, "tarea"), Err(ChangesError::NoWorktree));
    }

    #[test]
    fn la_rama_sobrante_solo_se_borra_si_el_slug_lo_entrego_la_app() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        let hooks = t.path().join("h");
        let p = r.to_str().unwrap();
        // Una rama hecha a mano, con commits, que casualmente se llama `worktree-foo`.
        g(&r, &["checkout", "-q", "-b", "worktree-foo"]);
        put(&r, "mio.txt", b"trabajo mio\n");
        commit_all(&r, "a mano");
        g(&r, &["checkout", "-q", "-"]);
        let conocido =
            |root: &Path, s: &str| same_path(root, &canonical(&r).unwrap()) && s == "foo";
        let desconocido = |_: &Path, _: &str| false;
        let res = discard_worktree(&nadie, &desconocido, &hooks, p, "foo");
        assert_eq!(res, Err(ChangesError::Branch));
        assert!(ramas(&r).contains("worktree-foo")); // intacta
        let res = discard_worktree(&nadie, &conocido, &hooks, p, "foo");
        assert_eq!(res, Ok(()));
        assert!(!ramas(&r).contains("worktree-foo"));
    }

    #[test]
    fn find_mine_no_canonicaliza_entradas_unc_ni_raras() {
        let t = TempDir::new();
        let wt = t.path().join("tarea");
        std::fs::create_dir_all(&wt).unwrap();
        let entry = |p: &str| Entry {
            path: PathBuf::from(p),
            branch: None,
            locked: false,
        };
        let unc = r"\\host-que-no-existe\share\tarea";
        let buena = wt.to_string_lossy().replace('\\', "/");
        let entries = vec![
            entry("C:/principal"),
            entry(unc),
            entry("//host/share/x"),
            entry("otra/relativa"),
            entry(&buena),
        ];
        let vistas = std::cell::RefCell::new(Vec::<PathBuf>::new());
        let canon = |p: &Path| {
            vistas.borrow_mut().push(p.to_path_buf());
            canonical(p).ok()
        };
        let m = find_mine(&entries, &canonical(&wt).unwrap(), &canon).unwrap();
        assert_eq!(entries[m].path, PathBuf::from(&buena));
        // Solo se tocó el disco con la entrada de forma válida.
        assert_eq!(*vistas.borrow(), [PathBuf::from(&buena)]);
    }

    #[test]
    fn descartar_no_borra_los_worktrees_ajenos_con_la_carpeta_ausente() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        g(
            &r,
            &[
                "worktree",
                "add",
                "-q",
                ".claude/worktrees/ajeno",
                "-b",
                "worktree-ajeno",
            ],
        );
        // Como un disco desconectado: la carpeta ya no está pero git la recuerda.
        std::fs::remove_dir_all(r.join(".claude/worktrees/ajeno")).unwrap();
        desc(&t, &r, "tarea").unwrap();
        let lista = salida(&r, &["worktree", "list", "--porcelain"]);
        assert!(
            lista.contains("ajeno"),
            "el worktree ajeno desapareció de la lista"
        );
        assert!(ramas(&r).contains("worktree-ajeno"));
        assert!(!lista.contains("tarea"));
    }

    #[test]
    fn descartar_un_worktree_bloqueado_con_la_carpeta_ya_borrada_lo_completa() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        g(
            &r,
            &[
                "worktree",
                "lock",
                "--reason",
                "claude",
                wt.to_str().unwrap(),
            ],
        );
        std::fs::remove_dir_all(&wt).unwrap();
        desc(&t, &r, "tarea").unwrap();
        assert!(!ramas(&r).contains("worktree-tarea"));
        assert!(!salida(&r, &["worktree", "list", "--porcelain"]).contains("tarea"));
    }

    #[test]
    fn descartar_una_rama_huerfana_sin_ancestro_comun() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        g(&wt, &["checkout", "-q", "--orphan", "huerfana"]);
        g(&wt, &["rm", "-rq", "--cached", "."]);
        put(&wt, "solo.txt", b"s\n");
        g(&wt, &["add", "solo.txt"]);
        g(&wt, &["commit", "-q", "-m", "huerfano"]);
        g(&wt, &["branch", "-M", "worktree-tarea"]); // `worktree-tarea` ahora es huérfana
        assert!(locate(r.to_str().unwrap(), "tarea").is_err()); // sin merge-base
        desc(&t, &r, "tarea").unwrap();
        assert!(!wt.exists() && !ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn descartar_con_un_archivo_de_solo_lectura_adentro() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "sub/ro.txt", b"solo lectura\n");
        let p = wt.join("sub/ro.txt");
        let mut permisos = std::fs::metadata(&p).unwrap().permissions();
        permisos.set_readonly(true);
        std::fs::set_permissions(&p, permisos).unwrap();
        assert_eq!(desc(&t, &r, "tarea"), Ok(()));
        assert!(!wt.exists() && !ramas(&r).contains("worktree-tarea"));
    }

    // ---- lock por proyecto ----

    fn locks() -> Arc<ProjectLocks> {
        Arc::new(ProjectLocks::default())
    }

    #[test]
    fn el_lock_no_se_toma_dos_veces_y_se_suelta_al_salir() {
        let l = locks();
        let g1 = l.try_acquire("C:\\repo").unwrap();
        assert!(l.try_acquire("C:\\repo").is_none());
        drop(g1);
        assert!(l.try_acquire("C:\\repo").is_some());
    }

    #[test]
    fn proyectos_distintos_no_se_bloquean() {
        let l = locks();
        let _a = l.try_acquire("C:\\a").unwrap();
        assert!(l.try_acquire("C:\\b").is_some());
    }

    #[test]
    fn la_clave_ignora_mayusculas() {
        let l = locks();
        let _a = l.try_acquire("C:\\Users\\Repo").unwrap();
        assert!(l.try_acquire("c:\\users\\repo").is_none());
    }

    #[test]
    fn un_lock_envenenado_se_recupera() {
        let l = locks();
        let l2 = Arc::clone(&l);
        let _ = std::thread::spawn(move || {
            let _held = l2.0.lock().unwrap();
            panic!("pánico con el lock tomado");
        })
        .join();
        assert!(l.0.is_poisoned());
        let g = l.try_acquire("C:\\repo").unwrap();
        assert!(l.try_acquire("C:\\repo").is_none());
        drop(g);
        assert!(l.try_acquire("C:\\repo").is_some());
    }

    #[test]
    fn un_panico_en_la_accion_suelta_el_proyecto() {
        let l = locks();
        let t = TempDir::new();
        let (r, _wt) = setup(&t);
        let l2 = Arc::clone(&l);
        let p = r.to_str().unwrap().to_string();
        let _ = std::thread::spawn(move || {
            let _ = with_project(&l2, &p, || -> Result<(), ChangesError> { panic!("x") });
        })
        .join();
        assert_eq!(with_project(&l, r.to_str().unwrap(), || Ok(1)), Ok(1));
    }

    #[test]
    fn segunda_accion_sobre_la_misma_raiz_es_project_busy_y_no_toca_nada() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"x\n");
        g(&wt, &["add", "-A"]);
        g(&wt, &["commit", "-qm", "tarea"]);
        let antes = raiz(&r);
        let l = locks();
        let p = r.to_str().unwrap();
        let hooks = t.path().join("hooks-vacios");
        let rama = rama_actual(&r).unwrap();
        // La primera acción sigue en curso (su guard vive dentro del cierre): las demás,
        // de cualquier tipo, se frenan sin tocar el repo.
        let res = with_project(&l, p, || {
            let a = with_project(&l, p, || apply_task(&nadie, &hooks, p, "tarea", &rama));
            let d = with_project(&l, p, || {
                discard_worktree(&nadie, &siempre, &hooks, p, "tarea")
            });
            let x = with_project(&l, p, || {
                reject_file(&nadie, &hooks, p, "tarea", "nuevo.txt")
            });
            assert_eq!(a.err(), Some(ChangesError::ProjectBusy));
            assert_eq!(d, Err(ChangesError::ProjectBusy));
            assert_eq!(x, Err(ChangesError::ProjectBusy));
            Ok(())
        });
        assert_eq!(res, Ok(()));
        assert_eq!(raiz(&r), antes);
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
        // Ya libre, la acción corre de verdad.
        let ok = with_project(&l, p, || apply_task(&nadie, &hooks, p, "tarea", &rama));
        assert!(ok.is_ok());
    }

    #[test]
    fn el_lock_a_mano_frena_y_otra_raiz_sigue_libre() {
        let t = TempDir::new();
        let (r, _wt) = setup(&t);
        let t2 = TempDir::new();
        let (r2, _wt2) = setup(&t2);
        let l = locks();
        let common = projects::git_common_dir(&r).unwrap();
        let _g = l.try_acquire(common.to_str().unwrap()).unwrap();
        let busy = with_project(&l, r.to_str().unwrap(), || Ok(()));
        assert_eq!(busy, Err(ChangesError::ProjectBusy));
        assert_eq!(with_project(&l, r2.to_str().unwrap(), || Ok(())), Ok(()));
    }

    #[test]
    fn dos_carpetas_con_el_mismo_git_comun_comparten_lock() {
        let t = TempDir::new();
        let (r, _wt) = setup(&t);
        // Segunda carpeta de trabajo con un `.git` que es un archivo `gitdir:` hacia el de `r`.
        let otra = t.path().join("otra");
        std::fs::create_dir_all(&otra).unwrap();
        let gd = canonical(&r.join(".git")).unwrap();
        let apunta = format!("gitdir: {}\n", gd.display());
        std::fs::write(otra.join(".git"), apunta).unwrap();
        let l = locks();
        let (pr, po) = (r.to_str().unwrap(), otra.to_str().unwrap());
        let res = with_project(&l, pr, || with_project(&l, po, || Ok(())));
        assert_eq!(res, Err(ChangesError::ProjectBusy));
    }

    #[test]
    fn proyecto_invalido_es_error_de_proyecto_no_busy() {
        let l = locks();
        let res = with_project(&l, "C:/no/existe/xyz", || Ok(()));
        assert!(matches!(res, Err(ChangesError::Project { .. })));
    }

    // ---- aplicar ----

    /// Identidad en la config del repo: `merge` crea un commit y no depende de la máquina.
    fn identidad(r: &Path) {
        g(r, &["config", "user.name", "t"]);
        g(r, &["config", "user.email", "t@t"]);
    }

    fn ap(t: &TempDir, r: &Path) -> Result<Applied, ChangesError> {
        let hooks = t.path().join("hooks-vacios");
        let rama = rama_actual(r).unwrap_or_else(|| "sin-rama".into());
        apply_task(&nadie, &hooks, r.to_str().unwrap(), "tarea", &rama)
    }

    /// Rama actual de la raíz según git; `None` con HEAD suelto.
    fn rama_actual(r: &Path) -> Option<String> {
        current_branch(r).unwrap()
    }

    /// HEAD, índice, estado y contenido de la raíz (sin lo sin seguimiento).
    fn raiz(r: &Path) -> (String, String, String, String) {
        (
            salida(r, &["rev-parse", "HEAD"]),
            salida(r, &["ls-files", "-s"]),
            salida(r, &["status", "--porcelain", "-uno"]),
            leer(&r.join("mod.txt")),
        )
    }

    fn padres(r: &Path) -> usize {
        salida(r, &["rev-list", "--parents", "-n1", "HEAD"])
            .split_whitespace()
            .count()
            - 1
    }

    #[test]
    fn aplicar_con_commits_hace_merge_no_ff_y_limpia() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        g(&r, &["branch", "otra"]);
        put(&wt, "nuevo.txt", b"n\n");
        put(&wt, "mod.txt", b"1\n2\n3\n4\n");
        commit_all(&wt, "trabajo");
        put(&r, "suelto.txt", b"sin seguimiento en la raiz\n"); // no cuenta como sucio
        let (otra, antes) = (
            salida(&r, &["rev-parse", "otra"]),
            salida(&r, &["rev-parse", "HEAD"]),
        );
        assert_eq!(ap(&t, &r), Ok(Applied { cleaned: true }));
        assert_eq!(padres(&r), 2); // --no-ff
        assert_eq!(salida(&r, &["rev-parse", "HEAD^1"]), antes);
        assert_eq!(leer(&r.join("nuevo.txt")), "n\n");
        assert_eq!(leer(&r.join("mod.txt")), "1\n2\n3\n4\n");
        assert_eq!(leer(&r.join("suelto.txt")), "sin seguimiento en la raiz\n");
        assert!(!wt.exists() && !ramas(&r).contains("worktree-tarea"));
        assert_eq!(salida(&r, &["rev-parse", "otra"]), otra); // otra rama intacta
        assert!(salida(&r, &["log", "-1", "--format=%s"]).contains("worktree-tarea"));
    }

    fn wt_head(wt: &Path) -> String {
        salida(wt, &["rev-parse", "HEAD"])
    }

    /// Nada se commiteó en el worktree: mismo HEAD, índice vacío y los archivos siguen.
    fn wt_sin_commitear(wt: &Path, head: &str) {
        assert_eq!(wt_head(wt), head);
        assert_eq!(salida(wt, &["diff", "--cached", "--name-only"]), "");
    }

    #[test]
    fn aplicar_commitea_modificado_nuevo_y_borrado_del_worktree() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "mod.txt", b"1\n2\n3\n4\n");
        put(&wt, "dir/nuevo.txt", b"n\n"); // sin seguimiento
        std::fs::remove_file(wt.join("borrar.txt")).unwrap();
        assert_eq!(ap(&t, &r), Ok(Applied { cleaned: true }));
        assert_eq!(leer(&r.join("mod.txt")), "1\n2\n3\n4\n");
        assert_eq!(leer(&r.join("dir/nuevo.txt")), "n\n");
        assert!(!r.join("borrar.txt").exists());
        let log = salida(&r, &["log", "--format=%s"]);
        assert!(log.contains("Cambios de la tarea tarea (Orquesta)"));
        assert!(salida(&r, &["status", "--porcelain", "-uno"]).is_empty());
        assert!(!wt.exists() && !ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn aplicar_con_el_worktree_limpio_no_hace_un_commit_extra() {
        let t = TempDir::new();
        let (r, wt) = con_trabajo(&t);
        let head = wt_head(&wt);
        assert_eq!(ap(&t, &r), Ok(Applied { cleaned: true }));
        let log = salida(&r, &["log", "--format=%s"]);
        assert!(!log.contains("Cambios de la tarea"));
        assert_eq!(salida(&r, &["rev-parse", "HEAD^2"]), head);
    }

    #[test]
    fn aplicar_sin_identidad_no_commitea_en_el_worktree() {
        let t = TempDir::new();
        let (r, wt) = con_trabajo(&t);
        put(&wt, "extra.txt", b"e\n");
        g(&r, &["config", "user.name", ""]);
        let head = wt_head(&wt);
        assert_eq!(ap(&t, &r), Err(ChangesError::GitIdentity));
        wt_sin_commitear(&wt, &head);
        assert!(wt.join("extra.txt").exists());
    }

    #[test]
    fn aplicar_si_la_raiz_esta_sucia_no_commitea_en_el_worktree() {
        let t = TempDir::new();
        let (r, wt) = con_trabajo(&t);
        put(&wt, "extra.txt", b"e\n");
        put(&r, "mod.txt", b"sucio en la raiz\n");
        let head = wt_head(&wt);
        assert_eq!(ap(&t, &r), Err(ChangesError::Dirty));
        wt_sin_commitear(&wt, &head);
        assert!(wt.join("extra.txt").exists());
        assert_eq!(leer(&r.join("mod.txt")), "sucio en la raiz\n");
    }

    #[test]
    fn aplicar_si_la_firma_falla_el_indice_del_worktree_queda_igual() {
        let t = TempDir::new();
        let (r, wt) = con_trabajo(&t);
        put(&wt, "mod.txt", b"cambio\n");
        put(&wt, "extra.txt", b"e\n");
        g(&r, &["config", "commit.gpgsign", "true"]);
        g(&r, &["config", "gpg.format", "ssh"]); // firma por ssh con una clave que no existe
        g(&r, &["config", "user.signingkey", "no-existe-xyz.pub"]);
        let head = wt_head(&wt);
        assert_eq!(ap(&t, &r), Err(ChangesError::GitError));
        wt_sin_commitear(&wt, &head);
        assert_eq!(leer(&wt.join("mod.txt")), "cambio\n");
        assert_eq!(leer(&wt.join("extra.txt")), "e\n");
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn aplicar_con_una_junction_en_la_lista_del_worktree_es_links_y_no_toca_nada() {
        let t = TempDir::new();
        let (r, wt) = con_trabajo(&t);
        let fuera = t.path().join("fuera");
        std::fs::create_dir_all(&fuera).unwrap();
        std::fs::write(fuera.join("dato.txt"), "afuera\n").unwrap();
        if !junction(&wt.join("enlace"), &fuera) {
            eprintln!("no se pudo crear la junction: test omitido");
            return;
        }
        put(&wt, "extra.txt", b"e\n");
        let head = wt_head(&wt);
        let antes = raiz(&r);
        assert_eq!(ap(&t, &r), Err(ChangesError::Links));
        wt_sin_commitear(&wt, &head);
        assert_eq!(antes, raiz(&r));
        assert_eq!(leer(&wt.join("extra.txt")), "e\n");
        assert_eq!(leer(&fuera.join("dato.txt")), "afuera\n");
        assert_eq!(fuera.read_dir().unwrap().count(), 1);
    }

    #[test]
    fn aplicar_con_un_repo_anidado_sin_seguimiento_es_uncommitted_y_no_toca_nada() {
        let t = TempDir::new();
        let (r, wt) = con_trabajo(&t);
        g(&wt, &["init", "-q", "herramienta"]);
        put(&wt, "herramienta/dato.txt", b"d\n");
        put(&wt, "mod.txt", b"cambio\n");
        let head = wt_head(&wt);
        let antes = raiz(&r);
        assert_eq!(ap(&t, &r), Err(ChangesError::Uncommitted));
        wt_sin_commitear(&wt, &head);
        assert_eq!(antes, raiz(&r));
        assert!(wt.join("herramienta/.git").exists());
        assert_eq!(leer(&wt.join("herramienta/dato.txt")), "d\n");
        assert_eq!(leer(&wt.join("mod.txt")), "cambio\n");
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn aplicar_si_el_cinturon_no_coincide_es_git_error_y_limpia_el_indice() {
        // El índice tiene algo que no está en la lista: no se commitea.
        let t = TempDir::new();
        let (_, wt) = con_trabajo(&t);
        put(&wt, "extra.txt", b"e\n");
        let head = wt_head(&wt);
        let hooks = t.path().join("hooks-vacios");
        std::fs::create_dir_all(&hooks).unwrap();
        g(&wt, &["add", "mod.txt"]); // ya en el índice, fuera de la lista
        put(&wt, "mod.txt", b"otro\n");
        g(&wt, &["add", "mod.txt"]);
        let lista = vec!["extra.txt".to_string()];
        assert_eq!(
            commit_pending(&wt, &hooks, "tarea", &lista),
            Err(ChangesError::GitError)
        );
        wt_sin_commitear(&wt, &head);
    }

    #[test]
    fn rutas_no_validas_o_con_enlaces_son_links() {
        let t = TempDir::new();
        let d = t.path();
        for p in ["x\\algo.txt", "a/../b", "a/./b", ""] {
            assert_eq!(
                check_components(d, p, false),
                Err(ChangesError::Links),
                "{p}"
            );
        }
        assert_eq!(check_components(d, "a/b.txt", false), Ok(()));
    }

    #[test]
    fn aplicar_con_la_raiz_detached_sucia_o_con_algo_en_curso_no_toca_nada() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "trabajo");
        let verificar = |esperado: ChangesError| {
            let antes = raiz(&r);
            assert_eq!(ap(&t, &r), Err(esperado));
            assert_eq!(antes, raiz(&r));
            assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
            assert!(!r.join("nuevo.txt").exists());
        };
        // Cambio en un archivo con seguimiento, en disco y en el índice.
        put(&r, "mod.txt", b"sucio\n");
        verificar(ChangesError::Dirty);
        g(&r, &["add", "mod.txt"]);
        verificar(ChangesError::Dirty);
        g(&r, &["reset", "-q", "--hard"]);
        // Operaciones en curso.
        let head = salida(&r, &["rev-parse", "HEAD"]);
        let git = r.join(".git");
        std::fs::write(git.join("MERGE_HEAD"), &head).unwrap();
        verificar(ChangesError::InProgress);
        std::fs::remove_file(git.join("MERGE_HEAD")).unwrap();
        std::fs::write(git.join("CHERRY_PICK_HEAD"), &head).unwrap();
        verificar(ChangesError::InProgress);
        std::fs::remove_file(git.join("CHERRY_PICK_HEAD")).unwrap();
        std::fs::create_dir(git.join("rebase-merge")).unwrap();
        verificar(ChangesError::InProgress);
        std::fs::remove_dir(git.join("rebase-merge")).unwrap();
        // HEAD suelto.
        g(&r, &["checkout", "-q", "--detach"]);
        verificar(ChangesError::Detached);
    }

    #[test]
    fn aplicar_con_otra_rama_en_la_raiz_da_branch_changed_sin_tocar_nada() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "trabajo");
        let vista = rama_actual(&r).unwrap(); // la que Danilo vio en la lista
        g(&r, &["checkout", "-q", "-b", "otra-rama"]);
        let antes = raiz(&r);
        let wt_antes = salida(&wt, &["rev-parse", "HEAD"]);
        let hooks = t.path().join("hooks-vacios");
        let res = apply_task(&nadie, &hooks, r.to_str().unwrap(), "tarea", &vista);
        assert_eq!(res, Err(ChangesError::BranchChanged));
        assert_eq!(antes, raiz(&r));
        assert_eq!(wt_antes, salida(&wt, &["rev-parse", "HEAD"]));
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
        assert!(!r.join("nuevo.txt").exists());
    }

    #[test]
    fn still_on_detecta_cambio_de_rama_y_de_head() {
        let t = TempDir::new();
        let (r, _wt) = setup(&t);
        let rama = rama_actual(&r).unwrap();
        let head = salida(&r, &["rev-parse", "HEAD"]).trim().to_string();
        assert_eq!(still_on(&r, &rama, &head), Ok(()));
        // HEAD se movió (un commit nuevo en la misma rama).
        put(&r, "otro.txt", b"o\n");
        commit_all(&r, "otro");
        assert_eq!(still_on(&r, &rama, &head), Err(ChangesError::BranchChanged));
        // Otra rama.
        let head = salida(&r, &["rev-parse", "HEAD"]).trim().to_string();
        g(&r, &["checkout", "-q", "-b", "otra"]);
        assert_eq!(still_on(&r, &rama, &head), Err(ChangesError::BranchChanged));
        // HEAD suelto.
        g(&r, &["checkout", "-q", "--detach"]);
        assert_eq!(
            still_on(&r, "otra", &head),
            Err(ChangesError::BranchChanged)
        );
    }

    #[test]
    fn aplicar_con_la_rama_correcta_hace_el_merge() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "trabajo");
        g(&r, &["checkout", "-q", "-b", "feature/x"]);
        let hooks = t.path().join("hooks-vacios");
        let res = apply_task(&nadie, &hooks, r.to_str().unwrap(), "tarea", "feature/x");
        assert_eq!(res, Ok(Applied { cleaned: true }));
        assert!(r.join("nuevo.txt").exists());
    }

    #[test]
    fn aplicar_con_argumento_de_rama_invalido_no_toca_nada() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "trabajo");
        let antes = raiz(&r);
        let hooks = t.path().join("hooks-vacios");
        let larga = "a".repeat(256);
        for malo in [
            "",
            "ma\nin",
            "ma\u{7}in",
            "x\0y",
            larga.as_str(),
            "no-existe",
        ] {
            let res = apply_task(&nadie, &hooks, r.to_str().unwrap(), "tarea", malo);
            assert_eq!(res, Err(ChangesError::BranchChanged), "{malo:?}");
        }
        assert_eq!(antes, raiz(&r));
        assert!(wt.exists());
    }

    #[test]
    fn aplicar_con_head_suelto_sigue_dando_detached() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "trabajo");
        let vista = rama_actual(&r).unwrap();
        g(&r, &["checkout", "-q", "--detach"]);
        let hooks = t.path().join("hooks-vacios");
        let res = apply_task(&nadie, &hooks, r.to_str().unwrap(), "tarea", &vista);
        assert_eq!(res, Err(ChangesError::Detached));
    }

    #[test]
    fn aplicar_con_la_rama_de_la_tarea_en_la_raiz_da_branch() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        g(&wt, &["checkout", "-q", "--detach"]);
        g(&r, &["checkout", "-q", "worktree-tarea"]);
        assert_eq!(ap(&t, &r), Err(ChangesError::Branch));
        assert!(wt.exists());
    }

    #[test]
    fn aplicar_una_rama_sin_commits_es_empty() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        let antes = raiz(&r);
        assert_eq!(ap(&t, &r), Err(ChangesError::Empty));
        assert_eq!(antes, raiz(&r));
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn aplicar_con_conflicto_lo_aborta_y_la_raiz_queda_igual() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "mod.txt", b"de la tarea\n");
        put(&wt, "otro.txt", b"o\n");
        commit_all(&wt, "tarea");
        put(&r, "mod.txt", b"de la raiz\n");
        commit_all(&r, "raiz");
        let antes = raiz(&r);
        assert_eq!(ap(&t, &r), Err(ChangesError::Conflict));
        assert_eq!(antes, raiz(&r));
        assert_eq!(leer(&r.join("mod.txt")), "de la raiz\n");
        assert!(!r.join("otro.txt").exists());
        assert!(!r.join(".git/MERGE_HEAD").exists());
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
        assert_eq!(leer(&wt.join("mod.txt")), "de la tarea\n");
    }

    #[test]
    fn aplicar_con_la_tarea_viva_es_busy() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "trabajo");
        let hooks = t.path().join("h");
        let viva = |d: &Path| same_path(d, &wt);
        let res = apply_task(
            &viva,
            &hooks,
            r.to_str().unwrap(),
            "tarea",
            &rama_actual(&r).unwrap(),
        );
        assert_eq!(res, Err(ChangesError::Busy));
        assert!(!r.join("nuevo.txt").exists() && wt.exists());
    }

    #[test]
    fn aplicar_slug_invalido_o_worktree_inexistente() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        identidad(&r);
        let hooks = t.path().join("h");
        let p = r.to_str().unwrap();
        assert_eq!(
            apply_task(&nadie, &hooks, p, "../x", "main"),
            Err(ChangesError::Slug)
        );
        assert_eq!(
            apply_task(&nadie, &hooks, p, "otra", "main"),
            Err(ChangesError::NoWorktree)
        );
    }

    #[test]
    fn aplicar_no_ejecuta_los_hooks_del_repo() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "trabajo");
        let (marca, marca_ctl) = (t.path().join("marca"), t.path().join("marca-control"));
        let hook = |m: &Path| {
            format!(
                "#!/bin/sh\necho x > '{}'\n",
                m.to_string_lossy().replace('\\', "/")
            )
        };
        let dir = r.join(".git").join("hooks");
        std::fs::create_dir_all(&dir).unwrap();
        let nombres = ["reference-transaction", "post-merge", "pre-merge-commit"];
        for n in nombres {
            std::fs::write(dir.join(n), hook(&marca_ctl)).unwrap();
        }
        g(&r, &["branch", "control"]); // sin aislar, git SÍ ejecuta el hook
        assert!(
            marca_ctl.exists(),
            "el hook de control no corrió: test vacío"
        );
        for n in nombres {
            std::fs::write(dir.join(n), hook(&marca)).unwrap();
        }
        assert_eq!(ap(&t, &r), Ok(Applied { cleaned: true }));
        assert!(!marca.exists(), "se ejecutó un hook del repo");
        assert_eq!(padres(&r), 2);
    }

    #[cfg(windows)]
    #[test]
    fn aplicar_si_la_limpieza_falla_el_merge_ya_esta_hecho() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"n\n");
        put(&wt, "sub/abierto.txt", b"a\n");
        commit_all(&wt, "trabajo");
        let abierto = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(wt.join("sub/abierto.txt"))
            .unwrap();
        assert_eq!(ap(&t, &r), Ok(Applied { cleaned: false }));
        assert_eq!(padres(&r), 2);
        assert_eq!(leer(&r.join("nuevo.txt")), "n\n");
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
        drop(abierto);
        desc(&t, &r, "tarea").unwrap(); // después se puede descartar
        assert!(!wt.exists() && !ramas(&r).contains("worktree-tarea"));
    }

    /// Tarea ya aplicada cuya limpieza falló: la carpeta queda a medias, SIN su `.git`
    /// (el worktree deja de ser uno). `audit_start` se apoya en eso para no auditarla.
    #[cfg(windows)]
    #[test]
    fn aplicar_con_limpieza_fallida_deja_el_worktree_sin_su_git() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"n\n");
        put(&wt, "sub/abierto.txt", b"a\n");
        commit_all(&wt, "trabajo");
        let abierto = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(wt.join("sub/abierto.txt"))
            .unwrap();
        assert_eq!(ap(&t, &r), Ok(Applied { cleaned: false }));
        assert!(wt.exists() && !wt.join(".git").exists());
        drop(abierto);
    }

    /// El archivo trabado está en `.aaa/` (ordena antes que `.git`, como `.claude/`, en el orden en que
    /// `remove_dir_all` recorre; `.claude/` no sirve: aplicar lo rechaza): igual falta el `.git`.
    #[cfg(windows)]
    #[test]
    fn aplicar_con_archivo_trabado_antes_de_git_tambien_deja_el_worktree_sin_su_git() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"n\n");
        put(&wt, ".aaa/abierto.txt", b"a\n");
        commit_all(&wt, "trabajo");
        let abierto = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(wt.join(".aaa/abierto.txt"))
            .unwrap();
        assert_eq!(ap(&t, &r), Ok(Applied { cleaned: false }));
        assert!(wt.exists());
        assert!(!wt.join(".git").is_file(), "audit_start daría task_gone");
        drop(abierto);
        desc(&t, &r, "tarea").unwrap();
        assert!(!wt.exists());
    }

    /// Repo con una rama de la tarea que agrega `nuevo.txt` (un commit en el worktree).
    fn con_trabajo(t: &TempDir) -> (PathBuf, PathBuf) {
        let (r, wt) = setup(t);
        identidad(&r);
        put(&wt, "nuevo.txt", b"n\n");
        commit_all(&wt, "trabajo");
        (r, wt)
    }

    /// Nada cambió: la raíz, el worktree y la rama siguen como estaban.
    fn intacto(r: &Path, wt: &Path, antes: &(String, String, String, String)) {
        assert_eq!(antes, &raiz(r));
        assert!(!r.join("nuevo.txt").exists() || leer(&r.join("nuevo.txt")) != "n\n");
        assert!(wt.exists() && ramas(r).contains("worktree-tarea"));
        assert!(!r.join(".git/MERGE_HEAD").exists());
    }

    #[test]
    fn aplicar_si_el_merge_falla_al_firmar_la_raiz_queda_igual() {
        let t = TempDir::new();
        let (r, wt) = con_trabajo(&t);
        g(&r, &["config", "commit.gpgsign", "true"]);
        g(&r, &["config", "gpg.format", "ssh"]); // firma por ssh con una clave que no existe
        g(&r, &["config", "user.signingkey", "no-existe-xyz.pub"]);
        let antes = raiz(&r);
        assert_eq!(ap(&t, &r), Err(ChangesError::GitError));
        intacto(&r, &wt, &antes);
        assert!(!r.join("nuevo.txt").exists());
        assert_eq!(
            salida(&r, &["status", "--porcelain", "-uall", "--", "nuevo.txt"]),
            ""
        );
    }

    #[test]
    fn aplicar_sin_identidad_es_git_identity_y_no_toca_nada() {
        let t = TempDir::new();
        let (r, wt) = con_trabajo(&t);
        g(&r, &["config", "user.name", ""]);
        let antes = raiz(&r);
        assert_eq!(ap(&t, &r), Err(ChangesError::GitIdentity));
        intacto(&r, &wt, &antes);
        assert!(!r.join("nuevo.txt").exists());
    }

    #[test]
    fn aplicar_no_pisa_un_archivo_sin_seguimiento_de_la_raiz() {
        let t = TempDir::new();
        let (r, wt) = con_trabajo(&t);
        put(&r, "nuevo.txt", b"de Danilo\n");
        let antes = raiz(&r);
        assert_eq!(ap(&t, &r), Err(ChangesError::WouldOverwrite));
        assert_eq!(antes, raiz(&r));
        assert_eq!(leer(&r.join("nuevo.txt")), "de Danilo\n");
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn aplicar_no_pisa_un_archivo_ignorado_de_la_raiz() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, ".gitignore", b".env\n");
            commit_all(r, "ignore");
        });
        identidad(&r);
        put(&wt, ".env", b"de la tarea\n");
        g(&wt, &["add", "-f", ".env"]);
        commit_all(&wt, "env");
        put(&r, ".env", b"secreto de Danilo\n");
        let antes = raiz(&r);
        assert_eq!(ap(&t, &r), Err(ChangesError::WouldOverwrite));
        assert_eq!(antes, raiz(&r));
        assert_eq!(leer(&r.join(".env")), "secreto de Danilo\n");
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn aplicar_no_escribe_a_traves_de_una_junction_de_la_raiz() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "x/algo.txt", b"a\n");
        commit_all(&wt, "x");
        let fuera = t.path().join("fuera");
        std::fs::create_dir_all(&fuera).unwrap();
        if !junction(&r.join("x"), &fuera) {
            eprintln!("no se pudo crear la junction: test omitido");
            return;
        }
        let antes = raiz(&r);
        assert_eq!(ap(&t, &r), Err(ChangesError::Links));
        assert_eq!(antes, raiz(&r));
        assert!(
            !fuera.join("algo.txt").exists(),
            "git escribió afuera del proyecto"
        );
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn aplicar_no_borra_un_archivo_ignorado_que_la_rama_convierte_en_carpeta() {
        let t = TempDir::new();
        let (r, wt) = setup_with(&t, |r| {
            put(r, ".gitignore", b".env\n");
            commit_all(r, "ignora");
        });
        identidad(&r);
        put(&wt, ".env/x", b"x\n");
        g(&wt, &["add", "-f", ".env/x"]);
        commit_all(&wt, "carpeta");
        put(&r, ".env", b"secreto de Danilo\n");
        let antes = raiz(&r);
        assert_eq!(ap(&t, &r), Err(ChangesError::WouldOverwrite));
        assert_eq!(antes, raiz(&r));
        assert_eq!(leer(&r.join(".env")), "secreto de Danilo\n");
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn aplicar_rechaza_rutas_con_barra_invertida() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        let fuera = t.path().join("fuera");
        std::fs::create_dir_all(&fuera).unwrap();
        if !junction(&r.join("x"), &fuera) {
            eprintln!("no se pudo crear la junction: test omitido");
            return;
        }
        // Entrada de árbol `x\algo.txt`: un solo componente para git con protectNTFS=false.
        let src = t.path().join("blob.txt");
        std::fs::write(&src, b"a\n").unwrap();
        let sha = git_out(&wt, &["hash-object", "-w", "--", src.to_str().unwrap()]).unwrap();
        let sha = String::from_utf8_lossy(&sha).trim().to_string();
        let ci = format!("100644,{sha},x\\algo.txt");
        let ok = run(git_command(&wt).args([
            "-c",
            "core.protectNTFS=false",
            "update-index",
            "--add",
            "--cacheinfo",
            &ci,
        ]))
        .map(|o| o.status.success())
        .unwrap_or(false);
        if !ok {
            eprintln!("git no deja crear la entrada: test omitido");
            return;
        }
        g(&wt, &["commit", "-q", "-m", "barra"]);
        // Windows lee `x\algo.txt` como `x/algo.txt`: con ese archivo no figura como borrado.
        // Ignorado, para que tampoco cuente como archivo sin seguimiento.
        put(&r, ".git/info/exclude", b"x/\n");
        put(&wt, "x/algo.txt", b"a\n");
        let antes = raiz(&r);
        assert_eq!(ap(&t, &r), Err(ChangesError::Links));
        assert_eq!(antes, raiz(&r));
        assert!(fuera.read_dir().unwrap().next().is_none());
    }

    #[test]
    fn aplicar_con_una_secuencia_en_curso_es_in_progress() {
        let t = TempDir::new();
        let (r, wt) = con_trabajo(&t);
        std::fs::create_dir(r.join(".git").join("sequencer")).unwrap();
        let antes = raiz(&r);
        assert_eq!(ap(&t, &r), Err(ChangesError::InProgress));
        intacto(&r, &wt, &antes);
    }

    /// Deja la raíz con un merge en conflicto (de otra rama, no la de la tarea) y
    /// devuelve (HEAD, sha de la otra rama).
    fn merge_ajeno_en_conflicto(r: &Path) -> (String, String) {
        g(r, &["branch", "ajena"]);
        g(r, &["checkout", "-q", "ajena"]);
        put(r, "mod.txt", b"de la ajena\n");
        commit_all(r, "ajena");
        g(r, &["checkout", "-q", "-"]);
        put(r, "mod.txt", b"de la raiz\n");
        commit_all(r, "raiz");
        let _ = git_command(r).args(["merge", "-q", "ajena"]).output();
        assert!(r.join(".git/MERGE_HEAD").exists());
        (
            salida(r, &["rev-parse", "HEAD"]),
            salida(r, &["rev-parse", "MERGE_HEAD"]),
        )
    }

    #[test]
    fn solo_se_aborta_el_merge_propio() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        identidad(&r);
        let hooks = t.path().join("h");
        let (head, ajena) = merge_ajeno_en_conflicto(&r);
        let (head, ajena) = (head.trim(), ajena.trim());
        // MERGE_HEAD no es el sha de nuestra rama: no se aborta nada.
        let otro = "0".repeat(40);
        assert_eq!(
            after_failed_merge(&r, &hooks, head, &otro),
            ChangesError::InProgress
        );
        assert!(r.join(".git/MERGE_HEAD").exists());
        // Si lo es, se aborta y la raíz queda como estaba.
        assert_eq!(
            after_failed_merge(&r, &hooks, head, ajena),
            ChangesError::Conflict
        );
        assert!(!r.join(".git/MERGE_HEAD").exists());
        assert_eq!(leer(&r.join("mod.txt")), "de la raiz\n");
        assert_eq!(salida(&r, &["status", "--porcelain", "-uno"]), "");
    }

    #[test]
    fn si_la_raiz_no_vuelve_a_como_estaba_se_avisa_fuerte() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        identidad(&r);
        let hooks = t.path().join("h");
        let head = salida(&r, &["rev-parse", "HEAD"]).trim().to_string();
        let sha = "1".repeat(40);
        // Un cambio sin guardar en el disco que `reset --merge` conserva: queda sucia.
        put(&r, "mod.txt", b"cambio de Danilo\n");
        let res = after_failed_merge(&r, &hooks, &head, &sha);
        assert_eq!(res, ChangesError::RootDirtyAfterError);
        assert_eq!(leer(&r.join("mod.txt")), "cambio de Danilo\n");
        // Lo que dejó un merge muerto (índice y archivo cambiados, sin MERGE_HEAD) se
        // deshace con `reset --merge` a HEAD de antes.
        g(&r, &["checkout", "--", "mod.txt"]);
        put(&r, "mod.txt", b"a medio mergear\n");
        g(&r, &["add", "mod.txt"]);
        assert_eq!(
            after_failed_merge(&r, &hooks, &head, &sha),
            ChangesError::GitError
        );
        assert_eq!(leer(&r.join("mod.txt")), "1\n2\n3\n");
        assert_eq!(salida(&r, &["status", "--porcelain", "-uno"]), "");
        // HEAD no es el de antes: tampoco se "arregla" a ciegas.
        g(&r, &["checkout", "--", "mod.txt"]);
        put(&r, "otro.txt", b"o\n");
        commit_all(&r, "movido");
        let res = after_failed_merge(&r, &hooks, &head, &sha);
        assert_eq!(res, ChangesError::RootDirtyAfterError);
        // Sin merge a medias y limpia: es un fallo común de git.
        let head2 = salida(&r, &["rev-parse", "HEAD"]).trim().to_string();
        assert_eq!(
            after_failed_merge(&r, &hooks, &head2, &sha),
            ChangesError::GitError
        );
    }

    #[test]
    fn la_rama_sobrante_no_se_borra_si_esta_en_uso() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        g(&r, &["checkout", "-q", "-b", "worktree-uso"]);
        assert_eq!(desc(&t, &r, "uso"), Err(ChangesError::Branch));
        assert!(ramas(&r).contains("worktree-uso"));
    }

    // ---- worktree atado a su propio repo (T4.5) ----

    /// Reescribe el `.git` del worktree como lo haría un agente: `gitdir: <destino>`.
    fn apuntar_git(wt: &Path, destino: &Path) {
        let ruta = destino.to_str().unwrap().replace('\\', "/");
        std::fs::write(wt.join(".git"), format!("gitdir: {ruta}\n")).unwrap();
    }

    /// HEAD y estado completo de la raíz.
    fn estado_raiz(r: &Path) -> (String, String) {
        (
            salida(r, &["rev-parse", "HEAD"]),
            salida(r, &["status", "--porcelain"]),
        )
    }

    #[test]
    fn git_hacia_la_raiz_no_es_tarea_y_la_raiz_no_cambia() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        put(&wt, "mod.txt", b"1\nDOS\n3\n");
        put(&wt, "nuevo.txt", b"n\n");
        assert!(locate(r.to_str().unwrap(), "tarea").is_ok());
        apuntar_git(&wt, &r.join(".git"));
        let antes = (estado_raiz(&r), raiz(&r), ramas(&r));
        let p = r.to_str().unwrap();
        assert_eq!(locate(p, "tarea").err(), Some(ChangesError::NoWorktree));
        assert_eq!(ap(&t, &r), Err(ChangesError::NoWorktree));
        assert_eq!(rej(&t, &r, "mod.txt"), Err(ChangesError::NoWorktree));
        assert_eq!(rej(&t, &r, "nuevo.txt"), Err(ChangesError::NoWorktree));
        assert_eq!(antes, (estado_raiz(&r), raiz(&r), ramas(&r)));
        // Descartar no corre git en el worktree: sigue funcionando.
        desc(&t, &r, "tarea").unwrap();
        assert!(!wt.exists() && !ramas(&r).contains("worktree-tarea"));
    }

    #[test]
    fn git_hacia_otro_worktree_del_mismo_repo_no_es_tarea() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        g(
            &r,
            &[
                "worktree",
                "add",
                "-q",
                ".claude/worktrees/otra",
                "-b",
                "worktree-otra",
            ],
        );
        let p = r.to_str().unwrap();
        assert!(locate(p, "otra").is_ok());
        put(&wt, "nuevo.txt", b"n\n");
        apuntar_git(&wt, &r.join(".git").join("worktrees").join("otra"));
        let antes = estado_raiz(&r);
        assert_eq!(locate(p, "tarea").err(), Some(ChangesError::NoWorktree));
        assert_eq!(rej(&t, &r, "nuevo.txt"), Err(ChangesError::NoWorktree));
        assert_eq!(antes, estado_raiz(&r));
        // La otra tarea sigue intacta y la dañada se descarta.
        assert!(locate(p, "otra").is_ok());
        desc(&t, &r, "tarea").unwrap();
        assert!(!wt.exists() && ramas(&r).contains("worktree-otra"));
    }

    /// Con rutas relativas (`worktree add --relative-paths`, git 2.48+) la tarea se rechaza
    /// y se aplica normalmente.
    #[test]
    fn worktree_con_rutas_relativas_se_rechaza_y_se_aplica() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        identidad(&r);
        g(&r, &["worktree", "remove", "--force", wt.to_str().unwrap()]);
        g(&r, &["branch", "-D", "worktree-tarea"]);
        let out = git_command(&r)
            .args([
                "worktree",
                "add",
                "-q",
                "--relative-paths",
                ".claude/worktrees/tarea",
                "-b",
                "worktree-tarea",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "este git no soporta `worktree add --relative-paths` (hace falta 2.48 o mas)"
        );
        put(&wt, "nuevo.txt", b"n\n");
        put(&wt, "mod.txt", b"1\nDOS\n3\n");
        rej(&t, &r, "nuevo.txt").unwrap();
        assert!(!wt.join("nuevo.txt").exists());
        ap(&t, &r).unwrap();
        assert_eq!(leer(&r.join("mod.txt")), "1\nDOS\n3\n");
    }

    #[test]
    fn git_hacia_una_carpeta_inventada_no_es_tarea() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let falsa = t.path().join("falsa");
        std::fs::create_dir_all(&falsa).unwrap();
        apuntar_git(&wt, &falsa);
        assert_eq!(
            locate(r.to_str().unwrap(), "tarea").err(),
            Some(ChangesError::NoWorktree)
        );
    }

    /// Si falla el borrado de la carpeta, la entrada sigue bloqueada (un `prune` no se la
    /// lleva) y reintentar completa. Falla si `worktree unlock` vuelve a ir ANTES de borrar.
    #[test]
    fn descartar_con_un_archivo_abierto_deja_la_entrada_bloqueada_y_reintentar_completa() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        g(
            &r,
            &[
                "worktree",
                "lock",
                "--reason",
                "claude",
                wt.to_str().unwrap(),
            ],
        );
        put(&wt, "abierto.txt", b"x\n");
        let handle = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(wt.join("abierto.txt"))
            .unwrap();
        assert_eq!(desc(&t, &r, "tarea"), Err(ChangesError::GitError));
        assert!(salida(&r, &["worktree", "list", "--porcelain"]).contains("locked"));
        assert!(wt.exists() && ramas(&r).contains("worktree-tarea"));
        drop(handle);
        desc(&t, &r, "tarea").unwrap();
        assert!(!wt.exists() && !ramas(&r).contains("worktree-tarea"));
        assert!(!salida(&r, &["worktree", "list", "--porcelain"]).contains("tarea"));
    }
}
