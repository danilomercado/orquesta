import { useEffect, useRef, useState, type CSSProperties } from "react";
import type { Project } from "../projects/projectsApi";
import { NewTaskDialog } from "../tasks/NewTaskDialog";
import { MAX_VIVAS } from "../tasks/useTasks";
import { EditMemberDialog } from "./EditMemberDialog";
import { Avatar } from "./Avatar";
import { TEXTO_ESTADO, type EstadoAgente } from "./useAgentEvents";
import {
  MAX_MEMBERS,
  PALETTE,
  teamErrorMessage,
  teamGet,
  teamSave,
  type MemberInput,
  type TeamMember,
} from "./teamApi";

/** `null` = diálogo cerrado; `"nuevo"` = agente nuevo; si no, el id del agente en edición. */
type Editando = null | "nuevo" | string;

const aInput = (m: TeamMember): MemberInput => ({ ...m });

/**
 * Riel izquierdo: equipo del proyecto abierto. Se remonta con `key` al cambiar de
 * proyecto: todo el estado (lista, diálogo, errores) arranca limpio y lo que
 * llegue tarde del proyecto anterior se descarta.
 */
export function TeamPanel({
  project,
  vivas = 0,
  ocupados,
  accionEnCurso = false,
  borrador,
  vivos,
  rechazo,
  onRechazoVisto,
  onEquipo,
  onArrancar,
}: {
  project: Project | null;
  /** Cuántas tareas corren: con `MAX_VIVAS` no se arranca otra (Rust también lo frena). */
  vivas?: number;
  /** Agentes con una tarea corriendo: no se pueden elegir para otra. */
  ocupados?: ReadonlySet<string>;
  /** Una acción de la barra de decisión corre en Rust (solo cambia el motivo del botón). */
  accionEnCurso?: boolean;
  /** Prompt y agente de la última tarea que no pudo arrancar (para reintentar). */
  borrador?: { prompt: string; devId: string };
  /** Estado en vivo por id de agente (quien desarrolla una tarea); los demás no tienen. */
  vivos?: Readonly<Record<string, EstadoAgente | null>>;
  /** Rust rechazó el arranque (agente ocupado o tope): el diálogo se abre con este error. */
  rechazo?: { prompt: string; devId: string; texto: string } | null;
  onRechazoVisto?: () => void;
  /** Avisa el equipo vigente (al leerlo y al guardarlo): lo usa la barra de decisión. */
  onEquipo?: (members: TeamMember[]) => void;
  onArrancar: (prompt: string, devId: string, color: string) => void;
}) {
  const path = project?.path ?? null;
  return (
    <TeamRail
      key={path ?? ""}
      path={path}
      vivas={vivas}
      ocupados={ocupados}
      accionEnCurso={accionEnCurso}
      borrador={borrador}
      vivos={vivos}
      rechazo={rechazo}
      onRechazoVisto={onRechazoVisto}
      onEquipo={onEquipo}
      onArrancar={onArrancar}
    />
  );
}

function TeamRail({
  path,
  vivas,
  ocupados,
  accionEnCurso,
  borrador,
  vivos,
  rechazo,
  onRechazoVisto,
  onEquipo,
  onArrancar,
}: {
  path: string | null;
  vivas: number;
  ocupados?: ReadonlySet<string>;
  accionEnCurso: boolean;
  borrador?: { prompt: string; devId: string };
  vivos?: Readonly<Record<string, EstadoAgente | null>>;
  rechazo?: { prompt: string; devId: string; texto: string } | null;
  onRechazoVisto?: () => void;
  onEquipo?: (members: TeamMember[]) => void;
  onArrancar: (prompt: string, devId: string, color: string) => void;
}) {
  const [members, setMembers] = useState<TeamMember[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [editando, setEditando] = useState<Editando>(null);
  const [guardando, setGuardando] = useState(false);
  const [dlgError, setDlgError] = useState<string | null>(null);
  const [nuevaTarea, setNuevaTarea] = useState(false);
  const agregarRef = useRef<HTMLButtonElement>(null);

  // Si el botón que abrió el diálogo ya no existe (se quitó ese agente), el foco
  // cae a <body> al cerrarse: se lo manda a "Agregar agente".
  // `useEffect` (no `useLayoutEffect`): `useFocoDevuelto` devuelve el foco en su limpieza
  // pasiva; con un efecto de layout el foco saltaría acá y después volvería al botón.
  const habiaDialogo = useRef(false);
  useEffect(() => {
    if (editando !== null) habiaDialogo.current = true;
    else if (habiaDialogo.current) {
      habiaDialogo.current = false;
      if (document.activeElement === document.body) agregarRef.current?.focus();
    }
  }, [editando, guardando]);

  // Sin ref de "vivo": al cambiar de proyecto `key` desmonta este componente y React
  // ignora los setState de lo que llegue tarde. `members` queda en null hasta que
  // llega la lista: mientras tanto no se puede guardar (guardaría un equipo parcial).
  useEffect(() => {
    if (path === null) return;
    teamGet(path).then(setMembers, (e) => setLoadError(teamErrorMessage(e, "leer")));
  }, [path]);

  // El equipo sube a `App` cada vez que cambia (leído o guardado).
  const alEquipo = useRef(onEquipo);
  useEffect(() => {
    alEquipo.current = onEquipo;
  });
  useEffect(() => {
    if (members !== null) alEquipo.current?.(members);
  }, [members]);

  /** Manda la lista COMPLETA; muestra lo que Rust devuelve. Devuelve true si guardó. */
  const guardar = async (lista: MemberInput[]): Promise<boolean> => {
    if (path === null || members === null) return false;
    setGuardando(true);
    setDlgError(null);
    try {
      const nuevo = await teamSave(path, lista);
      setMembers(nuevo);
      return true;
    } catch (e) {
      setDlgError(teamErrorMessage(e, "guardar"));
      return false;
    } finally {
      setGuardando(false);
    }
  };

  const cerrar = () => {
    setEditando(null);
    setDlgError(null);
  };

  const onGuardar = async (m: MemberInput) => {
    if (members === null) return;
    const lista =
      editando === "nuevo"
        ? [...members.map(aInput), m]
        : members.map((x) => (x.id === editando ? m : aInput(x)));
    if (await guardar(lista)) cerrar();
  };

  const onQuitar = async () => {
    if (members === null || members.length <= 1) return;
    if (await guardar(members.filter((x) => x.id !== editando).map(aInput))) cerrar();
  };

  const cargados = members ?? [];
  const enEdicion = cargados.find((m) => m.id === editando) ?? null;
  const usados = cargados.filter((m) => m.id !== editando).map((m) => m.color);
  const libres = PALETTE.map((c) => c.hex).filter((h) => !usados.includes(h));
  const lleno = cargados.length >= MAX_MEMBERS;
  const devs = cargados.filter((m) => m.kind === "desarrolla");
  const tope = vivas >= MAX_VIVAS;
  const sinLibres = devs.length > 0 && devs.every((d) => ocupados?.has(d.id));
  const sinCupo = tope || sinLibres || accionEnCurso;

  return (
    <aside className="rail" aria-label="Equipo">
      <div className="sec">Equipo</div>
      <div className="agents">
        {path === null ? (
          <div className="empty">
            <b>Sin agentes.</b>Abrí un proyecto para armar el equipo.
          </div>
        ) : loadError !== null ? (
          <div className="empty" role="alert">
            <b>No se pudo cargar el equipo.</b>
            {loadError}
          </div>
        ) : members === null ? (
          <div className="empty">Cargando…</div>
        ) : (
          members.map((m) => {
            const esDev = vivos !== undefined && m.id in vivos;
            const est = esDev ? vivos[m.id] : null;
            return (
              <div className="agent" key={m.id} style={{ "--c": m.color } as CSSProperties}>
                <Avatar nombre={m.name} color={m.color} />
                <span className={est === null ? "dot" : `dot ${est.tipo}`} />
                <span className="nm">
                  {m.name} <i>{m.kind === "audita" ? "Audita" : "Desarrolla"}</i>
                </span>
                <button
                  type="button"
                  className="edit"
                  aria-label={`Editar ${m.name}`}
                  disabled={guardando}
                  onClick={() => setEditando(m.id)}
                >
                  Editar
                </button>
                <span className="sub">
                  <span className="mdl">{m.model}</span>
                  {m.role !== "" && ` · ${m.role}`}
                </span>
                {esDev && (
                  <span className={`live ${est?.tipo ?? ""}`}>
                    <span className="lv-estado" role="status">
                      {est === null
                        ? ""
                        : m.kind === "audita" && est.tipo === "trabajando"
                          ? "Auditando…"
                          : TEXTO_ESTADO[est.tipo]}
                    </span>
                    {est?.accion != null && <span className="lv-accion">{est.accion}</span>}
                  </span>
                )}
              </div>
            );
          })
        )}
      </div>
      <div className="railbtns">
        <button
          ref={agregarRef}
          type="button"
          className="btn ghost"
          disabled={members === null || loadError !== null || lleno || guardando}
          title={lleno ? "El equipo admite hasta 6 agentes" : undefined}
          onClick={() => setEditando("nuevo")}
        >
          Agregar agente
        </button>
        <button
          type="button"
          className="btn pri"
          disabled={path === null || devs.length === 0 || sinCupo || guardando}
          title={
            accionEnCurso
              ? "Hay una acción en curso"
              : tope
                ? `Ya hay ${MAX_VIVAS} tareas corriendo`
                : sinLibres
                  ? "Todos los agentes que desarrollan están ocupados"
                  : members !== null && devs.length === 0
                    ? "El equipo necesita un agente que desarrolle"
                    : undefined
          }
          onClick={() => setNuevaTarea(true)}
        >
          Nueva tarea
        </button>
      </div>
      {path !== null &&
        devs.length > 0 &&
        ((rechazo != null && !accionEnCurso && editando === null) || (nuevaTarea && !sinCupo)) && (
          <NewTaskDialog
            key={rechazo ? `r:${rechazo.devId}:${rechazo.prompt}:${rechazo.texto}` : "n"}
            path={path}
            devs={devs}
            ocupados={ocupados}
            inicial={rechazo ?? borrador}
            error={rechazo?.texto}
            onArrancar={(prompt, devId) => {
              setNuevaTarea(false);
              onRechazoVisto?.();
              onArrancar(prompt, devId, devs.find((d) => d.id === devId)?.color ?? "");
            }}
            onCancelar={() => {
              setNuevaTarea(false);
              onRechazoVisto?.();
            }}
          />
        )}
      {editando !== null && (editando === "nuevo" || enEdicion !== null) && (
        <EditMemberDialog
          key={editando}
          inicial={enEdicion === null ? null : aInput(enEdicion)}
          colores={libres}
          puedeQuitar={cargados.length > 1}
          guardando={guardando}
          error={dlgError}
          onGuardar={onGuardar}
          onQuitar={onQuitar}
          onCancelar={cerrar}
        />
      )}
    </aside>
  );
}
