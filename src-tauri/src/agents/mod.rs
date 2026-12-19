//! Agentes: armar y lanzar el comando `claude` por rol.
//! Nada del prompt ni del rol se loguea ni se devuelve en los errores.

pub(crate) mod audit;
pub mod audit_run;
pub mod command;
mod exclude;
pub mod findings;

use crate::hooks::{Hooks, HooksState, ReserveError, server::Token, settings};
use crate::projects::{self, ProjectError, team};
use crate::pty::{Launch, OpenError, PtyEvent, PtyManager, claude_env};
use command::CommandError;
use serde::Serialize;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

/// Respuesta de `task_start`: `{"pty_id":"pty-1","slug":"arreglar-login","task_id":"t-1"}`.
/// `task_id` es único en la vida de la app (el slug puede repetirse entre
/// proyectos) y es la identidad que usan los eventos `hook-event`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaskStarted {
    pub pty_id: String,
    pub slug: String,
    pub task_id: String,
}

static NEXT_TASK: AtomicU64 = AtomicU64::new(0);

fn next_task_id() -> String {
    format!("t-{}", NEXT_TASK.fetch_add(1, Ordering::Relaxed) + 1)
}

/// Lo que hay que deshacer al terminar la tarea: token y archivo de settings. Se
/// limpia en `Drop`, así cubre TODOS los caminos: un error en `start_task`, un
/// `Launch` que se descarta sin abrir sesión, o la sesión que termina (la sesión
/// ejecuta `on_end`, que suelta este valor). Idempotente.
struct TaskCleanup {
    hooks: Arc<Hooks>,
    task_id: String,
    token: Token,
    file: PathBuf,
}

impl Drop for TaskCleanup {
    fn drop(&mut self) {
        self.hooks.end_task(&self.token, &self.task_id);
        settings::remove(&self.file);
    }
}

/// Respuesta de `task_preview`: `{"slug":"arreglar-login"}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaskPreview {
    pub slug: String,
}

/// Por qué falló el prompt (códigos fijos).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptReason {
    Empty,
    TooLong,
    Nul,
    Hidden,
}

/// Por qué no se pudo lanzar la tarea. Mismo estilo que `ProjectError`: campo
/// `kind` con código fijo, sin eco del prompt, del rol ni de rutas. Los fallos
/// de proyecto se envuelven tal cual (`{"kind":"project","error":{"kind":...}}`)
/// para que el front reutilice lo que ya sabe de `ProjectError`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskError {
    Project {
        error: ProjectError,
    },
    /// `dev_id` inexistente, que no desarrolla, o con un rol que ya no es válido.
    Member,
    Prompt {
        reason: PromptReason,
    },
    /// No hay slug libre (o git no pudo decirlo).
    Slug,
    ClaudeMissing,
    /// No se pudo escribir `.git/info/exclude`.
    Exclude,
    /// Ya hay el máximo de terminales abiertas.
    TooManyTerminals,
    /// Ese agente ya está en una tarea viva.
    MemberBusy,
    /// Ya hay el máximo de tareas vivas a la vez en la app.
    TooManyTasks,
    /// La terminal no se pudo abrir por otro motivo (tamaño, spawn).
    Pty,
    /// El servidor de hooks no está disponible o no se pudo escribir el archivo
    /// de `--settings`.
    Hooks,
}

impl From<OpenError> for TaskError {
    fn from(e: OpenError) -> Self {
        match e {
            OpenError::TooMany(_) => TaskError::TooManyTerminals,
            OpenError::Other(_) => TaskError::Pty,
        }
    }
}

/// Slugs ya entregados por proyecto (clave: ruta canónica en minúsculas). `claude`
/// crea la carpeta del worktree segundos DESPUÉS de que `task_start` vuelve: sin
/// este registro, dos tareas seguidas con el mismo prompt verían "libre" el mismo
/// slug. El `Mutex` hace que elegir + anotar sea atómico (un lock solo, sin
/// registro, no alcanza: se soltaría antes de que exista la carpeta) y además
/// serializa la escritura de `.git/info/exclude` del proyecto. Vive lo que la app.
#[derive(Default)]
pub struct SlugRegistry(Mutex<HashMap<String, HashSet<String>>>);

impl SlugRegistry {
    /// ¿Entregó `task_start` este slug para este proyecto en esta ejecución de la app?
    pub fn has(&self, root: &Path, slug: &str) -> bool {
        let reg = self.0.lock().unwrap_or_else(|e| e.into_inner());
        root.to_str()
            .and_then(|r| reg.get(&r.to_lowercase()))
            .is_some_and(|s| s.contains(slug))
    }
}

impl From<ProjectError> for TaskError {
    fn from(error: ProjectError) -> Self {
        TaskError::Project { error }
    }
}

impl From<CommandError> for TaskError {
    fn from(e: CommandError) -> Self {
        match e {
            CommandError::PromptEmpty => TaskError::Prompt {
                reason: PromptReason::Empty,
            },
            CommandError::PromptTooLong => TaskError::Prompt {
                reason: PromptReason::TooLong,
            },
            CommandError::PromptNul => TaskError::Prompt {
                reason: PromptReason::Nul,
            },
            CommandError::PromptHidden => TaskError::Prompt {
                reason: PromptReason::Hidden,
            },
            CommandError::InvalidSlug => TaskError::Slug,
            CommandError::InvalidRole
            | CommandError::NotDeveloper
            | CommandError::NotAuditor
            | CommandError::InvalidDiffDir => TaskError::Member,
            CommandError::ClaudeNotFound => TaskError::ClaudeMissing,
        }
    }
}

/// Lo que pide el front.
pub struct TaskRequest<'a> {
    pub path: &'a str,
    pub prompt: &'a str,
    pub dev_id: &'a str,
    pub rows: u16,
    pub cols: u16,
}

/// Primer slug libre para `prompt` en el proyecto `root`. Libre: no está en
/// `taken` (el registro), ni hay carpeta en `.claude/worktrees/` (de cualquier
/// tipo), ni rama `worktree-<slug>` (o `worktree-<slug>/...`). Si git falla se
/// anota el error y se corta el bucle. Lo comparten `task_start` y
/// `task_preview`: así la vista previa y el slug real no pueden divergir.
fn pick_slug(root: &Path, taken: &HashSet<String>, prompt: &str) -> Result<String, TaskError> {
    let git_error = Cell::new(None);
    let worktrees = root.join(".claude").join("worktrees");
    let existe = |s: &str| {
        taken.contains(s)
            || worktrees.join(s).symlink_metadata().is_ok()
            || projects::branch_exists(root, &format!("worktree-{s}")).unwrap_or_else(|e| {
                git_error.set(Some(e));
                false
            })
    };
    let slug = command::unique_slug(&command::slug_from_prompt(prompt), existe);
    if let Some(e) = git_error.take() {
        return Err(e.into());
    }
    slug.ok_or(TaskError::Slug)
}

/// Lógica de `task_preview`: el slug que tocaría ahora. Solo lee: no reserva
/// en el registro, no escribe `exclude` ni busca `claude.exe`.
fn preview_task(slugs: &SlugRegistry, path: &str, prompt: &str) -> Result<TaskPreview, TaskError> {
    let project = projects::validate(path)?;
    let prompt = command::validate_prompt(prompt)?;
    // Se copia el conjunto y se suelta el lock ANTES de correr git: el front llama
    // a la vista previa con cada pausa al escribir y no debe demorar a `task_start`.
    let taken = {
        let reg = slugs.0.lock().unwrap_or_else(|e| e.into_inner());
        reg.get(&project.path.to_lowercase())
            .cloned()
            .unwrap_or_default()
    };
    let slug = pick_slug(Path::new(&project.path), &taken, &prompt)?;
    Ok(TaskPreview { slug })
}

/// Lógica de `task_start` sin Tauri. Se busca `claude.exe` ANTES de escribir
/// nada en disco: si falta, el proyecto queda intacto.
fn start_task<F>(
    pty: &PtyManager,
    hooks: &Arc<Hooks>,
    data_dir: &Path,
    path_env: Option<&OsStr>,
    slugs: &SlugRegistry,
    req: &TaskRequest,
    on_event: F,
) -> Result<TaskStarted, TaskError>
where
    F: Fn(PtyEvent) -> bool + Send + Sync + 'static,
{
    let project = projects::validate(req.path)?;
    let root = PathBuf::from(&project.path);
    let members = team::load(data_dir, &project.path);
    let (dev, _) =
        team::pick_for_task(&members, req.dev_id, None).map_err(|_| TaskError::Member)?;
    let prompt = command::validate_prompt(req.prompt)?;
    let claude = command::find_claude_exe(path_env)?;

    // Reserva el agente y el cupo ANTES de tocar nada (settings, slug, exclude,
    // proceso). Chequeo y alta son atómicos dentro del registro. El lock del registro
    // se suelta al volver; después se toma el de `SlugRegistry`, nunca los dos juntos
    // (sin orden entre ellos, no hay deadlock). Desde acá la entrada la libera
    // `TaskCleanup` (o `release_task` si falla el token, antes de que exista).
    let task_id = next_task_id();
    hooks
        .reserve_task(&task_id, &root, &dev.id)
        .map_err(|e| match e {
            ReserveError::MemberBusy => TaskError::MemberBusy,
            ReserveError::TooManyTasks => TaskError::TooManyTasks,
        })?;

    // Token y archivo de settings: desde acá, cualquier salida los deshace (Drop).
    let token = hooks.begin_task(&task_id).map_err(|_| {
        hooks.release_task(&task_id);
        TaskError::Hooks
    })?;
    let file = settings::settings_path(data_dir, hooks.nonce(), &task_id);
    let cleanup = TaskCleanup {
        hooks: hooks.clone(),
        task_id: task_id.clone(),
        token,
        file,
    };
    settings::write(
        data_dir,
        hooks.nonce(),
        &task_id,
        hooks.port(),
        &cleanup.token,
    )
    .map_err(|_| TaskError::Hooks)?;

    // Elegir el slug, anotarlo y escribir `exclude` van bajo el mismo lock.
    let mut reg = slugs.0.lock().unwrap_or_else(|e| e.into_inner());
    let taken = reg.entry(project.path.to_lowercase()).or_default();
    let slug = pick_slug(&root, taken, &prompt)?;
    let args = command::build_args(&dev, &slug, &cleanup.file, &prompt)?;
    // Si algo falla más abajo el slug queda reservado: es lo más simple y no
    // cuesta nada (otro slug libre siempre existe); quitarlo no aporta.
    taken.insert(slug.clone());
    let common = projects::git_common_dir(&root)?;
    exclude::ensure_excluded(&common).map_err(|_| TaskError::Exclude)?;
    drop(reg);
    hooks.set_worktree(&task_id, root.join(".claude").join("worktrees").join(&slug));

    let launch = Launch {
        program: claude,
        args,
        cwd: Some(root),
        env: claude_env(std::env::vars_os()),
        on_end: Some(Box::new(move || drop(cleanup))),
    };
    let pty_id = pty.open_claude(req.rows, req.cols, launch, on_event)?;
    Ok(TaskStarted {
        pty_id,
        slug,
        task_id,
    })
}

async fn blocking<T, F>(f: F) -> Result<T, TaskError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, TaskError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|_| TaskError::Project {
            error: ProjectError::Io {
                message: "tarea interrumpida".into(),
            },
        })?
}

/// Vista previa del worktree (`.claude/worktrees/<slug>`) que crearía la tarea.
/// Es informativa: si otra tarea lo ocupa antes, `task_start` elige `-2`.
#[tauri::command]
pub async fn task_preview(
    slugs: State<'_, Arc<SlugRegistry>>,
    path: String,
    prompt: String,
) -> Result<TaskPreview, TaskError> {
    let slugs = slugs.inner().clone();
    blocking(move || preview_task(&slugs, &path, &prompt)).await
}

// Tauri inyecta cada argumento por nombre: no se pueden agrupar.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn task_start(
    app: AppHandle,
    state: State<'_, Arc<PtyManager>>,
    slugs: State<'_, Arc<SlugRegistry>>,
    hooks: State<'_, HooksState>,
    path: String,
    prompt: String,
    dev_id: String,
    rows: u16,
    cols: u16,
    on_event: Channel<PtyEvent>,
) -> Result<TaskStarted, TaskError> {
    let dir = projects::data_dir(&app)?;
    let pty = state.inner().clone();
    let slugs = slugs.inner().clone();
    let hooks = hooks.0.clone().ok_or(TaskError::Hooks)?;
    blocking(move || {
        let req = TaskRequest {
            path: &path,
            prompt: &prompt,
            dev_id: &dev_id,
            rows,
            cols,
        };
        let path_env = std::env::var_os("PATH");
        start_task(
            &pty,
            &hooks,
            &dir,
            path_env.as_deref(),
            &slugs,
            &req,
            move |ev| on_event.send(ev).is_ok(),
        )
    })
    .await
}

#[cfg(test)]
mod tests;
