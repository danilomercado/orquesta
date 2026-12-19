import { useEffect, useId, useRef, useState, type CSSProperties } from "react";
import { alPresionarFondo, useFocoDevuelto, useModal } from "../../shared/useModal";
import type { TeamMember } from "../team/teamApi";
import { Avatar } from "../team/Avatar";
import {
  largoPrompt,
  MAX_PROMPT,
  mensajePrompt,
  problemaPrompt,
  recortar,
  taskErrorMessage,
  taskPreview,
} from "./tasksApi";

const DEBOUNCE_MS = 300;

interface Props {
  path: string;
  /** Miembros que desarrollan (al menos uno). */
  devs: TeamMember[];
  /** Agentes con una tarea corriendo: se muestran pero no se pueden elegir. */
  ocupados?: ReadonlySet<string>;
  /** Lo que se había escrito en una tarea que no pudo arrancar. */
  inicial?: { prompt: string; devId: string };
  /** Por qué falló el arranque anterior (agente ocupado o demasiadas tareas). */
  error?: string;
  onArrancar: (prompt: string, devId: string) => void;
  onCancelar: () => void;
}

/** Diálogo "Nueva tarea": prompt, quién desarrolla y vista previa del worktree. */
export function NewTaskDialog({
  path,
  devs,
  ocupados,
  inicial,
  error,
  onArrancar,
  onCancelar,
}: Props) {
  const titleId = useId();
  const box = useRef<HTMLDivElement>(null);
  const promptRef = useRef<HTMLTextAreaElement>(null);
  const [prompt, setPrompt] = useState(inicial?.prompt ?? "");
  const libre = (id: string) => devs.some((d) => d.id === id) && !ocupados?.has(id);
  const [devId, setDevId] = useState(
    inicial !== undefined && libre(inicial.devId)
      ? inicial.devId
      : (devs.find((d) => libre(d.id))?.id ?? ""),
  );
  // La vista previa guarda para qué texto se calculó: si el prompt cambió, no se muestra.
  const [vista, setVista] = useState<{ texto: string; slug?: string; error?: string } | null>(null);

  useFocoDevuelto();
  useModal(box, onCancelar);
  useEffect(() => promptRef.current?.focus(), []);

  const largo = largoPrompt(prompt);
  const problema = problemaPrompt(prompt);
  const largoOk = problema === null;
  const devOk = libre(devId);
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
        (e: unknown) => {
          // Un rechazo del prompt se explica; los demás fallos no muestran vista previa.
          if (vigente && (e as { kind?: unknown } | null)?.kind === "prompt")
            setVista({ texto: prompt, error: taskErrorMessage(e) });
        },
      );
    }, DEBOUNCE_MS);
    return () => {
      vigente = false;
      clearTimeout(espera);
    };
  }, [path, prompt, largoOk]);

  const arrancar = () => {
    if (puedeArrancar) onArrancar(recortar(prompt), devId);
  };

  return (
    <div className="dlg-back" onMouseDown={(e) => alPresionarFondo(e, box)}>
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
          {problema === "too_long" && (
            <p className="note" role="alert">
              El prompt admite hasta {MAX_PROMPT} caracteres (tiene {largo}).
            </p>
          )}
          {(problema === "nul" || problema === "hidden") && (
            <p className="note" role="alert">
              {mensajePrompt(problema)}
            </p>
          )}
          {largoOk && vista?.texto === prompt && vista.error !== undefined && (
            <p className="note" role="alert">
              {vista.error}
            </p>
          )}
          {error !== undefined && (
            <p className="note" role="alert">
              {error}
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
                    disabled={ocupados?.has(d.id)}
                    onChange={() => setDevId(d.id)}
                  />
                  <Avatar nombre={d.name} color={d.color} />
                  <span className="nm">{d.name}</span>
                  {ocupados?.has(d.id) && <span className="busy">ocupado</span>}
                  <span className="mdl">{d.model}</span>
                </label>
              ))}
            </div>
          </fieldset>
          {largoOk && vista?.texto === prompt && vista.slug !== undefined && (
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
