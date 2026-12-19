import { useEffect, useRef, type CSSProperties } from "react";
import type { TipoEstado } from "../team/useAgentEvents";
import type { Task } from "./useTasks";

const HEX = /^#[0-9A-Fa-f]{6}$/;

/** Estado de la pestaña para el punto: el en vivo si hay, si no el de la tarea. */
export function tipoDePestana(t: Task, vivo: TipoEstado | undefined): TipoEstado {
  if (t.auditoria?.estado === "corriendo") return vivo ?? "trabajando";
  if (t.estado === "terminada") return "terminada";
  if (t.estado === "error") return "atencion";
  return vivo ?? "esperando";
}

const TEXTO: Record<TipoEstado, string> = {
  esperando: "arrancando",
  trabajando: "trabajando",
  permiso: "pide permiso",
  atencion: "necesita atención",
  turno: "terminó su turno",
  terminada: "terminada",
};

/**
 * Pestañas de las tareas de la sesión (arriba del centro). Cada una muestra el prompt
 * (cortado por CSS), un punto de estado y el color del agente que la desarrolla. Cambiar
 * de pestaña solo cambia cuál se ve: las terminales siguen montadas.
 */
export function TaskTabs({
  tasks,
  seleccionada,
  estados = {},
  disabled = false,
  onElegir,
  onCerrar,
}: {
  tasks: Task[];
  seleccionada: number | null;
  /** Estado en vivo por `key` de tarea (opcional). */
  estados?: Record<number, TipoEstado>;
  /** Una acción está corriendo: no se puede cambiar de pestaña. */
  disabled?: boolean;
  onElegir: (key: number) => void;
  /** Cierra la pestaña (quita la tarea de la lista). El ✕ solo sale en las tareas no vivas. */
  onCerrar?: (key: number) => void;
}) {
  const lista = useRef<HTMLDivElement>(null);
  // Al cambiar la selección, la pestaña elegida se lleva a la vista (en pantallas angostas la
  // fila tiene scroll propio). Se mueve solo el `scrollLeft` de la fila, como `nearest`: con
  // `scrollIntoView` el navegador también podría desplazar contenedores con overflow hidden.
  useEffect(() => {
    const fila = lista.current;
    const el = fila?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]');
    if (!fila || !el) return;
    // La pestaña va dentro de un `.tab-wrap` (con el ✕): se mide ese contenedor.
    const caja = el.parentElement ?? el;
    const izq = caja.offsetLeft - fila.offsetLeft;
    const der = izq + caja.offsetWidth;
    if (izq < fila.scrollLeft) fila.scrollLeft = izq;
    else if (der > fila.scrollLeft + fila.clientWidth) fila.scrollLeft = der - fila.clientWidth;
  }, [seleccionada, tasks.length]);
  if (tasks.length === 0) return null;
  return (
    <div className="tabs" ref={lista} role="tablist" aria-label="Tareas">
      {tasks.map((t) => {
        const tipo = tipoDePestana(t, estados[t.key]);
        const activa = t.key === seleccionada;
        // El color llega de datos guardados: solo se pinta si tiene la forma esperada.
        const estilo = (HEX.test(t.color) ? { "--c": t.color } : undefined) as
          CSSProperties | undefined;
        const cerrable =
          onCerrar !== undefined && t.estado !== "corriendo" && t.auditoria?.estado !== "corriendo";
        return (
          <div className="tab-wrap" key={t.key}>
            <button
              type="button"
              role="tab"
              aria-selected={activa}
              className={`${activa ? "tab on" : "tab"}${cerrable ? " cerrable" : ""}`}
              style={estilo}
              title={t.prompt}
              disabled={disabled}
              onClick={() => onElegir(t.key)}
            >
              <span className={`dot ${tipo}`} />
              <span className="tab-txt">{t.prompt}</span>
              <span className="sr-only">{`, ${TEXTO[tipo]}`}</span>
            </button>
            {cerrable && (
              <button
                type="button"
                className="tab-x"
                aria-label={`Cerrar la pestaña: ${t.prompt}`}
                disabled={disabled}
                onClick={() => onCerrar(t.key)}
              >
                ✕
              </button>
            )}
          </div>
        );
      })}
    </div>
  );
}
