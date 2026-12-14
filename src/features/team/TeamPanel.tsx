import { useEffect, useRef, useState, type CSSProperties } from "react";
import type { Project } from "../projects/projectsApi";
import { EditMemberDialog } from "./EditMemberDialog";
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
export function TeamPanel({ project }: { project: Project | null }) {
  const path = project?.path ?? null;
  return <TeamRail key={path ?? ""} path={path} />;
}

function TeamRail({ path }: { path: string | null }) {
  const [members, setMembers] = useState<TeamMember[]>([]);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [editando, setEditando] = useState<Editando>(null);
  const [guardando, setGuardando] = useState(false);
  const [dlgError, setDlgError] = useState<string | null>(null);
  // false una vez desmontado (cambio de proyecto): las respuestas tardías se ignoran.
  const vivo = useRef(true);

  useEffect(() => {
    vivo.current = true;
    if (path !== null) {
      teamGet(path).then(
        (lista) => {
          if (vivo.current) setMembers(lista);
        },
        (e) => {
          if (vivo.current) setLoadError(teamErrorMessage(e, "leer"));
        },
      );
    }
    return () => {
      vivo.current = false;
    };
  }, [path]);

  /** Manda la lista COMPLETA; muestra lo que Rust devuelve. Devuelve true si guardó. */
  const guardar = async (lista: MemberInput[]): Promise<boolean> => {
    if (path === null) return false;
    setGuardando(true);
    setDlgError(null);
    try {
      const nuevo = await teamSave(path, lista);
      if (!vivo.current) return false;
      setMembers(nuevo);
      return true;
    } catch (e) {
      if (vivo.current) setDlgError(teamErrorMessage(e, "guardar"));
      return false;
    } finally {
      if (vivo.current) setGuardando(false);
    }
  };

  const cerrar = () => {
    setEditando(null);
    setDlgError(null);
  };

  const onGuardar = async (m: MemberInput) => {
    const lista =
      editando === "nuevo"
        ? [...members.map(aInput), m]
        : members.map((x) => (x.id === editando ? m : aInput(x)));
    if (await guardar(lista)) cerrar();
  };

  const onQuitar = async () => {
    if (members.length <= 1) return;
    if (await guardar(members.filter((x) => x.id !== editando).map(aInput))) cerrar();
  };

  const enEdicion = members.find((m) => m.id === editando) ?? null;
  const usados = members.filter((m) => m.id !== editando).map((m) => m.color);
  const libres = PALETTE.map((c) => c.hex).filter((h) => !usados.includes(h));
  const lleno = members.length >= MAX_MEMBERS;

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
        ) : (
          members.map((m) => (
            <div className="agent" key={m.id} style={{ "--c": m.color } as CSSProperties}>
              <span className="dot" />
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
            </div>
          ))
        )}
      </div>
      <div className="railbtns">
        <button
          type="button"
          className="btn ghost"
          disabled={path === null || loadError !== null || lleno || guardando}
          title={lleno ? "El equipo admite hasta 6 agentes" : undefined}
          onClick={() => setEditando("nuevo")}
        >
          Agregar agente
        </button>
        <button type="button" className="btn pri" disabled>
          Nueva tarea
        </button>
      </div>
      {editando !== null && (editando === "nuevo" || enEdicion !== null) && (
        <EditMemberDialog
          key={editando}
          inicial={enEdicion === null ? null : aInput(enEdicion)}
          colores={libres}
          puedeQuitar={members.length > 1}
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
