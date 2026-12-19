//! Cambios de un worktree de tarea respecto de su base. Solo lectura: nada de
//! acá escribe en el repo ni en el worktree. Sin contenido de archivos en logs ni
//! en errores.

use super::guard::check_programs;
use crate::agents::command::is_valid_slug;
use crate::projects::{self, ProjectError, canonical, git_command, git_common_dir, run, same_path};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Tope de archivos que se devuelven al front.
pub(super) const MAX_FILES: usize = 2000;
/// Un archivo sin seguimiento más grande que esto no se cuenta (`additions: null`).
pub(super) const MAX_TEXT: u64 = 1024 * 1024;
/// Bytes que se miran buscando un NUL para decidir si es binario.
pub(super) const SNIFF: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Added,
    Modified,
    Deleted,
}

/// Un archivo cambiado: `path` relativo al worktree, con `/`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChangedFile {
    pub path: String,
    pub status: Status,
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
    pub binary: bool,
}

/// Respuesta de `changes_list`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Changes {
    pub base: String,
    pub files: Vec<ChangedFile>,
    pub truncated: bool,
    /// Rama actual de la raíz (sin `refs/heads/`); `None` con HEAD suelto. Es la rama a la
    /// que `changes_apply` aplicaría: la UI la muestra y la manda de vuelta para verificarla.
    pub root_branch: Option<String>,
}

/// Por qué no se pudo listar. Códigos fijos: el mensaje de git nunca sale.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChangesError {
    Project {
        error: ProjectError,
    },
    Slug,
    /// Ruta de archivo que no es una de las cambiadas (o mal formada).
    File,
    /// La raíz está en HEAD suelto (sin rama donde aplicar).
    Detached,
    /// La raíz tiene un merge, cherry-pick, revert o rebase sin terminar.
    InProgress,
    /// La raíz tiene cambios en archivos con seguimiento.
    Dirty,
    /// El worktree tiene cambios sin commitear (temporal: T4.3c2 los commitea).
    Uncommitted,
    /// La config local de git define programas que se ejecutarían (filtros, merge drivers,
    /// firma, includes...): se listan los nombres de clave, nunca los valores.
    GitPrograms {
        keys: Vec<String>,
    },
    /// Algo que entraría al merge está bajo `.claude/` (primeras rutas, con tope).
    ClaudeDir {
        paths: Vec<String>,
    },
    /// La rama de la tarea no tiene commits respecto de la base.
    Empty,
    /// El merge tuvo conflictos y se abortó.
    Conflict,
    /// Falta `user.name` o `user.email`: el merge no puede crear su commit.
    GitIdentity,
    /// La rama trae una ruta que pasa por un enlace (junction o symlink) de la raíz.
    Links,
    /// La rama trae un archivo que Danilo tiene sin seguimiento o ignorado en la raíz.
    WouldOverwrite,
    /// El merge falló y la raíz no volvió a como estaba: la UI tiene que avisar fuerte.
    RootDirtyAfterError,
    /// La rama actual de la raíz no es la que Danilo vio al confirmar (o el dato no es válido).
    BranchChanged,
    /// La rama del worktree no es exactamente `worktree-<slug>` (o está en HEAD suelto).
    Branch,
    /// La tarea sigue viva (su `claude` no cerró): las acciones esperan a que termine.
    Busy,
    /// Otra acción (aplicar, descartar o rechazar) está corriendo sobre este proyecto: no se
    /// tocó nada, se puede reintentar.
    ProjectBusy,
    /// El diff de un archivo pasa el tope de tamaño o de cantidad de bloques.
    TooLarge,
    /// El bloque pedido no está en el diff actual del archivo (o ya no se puede revertir).
    Hunk,
    NoWorktree,
    GitError,
    GitMissing,
}

impl From<ProjectError> for ChangesError {
    fn from(error: ProjectError) -> Self {
        match error {
            ProjectError::GitMissing => ChangesError::GitMissing,
            ProjectError::GitError { .. } => ChangesError::GitError,
            error => ChangesError::Project { error },
        }
    }
}

/// Corre git (siempre por `git_command`) y devuelve la salida cruda si salió bien.
/// `--no-optional-locks`: ni siquiera el refresco opcional del índice.
pub(super) fn git_out(dir: &Path, args: &[&str]) -> Result<Vec<u8>, ChangesError> {
    // `GIT_NO_LAZY_FETCH`: un clon parcial no baja blobs por la red.
    let out = run(git_command(dir)
        .env("GIT_NO_LAZY_FETCH", "1")
        .arg("--no-optional-locks")
        .args(args))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(ChangesError::GitError)
    }
}

pub(super) fn is_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Busca en `worktree list --porcelain -z` la entrada cuya ruta canónica es
/// `expected` y devuelve su HEAD. Con `-z` cada campo termina en NUL y cada
/// registro en un campo vacío; las rutas salen sin comillas.
fn worktree_head(root: &Path, expected: &Path) -> Result<String, ChangesError> {
    let out = git_out(root, &["worktree", "list", "--porcelain", "-z"])?;
    find_worktree(&out, expected).ok_or(ChangesError::NoWorktree)
}

/// Esas rutas salen de `.git/worktrees/<id>/gitdir`, que otro proceso local puede
/// editar: antes de tocar el disco se exige forma de ruta de disco (una UNC
/// abriría SMB/NTLM) y que el último componente sea el del worktree buscado.
fn find_worktree(out: &[u8], expected: &Path) -> Option<String> {
    let name = expected.file_name()?.to_str()?;
    let (mut path, mut head): (Option<PathBuf>, Option<String>) = (None, None);
    let mut found = None;
    let mut check = |p: Option<PathBuf>, h: Option<String>| {
        if let (Some(p), Some(h)) = (p, h)
            && is_sha(&h)
            && projects::check_shape(&p).is_ok()
            && p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
            && canonical(&p).is_ok_and(|c| same_path(&c, expected))
        {
            found = Some(h);
        }
    };
    for field in out.split(|b| *b == 0) {
        if field.is_empty() {
            check(path.take(), head.take());
        } else if let Some(p) = field.strip_prefix(b"worktree ") {
            // Ruta no UTF-8: la entrada se ignora.
            path = std::str::from_utf8(p).ok().map(PathBuf::from);
        } else if let Some(h) = field.strip_prefix(b"HEAD ") {
            head = std::str::from_utf8(h).ok().map(str::to_string);
        }
    }
    check(path, head);
    found
}

/// Campos separados por NUL, SIN filtrar (si no, los pares se desfasan). Se saca
/// solo el vacío final que deja el último NUL.
pub(super) fn fields(out: &[u8]) -> Vec<&[u8]> {
    let mut v: Vec<&[u8]> = out.split(|b| *b == 0).collect();
    if v.last().is_some_and(|f| f.is_empty()) {
        v.pop();
    }
    v
}

pub(super) fn utf8(b: &[u8]) -> Option<&str> {
    std::str::from_utf8(b).ok().filter(|s| !s.is_empty())
}

type Stat = (Option<u32>, Option<u32>, bool);

/// `numstat -z --no-renames`: `<altas>\t<bajas>\t<ruta>`; `-` en binarios. Cada
/// campo se basta solo: uno inválido se descarta sin afectar a los demás.
fn parse_numstat(out: &[u8]) -> BTreeMap<String, Stat> {
    let mut map = BTreeMap::new();
    for t in fields(out).into_iter().filter_map(utf8) {
        let mut it = t.splitn(3, '\t');
        if let (Some(a), Some(d), Some(p)) = (it.next(), it.next(), it.next())
            && !p.is_empty()
        {
            map.insert(p.to_string(), (a.parse().ok(), d.parse().ok(), a == "-"));
        }
    }
    map
}

/// `name-status -z --no-renames`: pares `<letra>`, `<ruta>`. Se recorre de a
/// pares sobre los campos crudos; si cualquiera de los dos no es texto válido o
/// está vacío, se descarta el par entero y el siguiente sigue alineado.
fn parse_name_status(out: &[u8]) -> Vec<(String, Status)> {
    let mut v = Vec::new();
    for pair in fields(out).as_chunks::<2>().0 {
        let (Some(st), Some(p)) = (utf8(pair[0]), utf8(pair[1])) else {
            continue;
        };
        let status = match st.chars().next() {
            Some('A') => Status::Added,
            Some('D') => Status::Deleted,
            _ => Status::Modified,
        };
        v.push((p.to_string(), status));
    }
    v
}

/// Líneas y binario de un archivo sin seguimiento. Solo archivos comunes (un
/// enlace no se sigue). `(None, true)` si hay un NUL en los primeros 8 KB;
/// `(None, false)` si pesa más de 1 MB o no se pudo leer.
fn count_untracked(worktree: &Path, rel: &str) -> (Option<u32>, bool) {
    if !Path::new(rel)
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return (None, false);
    }
    let full = worktree.join(rel);
    let Ok(meta) = std::fs::symlink_metadata(&full) else {
        return (None, false);
    };
    if !meta.is_file() {
        return (None, false);
    }
    let Ok(file) = std::fs::File::open(&full) else {
        return (None, false);
    };
    let mut buf = Vec::new();
    if file.take(MAX_TEXT + 1).read_to_end(&mut buf).is_err() {
        return (None, false);
    }
    if buf[..buf.len().min(SNIFF)].contains(&0) {
        return (None, true);
    }
    if buf.len() as u64 > MAX_TEXT {
        return (None, false);
    }
    let nl = buf.iter().filter(|b| **b == b'\n').count();
    let extra = usize::from(buf.last().is_some_and(|b| *b != b'\n'));
    (u32::try_from(nl + extra).ok(), false)
}

/// Proyecto, slug y worktree ya verificados, y la base de la tarea.
pub(crate) struct Located {
    /// Ruta canónica del worktree.
    pub worktree: PathBuf,
    pub base: String,
    /// Raíz canónica del proyecto.
    pub root: PathBuf,
}

/// Re-valida proyecto, slug y worktree, y calcula la base. Lo comparten
/// `changes_list` y `changes_file`: las mismas validaciones para los dos.
pub(crate) fn locate(path: &str, slug: &str) -> Result<Located, ChangesError> {
    let (mut loc, wt_head) = locate_dir(path, slug)?;
    // Un worktree vivo tiene `<wt>\.git` como ARCHIVO. Sin él (una limpieza que falló a
    // mitad) git, parado en esa carpeta, sube hasta el repo principal y operaría sobre
    // la raíz del cliente: esa carpeta ya no es una tarea y solo queda Descartar.
    if !std::fs::symlink_metadata(loc.worktree.join(".git")).is_ok_and(|m| m.is_file()) {
        return Err(ChangesError::NoWorktree);
    }
    // Que `.git` sea un archivo no alcanza: puede decir `gitdir: <raíz>/.git` (git operaría
    // sobre el índice y la rama de la raíz) o apuntar al worktree de otra tarea.
    check_bound(&loc)?;
    // Antes de cualquier git sobre el árbol de trabajo (diff, status, restore, add):
    // los filtros y programas de la config local se ejecutarían. `locate_dir` (descartar)
    // no frena: Danilo siempre puede descartar.
    check_programs(&[&loc.root, &loc.worktree])?;
    let base_out = git_out(&loc.root, &["merge-base", "HEAD", &wt_head])?;
    let base = String::from_utf8_lossy(&base_out).trim().to_string();
    if !is_sha(&base) {
        return Err(ChangesError::GitError);
    }
    loc.base = base;
    Ok(loc)
}

/// El `.git` del worktree tiene que apuntar a SU propia carpeta de administración,
/// `<git-common-dir>/worktrees/<id>`, y esa carpeta tiene que apuntar de vuelta a este
/// `.git` (su archivo `gitdir`, que escribe `git worktree add`). Los dos sentidos juntos:
/// un `.git` reescrito hacia la raíz (`<raíz>/.git`, cuyo padre no es `worktrees`), hacia una
/// carpeta inventada o hacia el worktree de otra tarea (su `gitdir` vuelve a OTRO `.git`)
/// no pasan. Se da `no_worktree`: la carpeta deja de ser una tarea y solo queda Descartar,
/// que no corre git ahí.
fn check_bound(loc: &Located) -> Result<(), ChangesError> {
    let out = git_out(
        &loc.worktree,
        &["rev-parse", "--path-format=absolute", "--git-dir"],
    )
    .map_err(|e| match e {
        ChangesError::GitError => ChangesError::NoWorktree,
        e => e,
    })?;
    let text = std::str::from_utf8(&out).map_err(|_| ChangesError::NoWorktree)?;
    let admin = Path::new(text.trim_end_matches(['\r', '\n']));
    projects::check_shape(admin).map_err(|_| ChangesError::NoWorktree)?;
    let admin = canonical(admin).map_err(|_| ChangesError::NoWorktree)?;
    let common = git_common_dir(&loc.root)?;
    let admin_parent = admin.parent().ok_or(ChangesError::NoWorktree)?;
    if !canonical(&common.join("worktrees")).is_ok_and(|w| same_path(&w, admin_parent)) {
        return Err(ChangesError::NoWorktree);
    }
    let back =
        std::fs::read_to_string(admin.join("gitdir")).map_err(|_| ChangesError::NoWorktree)?;
    let back = Path::new(back.trim_end_matches(['\r', '\n']));
    // Con `worktree.useRelativePaths` (git 2.48 o más) la vuelta es relativa a la carpeta
    // de administración.
    let back = if back.is_relative() {
        admin.join(back)
    } else {
        back.to_path_buf()
    };
    projects::check_shape(&back).map_err(|_| ChangesError::NoWorktree)?;
    let mine = loc.worktree.join(".git");
    if !canonical(&back).is_ok_and(|b| same_path(&b, &mine)) {
        return Err(ChangesError::NoWorktree);
    }
    // El repo al que pertenece el worktree (su `commondir`) tiene que ser el de la raíz:
    // cierra un `commondir` reescrito hacia otro repo.
    let out = git_out(
        &loc.worktree,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .map_err(|_| ChangesError::NoWorktree)?;
    let text = std::str::from_utf8(&out).map_err(|_| ChangesError::NoWorktree)?;
    let wt_common = Path::new(text.trim_end_matches(['\r', '\n']));
    projects::check_shape(wt_common).map_err(|_| ChangesError::NoWorktree)?;
    if canonical(wt_common).is_ok_and(|c| same_path(&c, &common)) {
        Ok(())
    } else {
        Err(ChangesError::NoWorktree)
    }
}

/// Lo mismo sin calcular la base (`base` queda vacía), y con el HEAD del worktree:
/// descartar no necesita un ancestro común (una rama huérfana no lo tiene).
pub(super) fn locate_dir(path: &str, slug: &str) -> Result<(Located, String), ChangesError> {
    let project = projects::validate(path)?;
    if !is_valid_slug(slug) {
        return Err(ChangesError::Slug);
    }
    let root = PathBuf::from(&project.path);
    let worktrees = root.join(".claude").join("worktrees");
    let expected = canonical(&worktrees.join(slug)).map_err(|_| ChangesError::NoWorktree)?;
    // Literalmente debajo de `<raíz>\.claude\worktrees` (la raíz ya es canónica):
    // una junction en `.claude` o `worktrees` hace que el canónico caiga afuera.
    if !expected.parent().is_some_and(|p| same_path(p, &worktrees)) {
        return Err(ChangesError::NoWorktree);
    }
    let wt_head = worktree_head(&root, &expected)?;
    let loc = Located {
        worktree: expected,
        base: String::new(),
        root,
    };
    Ok((loc, wt_head))
}

/// Lógica del comando, con el tope como parámetro para poder probarlo.
fn list_changes(path: &str, slug: &str, max: usize) -> Result<Changes, ChangesError> {
    list_at(&locate(path, slug)?, max)
}

/// Rutas y estados de todos los archivos cambiados (sin tope), sin leer el disco.
/// El `bool` marca los archivos sin seguimiento (después se cuentan sus líneas).
pub(super) type Gathered = BTreeMap<String, (ChangedFile, bool)>;

pub(super) fn gather(loc: &Located) -> Result<Gathered, ChangesError> {
    let (expected, base) = (&loc.worktree, &loc.base);
    let diff = |mode: &'static str| {
        git_out(
            expected,
            &[
                "diff",
                mode,
                "-z",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                base,
                "--",
            ],
        )
    };
    let stats = parse_numstat(&diff("--numstat")?);
    let named = parse_name_status(&diff("--name-status")?);
    let others = git_out(
        expected,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )?;

    let mut all: Gathered = BTreeMap::new();
    for (p, status) in named {
        let (additions, deletions, binary) = stats.get(&p).copied().unwrap_or((None, None, false));
        let file = ChangedFile {
            path: p.clone(),
            status,
            additions,
            deletions,
            binary,
        };
        all.insert(p, (file, false));
    }
    // Un repo anidado sin seguimiento sale como `sub/`: no es un archivo.
    for p in fields(&others).into_iter().filter_map(utf8) {
        if p.ends_with('/') {
            continue;
        }
        let file = ChangedFile {
            path: p.to_string(),
            status: Status::Added,
            additions: None,
            deletions: None,
            binary: false,
        };
        all.entry(p.to_string()).or_insert((file, true));
    }
    Ok(all)
}

/// Rama actual de la raíz sin `refs/heads/`, o `None` si HEAD está suelto (o apunta a algo
/// que no es una rama). Solo lectura: `symbolic-ref` no toca el árbol ni el índice.
pub(super) fn current_branch(root: &Path) -> Result<Option<String>, ChangesError> {
    let out = run(git_command(root).args(["symbolic-ref", "-q", "HEAD"]))?;
    match out.status.code() {
        Some(0) => {
            let full = String::from_utf8_lossy(&out.stdout).trim().to_string();
            Ok(full.strip_prefix("refs/heads/").map(str::to_string))
        }
        Some(1) => Ok(None),
        _ => Err(ChangesError::GitError),
    }
}

/// La rama es solo un dato para mostrar: si no se puede leer, la lista sale igual sin ella.
fn branch_for_list(root: &Path) -> Option<String> {
    current_branch(root).ok().flatten()
}

/// Lista con tope: solo a los que quedan se les cuentan las líneas del disco.
pub(super) fn list_at(loc: &Located, max: usize) -> Result<Changes, ChangesError> {
    let (expected, base) = (&loc.worktree, loc.base.clone());
    let all = gather(loc)?;
    let truncated = all.len() > max;
    let files = all
        .into_values()
        .take(max)
        .map(|(mut f, untracked)| {
            if untracked {
                (f.additions, f.binary) = count_untracked(expected, &f.path);
                f.deletions = f.additions.map(|_| 0);
            }
            f
        })
        .collect();
    Ok(Changes {
        base,
        files,
        truncated,
        root_branch: branch_for_list(&loc.root),
    })
}

/// Cambios del worktree `.claude/worktrees/<slug>` del proyecto `path`.
#[tauri::command]
pub async fn changes_list(path: String, slug: String) -> Result<Changes, ChangesError> {
    tauri::async_runtime::spawn_blocking(move || list_changes(&path, &slug, MAX_FILES))
        .await
        .map_err(|_| ChangesError::GitError)?
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::projects::testutil::TempDir;
    use serde_json::json;

    pub(crate) fn g(dir: &Path, args: &[&str]) {
        let out = git_command(dir)
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?} falló");
    }

    pub(crate) fn put(dir: &Path, rel: &str, bytes: &[u8]) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    pub(crate) fn commit_all(dir: &Path, msg: &str) {
        g(dir, &["add", "-A"]);
        g(dir, &["commit", "-q", "-m", msg]);
    }

    /// Repo con archivos base commiteados y un worktree `tarea`.
    pub(crate) fn setup(t: &TempDir) -> (PathBuf, PathBuf) {
        setup_with(t, |_| {})
    }

    /// Como `setup`, pero `pre` corre sobre el repo después del commit base y antes
    /// de crear el worktree (debe commitear lo que haga: queda en la base).
    pub(crate) fn setup_with(t: &TempDir, pre: impl Fn(&Path)) -> (PathBuf, PathBuf) {
        let r = t.path().join("repo");
        std::fs::create_dir_all(&r).unwrap();
        g(&r, &["init", "-q"]);
        put(&r, "a.txt", b"uno\ndos\n");
        put(&r, "borrar.txt", b"x\ny\n");
        put(&r, "mod.txt", b"1\n2\n3\n");
        commit_all(&r, "base");
        pre(&r);
        g(
            &r,
            &[
                "worktree",
                "add",
                "-q",
                ".claude/worktrees/tarea",
                "-b",
                "worktree-tarea",
            ],
        );
        let wt = r.join(".claude").join("worktrees").join("tarea");
        (r, wt)
    }

    fn list(r: &Path, slug: &str) -> Result<Changes, ChangesError> {
        list_changes(r.to_str().unwrap(), slug, MAX_FILES)
    }

    fn file<'a>(c: &'a Changes, p: &str) -> &'a ChangedFile {
        c.files.iter().find(|f| f.path == p).expect(p)
    }

    /// Un worktree creado con rutas relativas (`git worktree add --relative-paths`, git 2.48+):
    /// `.git` y `gitdir` son relativos y la tarea sigue siendo tarea.
    #[test]
    fn worktree_con_rutas_relativas_sigue_siendo_tarea() {
        let t = TempDir::new();
        let r = t.path().join("repo");
        std::fs::create_dir_all(&r).unwrap();
        g(&r, &["init", "-q"]);
        put(&r, "a.txt", b"uno\n");
        commit_all(&r, "base");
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
        let wt = r.join(".claude").join("worktrees").join("tarea");
        let gitfile = std::fs::read_to_string(wt.join(".git")).unwrap();
        assert!(gitfile.contains(".."), "el .git no es relativo: {gitfile}");
        put(&wt, "nuevo.txt", b"n\n");
        assert_eq!(list(&r, "tarea").unwrap().files.len(), 1);
    }

    /// Un `commondir` reescrito hacia otro repo deja de ser tarea.
    #[test]
    fn commondir_hacia_otro_repo_no_es_tarea() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        assert!(list(&r, "tarea").is_ok());
        let otro = t.path().join("otro");
        std::fs::create_dir_all(&otro).unwrap();
        g(&otro, &["init", "-q"]);
        let admin = r.join(".git").join("worktrees").join("tarea");
        let ruta = otro.join(".git").to_str().unwrap().replace('\\', "/");
        std::fs::write(admin.join("commondir"), format!("{ruta}\n")).unwrap();
        assert_eq!(list(&r, "tarea").err(), Some(ChangesError::NoWorktree));
        assert!(wt.exists());
    }

    #[test]
    fn sin_cambios_lista_vacia() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        let c = list(&r, "tarea").unwrap();
        assert!(c.files.is_empty() && !c.truncated);
        assert!(is_sha(&c.base));
    }

    #[test]
    fn nuevo_commiteado_modificado_y_borrado() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "src/nuevo.ts", b"a\nb\nc\n");
        commit_all(&wt, "nuevo");
        put(&wt, "mod.txt", b"1\nDOS\n3\n4\n"); // sin commitear
        std::fs::remove_file(wt.join("borrar.txt")).unwrap();
        let c = list(&r, "tarea").unwrap();
        let paths: Vec<_> = c.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["borrar.txt", "mod.txt", "src/nuevo.ts"]);
        let n = file(&c, "src/nuevo.ts");
        assert_eq!(
            (n.status, n.additions, n.deletions),
            (Status::Added, Some(3), Some(0))
        );
        let m = file(&c, "mod.txt");
        assert_eq!(
            (m.status, m.additions, m.deletions),
            (Status::Modified, Some(2), Some(1))
        );
        let b = file(&c, "borrar.txt");
        assert_eq!(
            (b.status, b.additions, b.deletions),
            (Status::Deleted, Some(0), Some(2))
        );
    }

    #[test]
    fn sin_seguimiento_texto_y_binario() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "suelto.txt", b"a\nb");
        put(&wt, "vacio.txt", b"");
        put(&wt, "img.bin", b"ab\0cd");
        let c = list(&r, "tarea").unwrap();
        let s = file(&c, "suelto.txt");
        assert_eq!(
            (s.status, s.additions, s.binary),
            (Status::Added, Some(2), false)
        );
        assert_eq!(file(&c, "vacio.txt").additions, Some(0));
        let b = file(&c, "img.bin");
        assert_eq!((b.additions, b.deletions, b.binary), (None, None, true));
    }

    #[test]
    fn sin_seguimiento_grande_no_se_cuenta() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "grande.txt", &vec![b'a'; MAX_TEXT as usize + 10]);
        let f = list(&r, "tarea").unwrap().files.remove(0);
        assert_eq!((f.additions, f.binary), (None, false));
    }

    #[test]
    fn binario_commiteado_usa_numstat() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "img.png", b"\x89PNG\0\0\0");
        commit_all(&wt, "bin");
        let c = list(&r, "tarea").unwrap();
        let f = file(&c, "img.png");
        assert_eq!((f.additions, f.deletions, f.binary), (None, None, true));
    }

    #[test]
    fn ruta_con_espacio_y_tilde() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "mi carpeta/año (x) 'y'.txt", b"hola\n");
        commit_all(&wt, "raro");
        put(&wt, "otra carpeta/ñandú.txt", b"x\n");
        let c = list(&r, "tarea").unwrap();
        assert_eq!(file(&c, "mi carpeta/año (x) 'y'.txt").additions, Some(1));
        assert_eq!(file(&c, "otra carpeta/ñandú.txt").status, Status::Added);
    }

    #[test]
    fn la_base_es_el_merge_base_no_el_head_de_main() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let base = String::from_utf8(git_out(&r, &["rev-parse", "HEAD"]).unwrap()).unwrap();
        put(&wt, "wt.txt", b"w\n");
        commit_all(&wt, "wt");
        put(&r, "main.txt", b"m\n");
        commit_all(&r, "main avanzó");
        let c = list(&r, "tarea").unwrap();
        assert_eq!(c.base, base.trim());
        let paths: Vec<_> = c.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["wt.txt"]);
    }

    #[test]
    fn slug_invalido() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        for s in ["..\\x", "con", "", "../x", "A"] {
            assert_eq!(list(&r, s), Err(ChangesError::Slug), "{s:?}");
        }
    }

    #[test]
    fn slug_valido_sin_worktree() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        assert_eq!(list(&r, "otra"), Err(ChangesError::NoWorktree));
    }

    #[test]
    fn carpeta_que_no_es_un_worktree_registrado() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        put(&r, ".claude/worktrees/falsa/x.txt", b"x");
        assert_eq!(list(&r, "falsa"), Err(ChangesError::NoWorktree));
    }

    #[test]
    fn proyecto_invalido() {
        let t = TempDir::new();
        let c = list_changes(t.path().to_str().unwrap(), "tarea", MAX_FILES);
        assert!(matches!(c, Err(ChangesError::Project { .. })));
        assert!(matches!(
            list_changes("relativa", "tarea", MAX_FILES),
            Err(ChangesError::Project {
                error: ProjectError::Unsupported
            })
        ));
    }

    #[test]
    fn tope_de_archivos() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        for i in 0..5 {
            put(&wt, &format!("f{i}.txt"), b"x\n");
        }
        let c = list_changes(r.to_str().unwrap(), "tarea", 3).unwrap();
        assert_eq!(c.files.len(), 3);
        assert!(c.truncated);
        let c = list_changes(r.to_str().unwrap(), "tarea", 5).unwrap();
        assert!(!c.truncated && c.files.len() == 5);
    }

    /// Nombre de la rama actual según git (el `init` puede crear `master` o `main`).
    pub(crate) fn rama_actual(r: &Path) -> String {
        let out = git_out(r, &["symbolic-ref", "--short", "HEAD"]).unwrap();
        String::from_utf8(out).unwrap().trim().to_string()
    }

    #[test]
    fn root_branch_con_rama_y_con_head_suelto() {
        let t = TempDir::new();
        let (r, _wt) = setup(&t);
        let c = list(&r, "tarea").unwrap();
        assert_eq!(c.root_branch, Some(rama_actual(&r)));
        g(&r, &["checkout", "-q", "-b", "feature/uno"]);
        let c = list(&r, "tarea").unwrap();
        assert_eq!(c.root_branch.as_deref(), Some("feature/uno"));
        g(&r, &["checkout", "-q", "--detach"]);
        let c = list(&r, "tarea").unwrap();
        assert_eq!(c.root_branch, None);
        assert_eq!(
            serde_json::to_value(&c).unwrap()["root_branch"],
            json!(null)
        );
    }

    #[test]
    fn si_no_se_puede_leer_la_rama_la_lista_sale_sin_ella() {
        let t = TempDir::new();
        let (r, _wt) = setup(&t);
        assert_eq!(branch_for_list(&r), Some(rama_actual(&r)));
        // Una carpeta que no es un repo: `symbolic-ref` falla (ni 0 ni 1).
        let fuera = t.path().join("fuera");
        std::fs::create_dir_all(&fuera).unwrap();
        assert!(current_branch(&fuera).is_err());
        assert_eq!(branch_for_list(&fuera), None);
    }

    #[test]
    fn json_exacto() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "n.txt", b"a\n");
        let c = list(&r, "tarea").unwrap();
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(
            v,
            json!({
                "base": c.base,
                "files": [{"path": "n.txt", "status": "added", "additions": 1,
                           "deletions": 0, "binary": false}],
                "truncated": false,
                "root_branch": rama_actual(&r)
            })
        );
        assert_eq!(
            serde_json::to_value(ChangesError::BranchChanged).unwrap(),
            json!({"kind": "branch_changed"})
        );
        assert_eq!(
            serde_json::to_value(ChangesError::ProjectBusy).unwrap(),
            json!({"kind": "project_busy"})
        );
        assert_eq!(
            serde_json::to_value(ChangesError::NoWorktree).unwrap(),
            json!({"kind": "no_worktree"})
        );
        assert_eq!(
            serde_json::to_value(ChangesError::Project {
                error: ProjectError::NotFound
            })
            .unwrap(),
            json!({"kind": "project", "error": {"kind": "not_found"}})
        );
    }

    #[test]
    fn no_escribe_en_el_repo() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        put(&wt, "n.txt", b"a\n");
        // El índice del worktree se mide ANTES de correr `git status`, que sí lo
        // puede reescribir.
        let dir = git_out(&wt, &["rev-parse", "--absolute-git-dir"]).unwrap();
        let index = PathBuf::from(String::from_utf8(dir).unwrap().trim()).join("index");
        let snap = || {
            (
                std::fs::metadata(&index).unwrap().modified().unwrap(),
                std::fs::read(&index).unwrap(),
            )
        };
        let (m0, c0) = snap();
        list(&r, "tarea").unwrap();
        assert!(snap() == (m0, c0), "el índice cambió");
        let st = |d: &Path| String::from_utf8(git_out(d, &["status", "--porcelain"]).unwrap());
        let antes = st(&wt).unwrap();
        list(&r, "tarea").unwrap();
        assert_eq!(antes, st(&wt).unwrap());
    }

    #[test]
    fn renombrar_da_borrado_mas_agregado() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        g(&wt, &["mv", "a.txt", "b.txt"]);
        let c = list(&r, "tarea").unwrap();
        assert_eq!(file(&c, "a.txt").status, Status::Deleted);
        assert_eq!(file(&c, "b.txt").status, Status::Added);
        assert_eq!(c.files.len(), 2);
    }

    #[test]
    fn repo_anidado_sin_seguimiento_se_ignora() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let sub = wt.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        g(&sub, &["init", "-q"]);
        put(&sub, "x.txt", b"x\n");
        g(&sub, &["add", "x.txt"]);
        g(&sub, &["commit", "-q", "-m", "x"]);
        put(&wt, "real.txt", b"r\n");
        let c = list(&r, "tarea").unwrap();
        let paths: Vec<_> = c.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["real.txt"]);
    }

    #[test]
    fn junction_en_claude_no_vale() {
        let t = TempDir::new();
        let (r, _) = setup(&t);
        let fuera = t.path().join("fuera");
        std::fs::create_dir_all(&fuera).unwrap();
        std::fs::rename(r.join(".claude"), fuera.join(".claude")).unwrap();
        let st = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(r.join(".claude"))
            .arg(fuera.join(".claude"))
            .output();
        if !st.is_ok_and(|o| o.status.success()) {
            eprintln!("no se pudo crear la junction: test omitido");
            return;
        }
        assert_eq!(list(&r, "tarea"), Err(ChangesError::NoWorktree));
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    fn entry(path: &str) -> Vec<u8> {
        format!("worktree {path}\0HEAD {SHA}\0branch refs/heads/x\0\0").into_bytes()
    }

    #[test]
    fn name_status_malformado_no_se_desfasa() {
        assert_eq!(
            parse_name_status(b"M\0\xff\0A\0foo\0"),
            [("foo".to_string(), Status::Added)]
        );
        assert_eq!(
            parse_name_status(b"\0x\0D\0bar\0M\0"),
            [("bar".to_string(), Status::Deleted)]
        );
        assert!(parse_name_status(b"").is_empty());
    }

    #[test]
    fn numstat_malformado_no_se_desfasa() {
        let m = parse_numstat(b"1\t2\t\xff\0\0basura\x003\t4\tok.txt\0-\t-\tb.bin\x001\t1\t\0");
        assert_eq!(m.len(), 2);
        assert_eq!(m["ok.txt"], (Some(3), Some(4), false));
        assert_eq!(m["b.bin"], (None, None, true));
    }

    #[test]
    fn worktree_list_malformado_y_unc() {
        let t = TempDir::new();
        let exp = t.path().join("tarea");
        std::fs::create_dir_all(&exp).unwrap();
        let unc = r"\\host-que-no-existe\share\tarea";
        assert!(projects::check_shape(Path::new(unc)).is_err());
        let mut out = entry(unc);
        out.extend_from_slice(b"worktree \xff\xfe\0HEAD ");
        out.extend_from_slice(SHA.as_bytes());
        out.extend_from_slice(b"\0\0");
        out.extend(entry("otra/carpeta/x"));
        assert_eq!(find_worktree(&out, &exp), None);
        out.extend(entry(&exp.to_string_lossy().replace('\\', "/")));
        assert_eq!(find_worktree(&out, &exp).as_deref(), Some(SHA));
    }

    /// Sin su `.git`, git parado en el worktree falla en vez de subir al repo de la raíz.
    #[test]
    fn sin_git_un_comando_del_worktree_no_sube_a_la_raiz() {
        let t = TempDir::new();
        let (r, wt) = setup(&t);
        let raw = |d: &Path| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(d)
                .args(["rev-parse", "--git-dir"])
                .output()
                .unwrap()
                .status
                .success()
        };
        let ok = |d: &Path| git_out(d, &["rev-parse", "--git-dir"]).is_ok();
        assert!(ok(&wt) && ok(&r));
        std::fs::remove_file(wt.join(".git")).unwrap();
        // Control: sin el techo, git sube y encuentra el repo de la raíz.
        assert!(raw(&wt));
        assert!(!ok(&wt));
        assert!(ok(&r));
        assert_eq!(list(&r, "tarea"), Err(ChangesError::NoWorktree));
    }
}
