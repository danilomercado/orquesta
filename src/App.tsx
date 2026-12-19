import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import "./App.css";
import { DiffBoundary } from "./features/diff/DiffBoundary";
import { ChangesList } from "./features/changes/ChangesList";
import { BloquesDiff } from "./features/changes/BloquesDiff";
import { DecisionBar, soloDescartarTarea } from "./features/changes/DecisionBar";
import { puedeAplicarCon, ResumenDecision } from "./features/changes/ResumenDecision";
import { marcaArchivo, marcasDe, useDecisiones } from "./features/changes/decisiones";
import { useChanges } from "./features/changes/useChanges";
import { useAgentEvents, type EstadoAgente, type TipoEstado } from "./features/team/useAgentEvents";
import { TeamPanel } from "./features/team/TeamPanel";
import type { TeamMember } from "./features/team/teamApi";
import { auditErrorMessage, auditStart, type Observacion } from "./features/audit/auditApi";
import { FindingsPanel } from "./features/audit/FindingsPanel";
import { useAuditFindings } from "./features/audit/useAuditFindings";
import type { IrA } from "./features/diff/DiffView";
import { Terminal } from "./features/terminal/Terminal";
import { LaunchError, type Launch } from "./features/terminal/launch";
import { ConfirmSwitchDialog } from "./features/tasks/NewTaskDialog";
import { taskErrorMessage, taskStart } from "./features/tasks/tasksApi";
import { TaskTabs } from "./features/tasks/TaskTabs";
import { useTasks, type Auditoria, type Task } from "./features/tasks/useTasks";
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

/**
 * Índice de la etapa activa en `STEPS`. La auditoría es opcional: con el desarrollo terminado
 * y sin auditor corriendo ya toca "Tu revisión".
 */
export function etapaActual(t: {
  estado: "corriendo" | "error" | "terminada";
  decision: unknown;
  auditoria: { estado: string } | null;
}): number {
  if (t.decision != null) return 2;
  if (t.auditoria?.estado === "corriendo") return 1;
  if (t.estado === "terminada") return 2;
  return 0;
}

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

const SIN_ACEPTADOS: readonly string[] = [];

function App() {
  const vertical = useVertical();
  const [project, setProject] = useState<Project | null>(null);
  const [recientes, setRecientes] = useState<Project[]>([]);
  const {
    tasks,
    task,
    seleccionar,
    arrancar,
    cambiar,
    auditar,
    cambiarAuditoria,
    recibirHallazgos,
    cerrar,
    cerrarTodas,
    algunaViva,
    cantidadVivas,
    ocupados,
  } = useTasks();
  // Equipo del proyecto abierto (lo lee `TeamPanel`): de ahí salen los que auditan.
  const [equipo, setEquipo] = useState<TeamMember[]>([]);
  const auditores = equipo.filter((m) => m.kind === "audita");
  // Confirmación pendiente de cambio de proyecto: `decidir(true)` sigue, `decidir(false)` cancela.
  const [cambio, setCambio] = useState<{ decidir: (seguir: boolean) => void } | null>(null);
  // Hay una acción de la barra de decisión (aplicar, descartar, rechazar) corriendo en Rust.
  // Mientras dure no se cambia de proyecto ni se arranca otra tarea: el resultado se vería
  // en una barra que ya no es la de esa tarea. El ref lo leen los callbacks sin re-crearse.
  // Se intentó abrir otro proyecto con una acción en curso: se explica por qué no pasó nada.
  const [bloqueado, setBloqueado] = useState(false);
  const [accion, setAccion] = useState(false);
  const accionRef = useRef(false);
  const enCurso = useCallback((v: boolean) => {
    accionRef.current = v;
    setAccion(v);
    if (!v) setBloqueado(false);
  }, []);
  // Rust rechazó el arranque por agente ocupado o tope de tareas: se muestra en "Nueva tarea".
  const [rechazo, setRechazo] = useState<{ prompt: string; devId: string; texto: string } | null>(
    null,
  );
  const actual = useRef({ project, viva: false });
  useEffect(() => {
    actual.current = { project, viva: algunaViva };
  });

  // Permiso de UN solo uso para cerrar una tarea viva por cambio de proyecto: lo da solo
  // "Cerrar y cambiar" y cada pregunta nueva lo borra. Es la última barrera: aunque un
  // camino del flujo se olvide de preguntar, `abrirProyecto` no cierra la tarea sin él.
  const permiso = useRef(false);

  const abrirProyecto = useCallback(
    (p: Project) => {
      const otro = p.path !== actual.current.project?.path;
      if (otro && accionRef.current) return; // acción en curso: no se cambia nada
      if (otro && actual.current.viva) {
        if (!permiso.current) return; // sin confirmación no se cambia nada
        permiso.current = false;
      }
      // Otro proyecto = otra sesión: todas las tareas (y sus terminales, por la `key`) se cierran.
      if (otro) {
        cerrarTodas();
        setRechazo(null);
        setEquipo([]);
      }
      setProject(p);
      projectRecent().then(setRecientes, () => {});
    },
    [cerrarTodas],
  );

  // Con una tarea corriendo, abrir OTRO proyecto pide confirmación ANTES de que el flujo
  // toque nada (project_open, y por lo tanto tampoco project_init): Cancelar no deja rastros.
  const confirmarCambio = useCallback((path: string) => {
    permiso.current = false;
    if (accionRef.current) {
      setBloqueado(true); // antes de tocar nada
      return Promise.resolve(false);
    }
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

  // `launch` es lo único que la terminal sabe de la tarea. Los cambios de estado se aplican
  // solo si la tarea sigue en la lista (`key`): lo que llegue tarde de otra se descarta.
  const lanzador = (t: Task, path: string): Launch => {
    const { key, prompt, devId } = t;
    return async (rows, cols, canal) => {
      try {
        const r = await taskStart(path, prompt, devId, rows, cols, canal);
        cambiar(key, { slug: r.slug, taskId: r.task_id });
        return r.pty_id;
      } catch (e) {
        const kind = (e as { kind?: unknown } | null)?.kind;
        if (kind === "member_busy" || kind === "too_many_tasks") {
          // Nunca llegó a arrancar: no queda pestaña, y el error se ve en "Nueva tarea".
          // Si el proyecto ya es otro, el rechazo es de una sesión cerrada: se descarta.
          if (cerrar(key, true) && actual.current.project?.path === path)
            setRechazo({ prompt, devId, texto: taskErrorMessage(e) });
        } else {
          cambiar(key, { estado: "error" });
        }
        throw new LaunchError(taskErrorMessage(e));
      }
    };
  };

  // Lo mismo para el auditor de la tarea: `auditoria.n` identifica CUÁL auditoría es, así lo
  // que llegue tarde de una anterior (o de una tarea ya cerrada) se descarta.
  const lanzadorAuditor = (t: Task, a: Auditoria, path: string): Launch => {
    const { key, slug } = t;
    return async (rows, cols, canal) => {
      try {
        if (slug === null) throw { kind: "slug" };
        const r = await auditStart(path, slug, a.auditId, rows, cols, canal);
        cambiarAuditoria(key, a.n, { taskId: r.task_id, ptyId: r.pty_id });
        return r.pty_id;
      } catch (e) {
        const error = auditErrorMessage(e);
        cambiarAuditoria(key, a.n, { estado: "error", error });
        throw new LaunchError(error);
      }
    };
  };

  // Salto del diff a la línea de una observación: va con la tarea y el archivo para valer solo ahí.
  const [salto, setSalto] = useState<{ key: number; archivo: string; irA: IrA } | null>(null);

  // Con una acción en curso no se cambia de pestaña: la barra y su resultado son de esa tarea.
  const elegirPestana = (key: number) => {
    if (!accionRef.current) seleccionar(key);
  };

  // Cerrar una pestaña (solo de tareas no vivas, y nunca con una acción en curso).
  const cerrarPestana = (key: number) => {
    if (accionRef.current) return;
    const t = tasks.find((x) => x.key === key);
    if (t?.estado === "corriendo" || t?.auditoria?.estado === "corriendo") return;
    cerrar(key);
  };

  const viva = task?.estado === "corriendo";
  // Informes de auditoría: solo de los `a-N` que alguna tarea abierta tiene.
  useAuditFindings(
    tasks.flatMap((t) => (t.auditoria?.taskId ? [t.auditoria.taskId] : [])),
    recibirHallazgos,
  );
  // Los `hook-event` del auditor (`a-N`) se escuchan como los de la tarea; los de un id que
  // ninguna tarea abierta tiene se ignoran solos (el hook solo atiende a los ids que recibe).
  const { estadoDe, alEscribir } = useAgentEvents(
    tasks.flatMap((t) => [
      { taskId: t.taskId, terminada: t.estado === "terminada" },
      { taskId: t.auditoria?.taskId ?? null, terminada: t.auditoria?.estado !== "corriendo" },
    ]),
  );
  // Estado en vivo por agente (para el riel) y por pestaña. Si un agente tiene varias tareas
  // gana la última (las nuevas van al final de la lista); las que fallaron no cuentan.
  const vivos: Record<string, EstadoAgente | null> = {};
  const porPestana: Record<number, TipoEstado> = {};
  for (const t of tasks) {
    if (t.estado === "error") continue;
    const est = estadoDe(t.taskId);
    vivos[t.devId] = est;
    if (est !== null) porPestana[t.key] = est.tipo;
  }
  // Quien audita aparece "en vivo" en el riel mientras su terminal corre.
  for (const t of tasks) {
    const a = t.auditoria;
    if (a?.estado !== "corriendo") continue;
    const est = estadoDe(a.taskId);
    vivos[a.auditId] = est;
    // La pestaña también refleja al auditor. Con `a-N` ya conocido, `estadoDe` da "esperando"
    // hasta el primer evento; sin `a-N` todavía (`audit_start` no respondió) es `null` y se
    // muestra "trabajando".
    porPestana[t.key] = est?.tipo ?? "trabajando";
  }
  const cambios = useChanges(
    project?.path ?? null,
    task?.slug ?? null,
    task?.taskId ?? null,
    task?.estado === "terminada",
  );
  // Decisiones por bloque de esta tarea (en memoria). Aceptados = los del archivo elegido.
  const decisiones = useDecisiones(
    task?.slug != null ? String(task.key) : null,
    cambios.files,
    cambios.seleccionado,
    cambios.hunks,
    cambios.truncated,
    tasks.map((t) => String(t.key)),
  );
  const aceptadosAqui =
    (cambios.seleccionado !== null ? decisiones.dec[cambios.seleccionado]?.aceptados : undefined) ??
    SIN_ACEPTADOS;
  const marcas = useMemo(
    () => marcasDe(cambios.hunks, aceptadosAqui),
    [cambios.hunks, aceptadosAqui],
  );
  // Pedidos de "Rechazar archivo" desde la tarjeta de un archivo de un solo bloque.
  const [pideRechazo, setPideRechazo] = useState(0);
  // Clic en una observación: `archivo` ya se comprobó contra la lista de cambios (el panel solo
  // enlaza los que están); se elige ese archivo y, si hay línea, el diff va a ella.
  const irAObservacion = (o: Observacion) => {
    if (task === null) return;
    cambios.elegir(o.archivo);
    setSalto(
      o.linea === null ? null : { key: task.key, archivo: o.archivo, irA: { linea: o.linea } },
    );
  };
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
          {bloqueado && (
            <p className="open-error" role="alert">
              Hay una acción en curso. Esperá a que termine para cambiar de proyecto.
            </p>
          )}
        </div>
      )}

      <div className="body">
        <TeamPanel
          project={project}
          vivas={cantidadVivas}
          ocupados={ocupados}
          accionEnCurso={accion}
          borrador={borrador}
          vivos={vivos}
          rechazo={rechazo}
          onRechazoVisto={() => setRechazo(null)}
          onEquipo={setEquipo}
          onArrancar={(p, d, c) => {
            if (!accionRef.current) arrancar(p, d, c);
          }}
        />

        {project === null ? (
          <main className="center vacio">
            <OpenProject flow={flow} recientes={recientes} />
          </main>
        ) : (
          <main className="center">
            <div className="head">
              <TaskTabs
                tasks={tasks}
                seleccionada={task?.key ?? null}
                estados={porPestana}
                disabled={accion}
                onElegir={elegirPestana}
                onCerrar={cerrarPestana}
              />
              <section className="task" aria-label="Tarea">
                <div>
                  {conTarea ? (
                    <>
                      <h1>
                        {task.decision === "aplicada"
                          ? "Tarea aplicada"
                          : task.decision === "descartada"
                            ? "Tarea descartada"
                            : task.estado === "terminada"
                              ? "La tarea terminó"
                              : task.prompt}
                      </h1>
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
                  {STEPS.map((step, i) => {
                    const etapa = conTarea ? etapaActual(task) : -1;
                    return (
                      <div
                        className={i === etapa ? "step on" : i < etapa ? "step done" : "step"}
                        aria-current={i === etapa ? "step" : undefined}
                        key={step}
                      >
                        <div className="bar" />
                        <span>{step}</span>
                      </div>
                    );
                  })}
                </div>
              </section>
            </div>

            <section className="review" aria-label="Cambios">
              <nav className="files" aria-label="Archivos cambiados">
                {task?.decision != null && (
                  <p className="files-note" role="status">
                    {task.decision === "aplicada"
                      ? "La tarea se aplicó a la rama actual."
                      : "La tarea se descartó: ya no hay worktree."}
                  </p>
                )}
                {task?.slug != null && task.decision === null && (
                  <ChangesList
                    files={cambios.files}
                    seleccionado={cambios.seleccionado}
                    truncated={cambios.truncated}
                    error={cambios.error}
                    cargando={cambios.cargando}
                    onElegir={(f) => {
                      setSalto(null); // el salto vale una vez: elegir desde la lista no lo repite
                      cambios.elegir(f);
                    }}
                    refrescarApagado={accion}
                    marcaDe={(f) => marcaArchivo(decisiones.dec, f)}
                    onRefrescar={() => {
                      if (task !== null) cambiar(task.key, { manual: task.manual + 1 });
                      cambios.refrescar();
                    }}
                  />
                )}
              </nav>
              <div className="diffwrap">
                {task?.slug != null && task.decision === null && cambios.seleccionado !== null && (
                  <BloquesDiff
                    key={task.key}
                    path={project?.path ?? null}
                    slug={task.slug}
                    archivo={cambios.seleccionado}
                    hunks={cambios.hunks}
                    error={cambios.errorHunks}
                    aceptados={aceptadosAqui}
                    deshabilitado={
                      viva ||
                      task.auditoria?.estado === "corriendo" ||
                      accion ||
                      soloDescartarTarea(task.sinLimpiar, task.raizEn, task.manual)
                    }
                    onAlternar={decisiones.alternar}
                    onAceptarTodo={decisiones.aceptarTodo}
                    onRechazarArchivo={() => setPideRechazo((n) => n + 1)}
                    onIr={(linea) =>
                      cambios.seleccionado !== null &&
                      setSalto({ key: task.key, archivo: cambios.seleccionado, irA: { linea } })
                    }
                    onEnCurso={enCurso}
                    onHecho={cambios.refrescar}
                  />
                )}
                {task?.decision != null && <p className="diff-note">Sin cambios para mostrar.</p>}
                {task?.decision == null && cambios.errorVersion !== null && (
                  <p className="diff-note" role="alert">
                    {cambios.errorVersion}
                  </p>
                )}
                {task?.decision == null &&
                  cambios.seleccionado !== null &&
                  cambios.versiones === null &&
                  cambios.errorVersion === null && <p className="diff-note">Cargando diff…</p>}
                {task?.decision == null &&
                  cambios.seleccionado !== null &&
                  cambios.versiones !== null && (
                    <div className="diffbody">
                      <DiffBoundary key={cambios.seleccionado} resetKey={cambios.lecturas}>
                        <Suspense fallback={<p className="diff-note">Cargando diff…</p>}>
                          <DiffView
                            path={cambios.seleccionado}
                            base={cambios.versiones.base}
                            current={cambios.versiones.current}
                            irA={
                              salto?.key === task?.key && salto?.archivo === cambios.seleccionado
                                ? salto?.irA
                                : undefined
                            }
                            marcas={marcas}
                          />
                        </Suspense>
                      </DiffBoundary>
                    </div>
                  )}
              </div>
            </section>

            <section className="term" aria-label="Terminales">
              <div className="pane">
                {tasks.length === 0 && <Terminal key={project.path} launch={null} />}
                {/* Todas montadas, solo la seleccionada visible: ocultar no cierra el proceso. */}
                {tasks.map((t) => (
                  <div className="task-term" key={`${project.path}:${t.key}`} hidden={t !== task}>
                    <Terminal
                      launch={lanzador(t, project.path)}
                      onInput={() => alEscribir(t.taskId)}
                      onExit={() => cambiar(t.key, { estado: "terminada" })}
                    />
                  </div>
                ))}
              </div>
              <div className="pane">
                {tasks.length === 0 && <Terminal key={project.path} launch={null} />}
                {/* Una por tarea y todas montadas, como las de desarrollo: cada auditoría
                    (`n`) es una terminal nueva; cerrar la tarea o el proyecto la cierra. */}
                {tasks.map((t) => {
                  const a = t.auditoria;
                  return (
                    <div
                      className="task-term"
                      key={`${project.path}:${t.key}:${a?.n ?? 0}:audit`}
                      hidden={t !== task}
                    >
                      <Terminal
                        launch={a === null ? null : lanzadorAuditor(t, a, project.path)}
                        cerrada={a?.cerrada === true}
                        onInput={() => alEscribir(a?.taskId ?? null)}
                        onExit={() =>
                          a !== null && cambiarAuditoria(t.key, a.n, { estado: "terminada" })
                        }
                      />
                    </div>
                  );
                })}
              </div>
            </section>
          </main>
        )}

        <aside className="audit" aria-label="Auditoría">
          <h2>Auditoría</h2>
          <div className="finds">
            <FindingsPanel
              auditoria={task?.auditoria ?? null}
              archivos={task?.decision == null ? (cambios.files?.map((f) => f.path) ?? null) : null}
              onIr={irAObservacion}
            />
          </div>
          {task?.slug != null && task.decision === null && cambios.files !== null && (
            <ResumenDecision resumen={decisiones.resumen} />
          )}
          <DecisionBar
            key={`${project?.path ?? ""}\n${task?.slug ?? ""}`}
            path={project?.path ?? null}
            slug={task?.slug ?? null}
            archivo={cambios.seleccionado}
            rama={cambios.rootBranch}
            cargando={cambios.cargando}
            tareaViva={viva}
            terminada={task?.estado === "terminada"}
            auditores={auditores}
            auditando={task?.auditoria?.estado === "corriendo"}
            auditoriaPty={task?.auditoria?.ptyId ?? null}
            conInforme={task?.auditoria?.hallazgos?.estado === "ok"}
            onAuditoriaTerminada={() => {
              const a = task?.auditoria;
              if (task !== null && a != null)
                cambiarAuditoria(task.key, a.n, { estado: "terminada", cerrada: true });
            }}
            auditada={task?.auditoria != null}
            onAuditar={(id) => task !== null && auditar(task.key, id)}
            refrescoManual={task?.manual ?? 0}
            decision={task?.decision ?? null}
            solicitudRechazo={pideRechazo}
            puedeAplicar={puedeAplicarCon(decisiones.resumen)}
            otraAccion={accion}
            inicial={{ sinLimpiar: task?.sinLimpiar ?? false, raizEn: task?.raizEn ?? null }}
            onRecordar={(r) => task !== null && cambiar(task.key, r)}
            onHecho={cambios.refrescar}
            onEnCurso={enCurso}
            onFin={(d) => task !== null && cambiar(task.key, { decision: d })}
          />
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
