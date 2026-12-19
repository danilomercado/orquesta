//! Lanzar al auditor (`audit_start`): terminal interactiva con `claude` en solo lectura,
//! parada dentro del worktree de la tarea. El front manda solo la ruta del proyecto, el
//! slug y el id del auditor; Rust ubica el worktree, genera el diff y arma el comando.
//! Nada del diff, de rutas ni del prompt se loguea ni se devuelve en los errores.

use super::audit::{self, AuditError};
use super::command::{self, CommandError};
use crate::git::actions::{ProjectLocks, lock_project};
use crate::git::changes::{ChangesError, Located, locate};
use crate::hooks::{AuditReserveError, Hooks, HooksState, server::Token, settings};
use crate::projects::{self, ProjectError, same_path, team};
use crate::pty::{Launch, OpenError, PtyEvent, PtyManager, claude_env};
use serde::Serialize;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

/// Respuesta de `audit_start`: `{"pty_id":"pty-2","task_id":"a-1"}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuditStarted {
    pub pty_id: String,
    pub task_id: String,
}

/// Por qué no se pudo lanzar la auditoría (códigos fijos, sin eco de rutas).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuditStartError {
    Project {
        error: ProjectError,
    },
    Slug,
    /// El `audit_id` no existe en el equipo (o su rol no es válido).
    Member,
    /// El miembro existe pero no es "audita".
    NotAuditor,
    /// El desarrollo de la tarea sigue vivo.
    NotFinished,
    /// La tarea ya no existe (worktree borrado o no es de la app).
    TaskGone,
    /// Ese auditor ya está en una tarea viva.
    MemberBusy,
    /// Ya hay una auditoría viva sobre esta tarea.
    AuditBusy,
    /// Aplicar, descartar o rechazar está en curso sobre este proyecto.
    ProjectBusy,
    ClaudeMissing,
    TooManyTerminals,
    Pty,
    Hooks,
    /// Git no pudo (falta, error, programas en la config local).
    Git,
    /// No se pudo generar o guardar el diff.
    Diff,
    Interrupted,
}

impl From<ProjectError> for AuditStartError {
    fn from(error: ProjectError) -> Self {
        Self::Project { error }
    }
}

impl From<ChangesError> for AuditStartError {
    fn from(e: ChangesError) -> Self {
        match e {
            ChangesError::Project { error } => Self::Project { error },
            ChangesError::Slug => Self::Slug,
            ChangesError::NoWorktree => Self::TaskGone,
            ChangesError::ProjectBusy => Self::ProjectBusy,
            _ => Self::Git,
        }
    }
}

impl From<AuditError> for AuditStartError {
    fn from(e: AuditError) -> Self {
        match e {
            AuditError::GitMissing
            | AuditError::GitError
            | AuditError::GitTimeout
            | AuditError::GitPrograms => Self::Git,
            AuditError::InvalidTaskId | AuditError::UnsafeDir | AuditError::Io => Self::Diff,
        }
    }
}

impl From<CommandError> for AuditStartError {
    fn from(e: CommandError) -> Self {
        match e {
            CommandError::ClaudeNotFound => Self::ClaudeMissing,
            CommandError::NotAuditor => Self::NotAuditor,
            CommandError::InvalidDiffDir => Self::Diff,
            _ => Self::Member,
        }
    }
}

impl From<OpenError> for AuditStartError {
    fn from(e: OpenError) -> Self {
        match e {
            OpenError::TooMany(_) => Self::TooManyTerminals,
            OpenError::Other(_) => Self::Pty,
        }
    }
}

static NEXT_AUDIT: AtomicU64 = AtomicU64::new(0);

/// `a-N`: único en la vida de la app y distinto de los `t-N` de las tareas (comparten
/// el registro, los tokens y los nombres de archivo).
fn next_audit_id() -> String {
    format!("a-{}", NEXT_AUDIT.fetch_add(1, Ordering::Relaxed) + 1)
}

/// Lo que hay que deshacer al terminar la auditoría: reserva y token, archivo de
/// settings y carpeta del diff. Se limpia en `Drop` (cubre errores, `Launch` descartado
/// y fin de la sesión). Idempotente.
struct AuditCleanup {
    hooks: Arc<Hooks>,
    data_dir: PathBuf,
    task_id: String,
    token: Token,
    file: PathBuf,
}

impl Drop for AuditCleanup {
    fn drop(&mut self) {
        self.hooks.end_task(&self.token, &self.task_id);
        settings::remove(&self.file);
        let _ = audit::remove_diff(&self.data_dir, &self.task_id);
    }
}

/// Lo que pide el front.
pub struct AuditRequest<'a> {
    pub path: &'a str,
    pub slug: &'a str,
    pub audit_id: &'a str,
    pub rows: u16,
    pub cols: u16,
}

/// Las dos llamadas del final que los tests reemplazan para provocar fallas que de otro
/// modo serían una carrera (otro worktree justo ahí) o no se pueden armar (el equipo
/// guardado ya viene validado). En producción: `locate` y `build_audit_args`.
pub(super) struct Seams {
    pub(super) relocate: fn(&AuditRequest) -> Result<Located, ChangesError>,
    pub(super) build_args:
        fn(&team::TeamMember, &Path, &Path) -> Result<Vec<OsString>, CommandError>,
}

pub(super) const REAL: Seams = Seams {
    relocate: |req| locate(req.path, req.slug),
    build_args: command::build_audit_args,
};

/// Lógica de `audit_start` sin Tauri. `locks` son los de aplicar/descartar/rechazar.
pub fn start_audit<F>(
    pty: &PtyManager,
    locks: &Arc<ProjectLocks>,
    hooks: &Arc<Hooks>,
    data_dir: &Path,
    path_env: Option<&OsStr>,
    req: &AuditRequest,
    on_event: F,
) -> Result<AuditStarted, AuditStartError>
where
    F: Fn(PtyEvent) -> bool + Send + Sync + 'static,
{
    start_audit_with(pty, locks, hooks, data_dir, path_env, req, on_event, &REAL)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn start_audit_with<F>(
    pty: &PtyManager,
    locks: &Arc<ProjectLocks>,
    hooks: &Arc<Hooks>,
    data_dir: &Path,
    path_env: Option<&OsStr>,
    req: &AuditRequest,
    on_event: F,
    seams: &Seams,
) -> Result<AuditStarted, AuditStartError>
where
    F: Fn(PtyEvent) -> bool + Send + Sync + 'static,
{
    let project = projects::validate(req.path)?;
    let root = PathBuf::from(&project.path);
    let members = team::load(data_dir, &project.path);
    let member = members
        .iter()
        .find(|m| m.id == req.audit_id)
        .ok_or(AuditStartError::Member)?;
    if member.kind != team::Kind::Audita {
        return Err(AuditStartError::NotAuditor);
    }
    let claude = command::find_claude_exe(path_env)?;

    // El lock del proyecto (el de aplicar/descartar/rechazar) se toma SOLO para ubicar y
    // reservar, y se suelta apenas hay reserva: desde ahí `worktree_busy` frena esas
    // acciones, y antes de la reserva ninguna puede estar a medias sobre la tarea.
    let task_id = next_audit_id();
    let first = {
        let _guard = lock_project(locks, req.path)?;
        let first = locate(req.path, req.slug)?;
        // Reserva atómica (desarrollo terminado, una auditoría por worktree, auditor libre).
        hooks
            .reserve_audit(&task_id, &root, &first.worktree, &member.id)
            .map_err(|e| match e {
                AuditReserveError::NotFinished => AuditStartError::NotFinished,
                AuditReserveError::AuditBusy => AuditStartError::AuditBusy,
                AuditReserveError::MemberBusy => AuditStartError::MemberBusy,
            })?;
        first
    };
    // Desde acá todo lo deshace `AuditCleanup` (o `release_task` si falla el token).
    let token = hooks.begin_audit(&task_id).map_err(|_| {
        hooks.release_task(&task_id);
        AuditStartError::Hooks
    })?;
    let file = settings::settings_path(data_dir, hooks.nonce(), &task_id);
    let cleanup = AuditCleanup {
        hooks: hooks.clone(),
        data_dir: data_dir.to_path_buf(),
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
    .map_err(|_| AuditStartError::Hooks)?;

    // El worktree se ubica de nuevo JUSTO antes del diff, sin nada en el medio: tiene
    // que ser el mismo que se reservó (si lo borraron o lo cambiaron, no se audita).
    let loc = (seams.relocate)(req)?;
    if !same_path(&loc.worktree, &first.worktree) {
        return Err(AuditStartError::TaskGone);
    }
    // Un worktree de verdad tiene su `.git` (archivo). Si aplicar terminó el merge pero la
    // limpieza quedó a medias, la carpeta ya no lo tiene y git correría contra la raíz:
    // el diff mostraría restos como "archivos nuevos". La tarea ya está decidida.
    if !loc.worktree.join(".git").is_file() {
        return Err(AuditStartError::TaskGone);
    }
    let diff_dir = audit::prepare_diff(data_dir, &data_dir.join("empty-hooks"), &loc, &task_id)?;
    let args = (seams.build_args)(member, &cleanup.file, &diff_dir)?;

    let launch = Launch {
        program: claude,
        args,
        cwd: Some(loc.worktree),
        env: claude_env(std::env::vars_os()),
        on_end: Some(Box::new(move || drop(cleanup))),
    };
    let pty_id = pty.open_claude(req.rows, req.cols, launch, on_event)?;
    Ok(AuditStarted { pty_id, task_id })
}

/// Lanza al auditor de la tarea `slug` del proyecto `path`.
// Tauri inyecta cada argumento por nombre: no se pueden agrupar.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn audit_start(
    app: AppHandle,
    state: State<'_, Arc<PtyManager>>,
    hooks: State<'_, HooksState>,
    locks: State<'_, Arc<ProjectLocks>>,
    path: String,
    slug: String,
    audit_id: String,
    rows: u16,
    cols: u16,
    on_event: Channel<PtyEvent>,
) -> Result<AuditStarted, AuditStartError> {
    let dir = projects::data_dir(&app)?;
    let pty = state.inner().clone();
    let hooks = hooks.0.clone().ok_or(AuditStartError::Hooks)?;
    let locks = locks.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let req = AuditRequest {
            path: &path,
            slug: &slug,
            audit_id: &audit_id,
            rows,
            cols,
        };
        let path_env = std::env::var_os("PATH");
        start_audit(
            &pty,
            &locks,
            &hooks,
            &dir,
            path_env.as_deref(),
            &req,
            move |ev| on_event.send(ev).is_ok(),
        )
    })
    .await
    .map_err(|_| AuditStartError::Interrupted)?
}
