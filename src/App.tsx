import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import "./App.css";
import { DiffBoundary } from "./features/diff/DiffBoundary";
import { ChangesList } from "./features/changes/ChangesList";
import { useChanges } from "./features/changes/useChanges";
import { useAgentEvents } from "./features/team/useAgentEvents";
import { TeamPanel } from "./features/team/TeamPanel";
import { Terminal } from "./features/terminal/Terminal";
import { LaunchError, type Launch } from "./features/terminal/launch";
import { ConfirmSwitchDialog } from "./features/tasks/NewTaskDialog";
import { taskErrorMessage, taskStart } from "./features/tasks/tasksApi";
import { OpenProject, OpenStatus, ProjectMenu, useOpenFlow } from "./features/projects/OpenProject";
import {
  mismaRuta,
  projectOpen,
  projectRecent,
  type Project,
} from "./features/projects/projectsApi";

// Monaco pesa ~2,8 MB: sale del chunk principal y se baja del disco solo al ver un diff.
const DiffView = lazy(() =>
  import("./features/diff/DiffView").then((m) => ({ default: m.DiffView })),
);

const STEPS = ["Desarrollo", "Auditoría", "Tu revisión"];

function Mark() {
  return (
    <svg viewBox="0 0 64 64" aria-hidden="true">
      <mask id="mark-cruce" maskUnits="userSpaceOnUse" x="0" y="0" width="64" height="64">
        <rect width="64" height="64" fill="#000" />
        <circle cx="24" cy="32" r="15" fill="none" stroke="#fff" strokeWidth="9" />
      </mask>
      <circle cx="24" cy="32" r="15" fill="none" stroke="var(--agent-orange)" strokeWidth="9" />
      <circle cx="40" cy="32" r="15" fill="none" stroke="var(--agent-blue)" strokeWidth="9" />
      <circle
        cx="40"
        cy="32"
        r="15"
        fill="none"
        stroke="var(--ink-x)"
        strokeWidth="9"
        mask="url(#mark-cruce)"
      />
    </svg>
  );
}

/** Vertical cuando alto > ancho (DESIGN.md: por orientación, no por breakpoints de ancho). */
export function esVertical(ancho: number, alto: number): boolean {
  return alto > ancho;
}

function useVertical(): boolean {
  const [vertical, setVertical] = useState(() => esVertical(window.innerWidth, window.innerHeight));
  useEffect(() => {
    const onResize = () => setVertical(esVertical(window.innerWidth, window.innerHeight));
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  return vertical;
}

/** Tarea de la sesión. `slug` llega cuando `task_start` responde. */
interface Task {
  key: number;
  prompt: string;
  devId: string;
  slug: string | null;
  taskId: string | null;
  estado: "corriendo" | "error" | "terminada";
}

function App() {
  const vertical = useVertical();
  const [project, setProject] = useState<Project | null>(null);
  const [recientes, setRecientes] = useState<Project[]>([]);
  const [task, setTask] = useState<Task | null>(null);
  // Confirmación pendiente de cambio de proyecto: `decidir(true)` sigue, `decidir(false)` cancela.
  const [cambio, setCambio] = useState<{ decidir: (seguir: boolean) => void } | null>(null);
  const nextKey = useRef(1);
  const actual = useRef({ project, viva: false });
  useEffect(() => {
    actual.current = { project, viva: task?.estado === "corriendo" };
  });

  // Permiso de UN solo uso para cerrar una tarea viva por cambio de proyecto: lo da solo
  // "Cerrar y cambiar" y cada pregunta nueva lo borra. Es la última barrera: aunque un
  // camino del flujo se olvide de preguntar, `abrirProyecto` no cierra la tarea sin él.
  const permiso = useRef(false);

  const abrirProyecto = useCallback((p: Project) => {
    const otro = p.path !== actual.current.project?.path;
    if (otro && actual.current.viva) {
      if (!permiso.current) return; // sin confirmación no se cambia nada
      permiso.current = false;
    }
    // Otro proyecto = otra sesión: la tarea (y su terminal, por la `key`) se cierra.
    if (otro) setTask(null);
    setProject(p);
    projectRecent().then(setRecientes, () => {});
  }, []);

  // Con una tarea corriendo, abrir OTRO proyecto pide confirmación ANTES de que el flujo
  // toque nada (project_open, y por lo tanto tampoco project_init): Cancelar no deja rastros.
  const confirmarCambio = useCallback((path: string) => {
    permiso.current = false;
    const actualPath = actual.current.project?.path;
    if (!actual.current.viva || (actualPath !== undefined && mismaRuta(path, actualPath)))
      return Promise.resolve(true);
    return new Promise<boolean>((resolver) =>
      setCambio({
        decidir: (seguir) => {
          permiso.current = seguir;
          setCambio(null);
          resolver(seguir);
        },
      }),
    );
  }, []);
  const flow = useOpenFlow(abrirProyecto, confirmarCambio);

  // Al iniciar: lista de recientes y reapertura del último si sigue siendo válido
  // (project_open lo re-valida). Si falla, se arranca sin proyecto y sin error.
  useEffect(() => {
    let vivo = true;
    projectRecent()
      .then(async (lista) => {
        if (!vivo) return;
        setRecientes(lista);
        if (lista.length === 0) return;
        const p = await projectOpen(lista[0].path);
        if (vivo) setProject((actual) => actual ?? p); // no pisar lo que el usuario ya abrió
      })
      .catch(() => {});
    return () => {
      vivo = false;
    };
  }, []);

  const arrancar = (prompt: string, devId: string) =>
    setTask({
      key: nextKey.current++,
      prompt,
      devId,
      slug: null,
      taskId: null,
      estado: "corriendo",
    });

  // `launch` es lo único que la terminal sabe de la tarea. Los cambios de estado se aplican
  // solo si la tarea sigue siendo la misma (`key`): lo que llegue tarde de otra se descarta.
  const cambiar = (key: number, parche: Partial<Task>) =>
    setTask((t) => (t !== null && t.key === key ? { ...t, ...parche } : t));
  let launch: Launch | null = null;
  if (task !== null && project !== null) {
    const { key, prompt, devId } = task;
    const path = project.path;
    launch = async (rows, cols, canal) => {
      try {
        const r = await taskStart(path, prompt, devId, rows, cols, canal);
        cambiar(key, { slug: r.slug, taskId: r.task_id });
        return r.pty_id;
      } catch (e) {
        cambiar(key, { estado: "error" });
        throw new LaunchError(taskErrorMessage(e));
      }
    };
  }

  const viva = task?.estado === "corriendo";
  const { estado: estadoDev, alEscribir } = useAgentEvents(
    task?.taskId ?? null,
    task?.estado === "terminada",
  );
  const cambios = useChanges(
    project?.path ?? null,
    task?.slug ?? null,
    task?.taskId ?? null,
    task?.estado === "terminada",
  );
  // Si la tarea no pudo arrancar, "Nueva tarea" se reabre con lo que se había escrito.
  const borrador =
    task?.estado === "error" ? { prompt: task.prompt, devId: task.devId } : undefined;
  const conTarea = task !== null && task.estado !== "error";

  return (
    <div className={vertical ? "app portrait" : "app"} data-testid="app">
      <header className="titlebar">
        <div className="brand">
          <Mark />
          Orquesta
        </div>
        <ProjectMenu project={project} flow={flow} recientes={recientes} />
      </header>

      {project !== null && (
        <div className="open-banner">
          <OpenStatus flow={flow} />
        </div>
      )}

      <div className="body">
        <TeamPanel
          project={project}
          tareaViva={viva}
          borrador={borrador}
          vivo={task === null ? undefined : { agenteId: task.devId, estado: estadoDev }}
          onArrancar={arrancar}
        />

        {project === null ? (
          <main className="center vacio">
            <OpenProject flow={flow} recientes={recientes} />
          </main>
        ) : (
          <main className="center">
            <section className="task" aria-label="Tarea">
              <div>
                {conTarea ? (
                  <>
                    <h1>{task.estado === "terminada" ? "La tarea terminó" : task.prompt}</h1>
                    <p>
                      {task.slug === null ? (
                        "Arrancando…"
                      ) : (
                        <>
                          Worktree <code>.claude/worktrees/{task.slug}</code>
                        </>
                      )}
                    </p>
                  </>
                ) : (
                  <>
                    <h1>Sin tarea</h1>
                    <p>
                      {task === null
                        ? "Cuando arranques una tarea, el progreso aparece acá."
                        : "La tarea no pudo arrancar. Probá de nuevo con «Nueva tarea»."}
                    </p>
                  </>
                )}
              </div>
              <div className="steps" aria-label="Progreso">
                {STEPS.map((step, i) => (
                  <div className={i === 0 && conTarea ? "step on" : "step"} key={step}>
                    <div className="bar" />
                    <span>{step}</span>
                  </div>
                ))}
              </div>
            </section>

            <section className="review" aria-label="Cambios">
              <nav className="files" aria-label="Archivos cambiados">
                {task?.slug != null && (
                  <ChangesList
                    files={cambios.files}
                    seleccionado={cambios.seleccionado}
                    truncated={cambios.truncated}
                    error={cambios.error}
                    cargando={cambios.cargando}
                    onElegir={cambios.elegir}
                    onRefrescar={cambios.refrescar}
                  />
                )}
              </nav>
              <div className="diffwrap">
                {cambios.errorVersion !== null && (
                  <p className="diff-note" role="alert">
                    {cambios.errorVersion}
                  </p>
                )}
                {cambios.seleccionado !== null &&
                  cambios.versiones === null &&
                  cambios.errorVersion === null && <p className="diff-note">Cargando diff…</p>}
                {cambios.seleccionado !== null && cambios.versiones !== null && (
                  <DiffBoundary key={cambios.seleccionado} resetKey={cambios.lecturas}>
                    <Suspense fallback={<p className="diff-note">Cargando diff…</p>}>
                      <DiffView
                        path={cambios.seleccionado}
                        base={cambios.versiones.base}
                        current={cambios.versiones.current}
                      />
                    </Suspense>
                  </DiffBoundary>
                )}
              </div>
            </section>

            <section className="term" aria-label="Terminales">
              <div className="pane">
                <Terminal
                  key={`${project.path}:${task?.key ?? 0}`}
                  launch={launch}
                  onInput={alEscribir}
                  onExit={
                    task === null ? undefined : () => cambiar(task.key, { estado: "terminada" })
                  }
                />
              </div>
              <div className="pane">
                <Terminal key={project.path} launch={null} />
              </div>
            </section>
          </main>
        )}

        <aside className="audit" aria-label="Auditoría">
          <h2>Auditoría</h2>
          <div className="finds">
            <div className="empty">
              <b>Sin observaciones.</b>Lo que encuentre quien audita aparece acá.
            </div>
          </div>
          <div className="decide">
            <div className="row">
              <button type="button" className="btn" disabled>
                Descartar worktree
              </button>
              <button type="button" className="btn pri" disabled>
                Aplicar a main
              </button>
            </div>
            <div className="hint">
              <kbd>J</kbd> <kbd>K</kbd> moverse · <kbd>A</kbd> aceptar · <kbd>R</kbd> rechazar
            </div>
          </div>
        </aside>
      </div>

      {cambio !== null && (
        <ConfirmSwitchDialog
          onCancelar={() => cambio.decidir(false)}
          onConfirmar={() => cambio.decidir(true)}
        />
      )}
    </div>
  );
}

export default App;
