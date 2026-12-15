import { useCallback, useEffect, useRef, useState } from "react";
import "./App.css";
import { TeamPanel } from "./features/team/TeamPanel";
import { Terminal } from "./features/terminal/Terminal";
import { LaunchError, type Launch } from "./features/terminal/launch";
import { ConfirmSwitchDialog } from "./features/tasks/NewTaskDialog";
import { taskErrorMessage, taskStart } from "./features/tasks/tasksApi";
import { OpenProject, OpenStatus, ProjectMenu, useOpenFlow } from "./features/projects/OpenProject";
import { projectOpen, projectRecent, type Project } from "./features/projects/projectsApi";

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
  estado: "corriendo" | "error" | "terminada";
}

function App() {
  const vertical = useVertical();
  const [project, setProject] = useState<Project | null>(null);
  const [recientes, setRecientes] = useState<Project[]>([]);
  const [task, setTask] = useState<Task | null>(null);
  const [cambio, setCambio] = useState<Project | null>(null);
  const nextKey = useRef(1);
  const actual = useRef({ project, viva: false });
  useEffect(() => {
    actual.current = { project, viva: task?.estado === "corriendo" };
  });

  const abrirProyecto = useCallback((p: Project) => {
    setCambio(null);
    // Otro proyecto = otra sesión: la tarea (y su terminal, por la `key`) se cierra.
    if (p.path !== actual.current.project?.path) setTask(null);
    setProject(p);
    projectRecent().then(setRecientes, () => {});
  }, []);

  // Con una tarea corriendo, abrir OTRO proyecto pide confirmación antes de cambiar nada.
  const alAbrir = useCallback(
    (p: Project) => {
      if (actual.current.viva && p.path !== actual.current.project?.path) setCambio(p);
      else abrirProyecto(p);
    },
    [abrirProyecto],
  );
  const flow = useOpenFlow(alAbrir);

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
    setTask({ key: nextKey.current++, prompt, devId, slug: null, estado: "corriendo" });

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
        cambiar(key, { slug: r.slug });
        return r.pty_id;
      } catch (e) {
        cambiar(key, { estado: "error" });
        throw new LaunchError(taskErrorMessage(e));
      }
    };
  }

  const viva = task?.estado === "corriendo";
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
        <TeamPanel project={project} tareaViva={viva} onArrancar={arrancar} />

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
              <nav className="files" aria-label="Archivos cambiados" />
              <div className="diffwrap" />
            </section>

            <section className="term" aria-label="Terminales">
              <div className="pane">
                <Terminal
                  key={`${project.path}:${task?.key ?? 0}`}
                  launch={launch}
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
          onCancelar={() => setCambio(null)}
          onConfirmar={() => abrirProyecto(cambio)}
        />
      )}
    </div>
  );
}

export default App;
