import { useEffect, useId, useRef, useState, type CSSProperties, type RefObject } from "react";
import type { TeamMember } from "../team/teamApi";
import { largoPrompt, MAX_PROMPT, taskPreview } from "./tasksApi";

const DEBOUNCE_MS = 300;

/**
 * Comportamiento común de los diálogos modales: Escape cancela y Tab queda dentro de la caja.
 * Se escucha en `document`: vale aunque el foco haya caído a <body>.
 */
function useModal(box: RefObject<HTMLDivElement | null>, onCancelar: () => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onCancelar();
      } else if (e.key === "Tab" && box.current) {
        const items = [
          ...box.current.querySelectorAll<HTMLElement>(
            "input:not(:disabled),textarea,button:not(:disabled)",
          ),
        ];
        if (items.length === 0) return;
        const first = items[0];
        const last = items[items.length - 1];
        const activo = document.activeElement;
        const dentro = box.current.contains(activo);
        const enBorde = e.shiftKey
          ? !dentro || activo === first || activo === box.current
          : !dentro || activo === last;
        if (enBorde) {
          e.preventDefault();
          (e.shiftKey ? last : first).focus();
        }
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [box, onCancelar]);
}

/** Guarda quién tenía el foco al abrir y se lo devuelve al cerrar (si sigue en pantalla). */
function useFocoDevuelto() {
  const opener = useRef<Element | null>(document.activeElement);
  useEffect(() => {
    const volver = opener.current;
    return () => {
      if (volver instanceof HTMLElement && volver.isConnected) volver.focus();
    };
  }, []);
}

interface Props {
  path: string;
  /** Miembros que desarrollan (al menos uno). */
  devs: TeamMember[];
  onArrancar: (prompt: string, devId: string) => void;
  onCancelar: () => void;
}

/** Diálogo "Nueva tarea": prompt, quién desarrolla y vista previa del worktree. */
export function NewTaskDialog({ path, devs, onArrancar, onCancelar }: Props) {
  const titleId = useId();
  const box = useRef<HTMLDivElement>(null);
  const promptRef = useRef<HTMLTextAreaElement>(null);
  const [prompt, setPrompt] = useState("");
  const [devId, setDevId] = useState(devs[0]?.id ?? "");
  // La vista previa guarda para qué texto se calculó: si el prompt cambió, no se muestra.
  const [vista, setVista] = useState<{ texto: string; slug: string } | null>(null);

  useFocoDevuelto();
  useModal(box, onCancelar);
  useEffect(() => promptRef.current?.focus(), []);

  const largo = largoPrompt(prompt);
  const largoOk = largo >= 1 && largo <= MAX_PROMPT;
  const devOk = devs.some((d) => d.id === devId);
  const puedeArrancar = largoOk && devOk;

  // Vista previa con debounce: cada tecla reinicia la espera de 300 ms y recién cuando el
  // usuario pausa se le pregunta a Rust. El `vigente` de cada ejecución se apaga en el cleanup,
  // así una respuesta que llega tarde (de un prompt anterior) no pisa a la actual.
  useEffect(() => {
    if (!largoOk) return;
    let vigente = true;
    const espera = setTimeout(() => {
      taskPreview(path, prompt).then(
        (r) => vigente && setVista({ texto: prompt, slug: r.slug }),
        () => {}, // sin vista previa; Arrancar sigue funcionando
      );
    }, DEBOUNCE_MS);
    return () => {
      vigente = false;
      clearTimeout(espera);
    };
  }, [path, prompt, largoOk]);

  const arrancar = () => {
    if (puedeArrancar) onArrancar(prompt.trim(), devId);
  };

  return (
    <div
      className="dlg-back"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) box.current?.focus();
      }}
    >
      <div
        ref={box}
        className="dlg"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
      >
        <form
          onSubmit={(e) => {
            e.preventDefault();
            arrancar();
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
              e.preventDefault();
              arrancar();
            }
          }}
        >
          <h3 id={titleId}>Nueva tarea</h3>
          <label className="field">
            <span>Qué tiene que hacer</span>
            <textarea
              ref={promptRef}
              value={prompt}
              placeholder="Ej.: agregá paginado al listado de envíos"
              onChange={(e) => setPrompt(e.target.value)}
            />
          </label>
          {largo > MAX_PROMPT && (
            <p className="note" role="alert">
              El prompt admite hasta {MAX_PROMPT} caracteres (tiene {largo}).
            </p>
          )}
          <fieldset className="field">
            <legend>Quién desarrolla</legend>
            <div className="devs">
              {devs.map((d) => (
                <label key={d.id} style={{ "--c": d.color } as CSSProperties}>
                  <input
                    type="radio"
                    name="dev"
                    value={d.id}
                    checked={devId === d.id}
                    onChange={() => setDevId(d.id)}
                  />
                  <span className="dot" />
                  <span className="nm">{d.name}</span>
                  <span className="mdl">{d.model}</span>
                </label>
              ))}
            </div>
          </fieldset>
          {largoOk && vista?.texto === prompt && (
            <div className="wt">
              Worktree: <code>.claude/worktrees/{vista.slug}</code>
            </div>
          )}
          <p className="note">
            El agente trabaja en un worktree propio, sin tocar tu rama. Los permisos los aprobás vos
            en la terminal.
          </p>
          <div className="dlgfoot">
            <span className="note">Ctrl+Enter arranca</span>
            <span className="sp" />
            <button type="button" className="btn" onClick={onCancelar}>
              Cancelar
            </button>
            <button type="submit" className="btn pri" disabled={!puedeArrancar}>
              Arrancar
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}

/** Confirmación al cambiar de proyecto con una tarea corriendo. */
export function ConfirmSwitchDialog({
  onCancelar,
  onConfirmar,
}: {
  onCancelar: () => void;
  onConfirmar: () => void;
}) {
  const titleId = useId();
  const box = useRef<HTMLDivElement>(null);
  const cancelar = useRef<HTMLButtonElement>(null);
  useFocoDevuelto();
  useModal(box, onCancelar);
  useEffect(() => cancelar.current?.focus(), []);
  return (
    <div className="dlg-back">
      <div
        ref={box}
        className="dlg"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
      >
        <div className="confirm">
          <h3 id={titleId}>Hay una tarea corriendo. Cambiar de proyecto la cierra.</h3>
          <p className="note">El worktree queda en el disco; no se borra nada.</p>
          <div className="dlgfoot">
            <span className="sp" />
            <button ref={cancelar} type="button" className="btn" onClick={onCancelar}>
              Cancelar
            </button>
            <button type="button" className="btn pri" onClick={onConfirmar}>
              Cerrar y cambiar
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
