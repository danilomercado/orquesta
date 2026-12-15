import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";

/** Tipos de evento que manda Rust (`hook-event`). Lo que no esté acá se descarta. */
const KINDS = ["post_tool", "pre_tool", "stop", "notification", "permission", "activity"] as const;
type Kind = (typeof KINDS)[number];

export interface HookEvent {
  task_id: string;
  kind: Kind;
  tool: string | null;
  file: string | null;
}

export type TipoEstado =
  "esperando" | "trabajando" | "permiso" | "atencion" | "turno" | "terminada";

/** Estado en vivo de quien desarrolla la tarea. `accion` es la última acción conocida. */
export interface EstadoAgente {
  tipo: TipoEstado;
  accion: string | null;
  /** Herramienta que pidió el permiso (solo en `permiso`): su `post_tool` lo libera. */
  herramienta: string | null;
}

export const ESPERANDO: EstadoAgente = { tipo: "esperando", accion: null, herramienta: null };

/** Largos máximos de los campos de texto: lo que pase se descarta (el campo queda en null). */
const MAX_TOOL = 128;
const MAX_FILE = 1024;

/** Cada cuánto, como máximo, se actualiza la pantalla por tarea. */
export const LOTE_MS = 100;

/** Texto fijo de cada estado (no viene de claude). */
export const TEXTO_ESTADO: Record<TipoEstado, string> = {
  esperando: "Arrancando…",
  trabajando: "Trabajando",
  permiso: "Pide permiso en la terminal",
  atencion: "Te necesita en la terminal",
  turno: "Terminó su turno",
  terminada: "La tarea terminó",
};

/**
 * El payload viene de un proceso externo: no se confía en su forma. Devuelve el evento
 * tipado o `null` si algo no cumple (campos faltantes, tipos raros, `kind` desconocido).
 */
export function validarEvento(p: unknown): HookEvent | null {
  if (typeof p !== "object" || p === null) return null;
  const o = p as Record<string, unknown>;
  const { task_id, kind, tool, file } = o;
  if (typeof task_id !== "string" || task_id === "") return null;
  if (typeof kind !== "string" || !(KINDS as readonly string[]).includes(kind)) return null;
  if (tool !== null && typeof tool !== "string") return null;
  if (file !== null && typeof file !== "string") return null;
  return {
    task_id,
    kind: kind as Kind,
    tool: tool !== null && tool.length > MAX_TOOL ? null : tool,
    file: file !== null && file.length > MAX_FILE ? null : file,
  };
}

/** "Edit · src/login.ts", solo la herramienta si no hay archivo, "Trabajando…" si no hay nada. */
function accionDe(e: HookEvent): string {
  if (e.tool === null || e.tool === "") return "Trabajando…";
  return e.file === null || e.file === "" ? e.tool : `${e.tool} · ${e.file}`;
}

/**
 * Reductor puro: (estado anterior, evento) -> estado nuevo. Sin efectos ni reloj, así
 * cada secuencia de eventos se prueba con simples llamadas. `terminada` es final.
 *
 * `permiso` es pegajoso: ningún hook avisa que Danilo aprobó o rechazó, así que solo lo
 * liberan el `post_tool` de la MISMA herramienta que pidió el permiso, un `stop` o su
 * input en la terminal (`estadoTrasInput`). Un `post_tool` de otra herramienta (paralela
 * o de un subagente) solo actualiza la acción.
 */
export function estadoAgente(prev: EstadoAgente, e: HookEvent): EstadoAgente {
  if (prev.tipo === "terminada") return prev;
  switch (e.kind) {
    case "post_tool":
    case "pre_tool":
      if (prev.tipo === "permiso") {
        const misma =
          e.kind === "post_tool" && prev.herramienta !== null && e.tool === prev.herramienta;
        if (!misma) return { ...prev, accion: accionDe(e) };
      }
      return { tipo: "trabajando", accion: accionDe(e), herramienta: null };
    case "activity":
      if (prev.tipo === "permiso" || prev.tipo === "atencion") return prev;
      return {
        tipo: "trabajando",
        accion: e.tool ? accionDe(e) : (prev.accion ?? "Trabajando…"),
        herramienta: null,
      };
    case "permission":
      return { tipo: "permiso", accion: prev.accion, herramienta: e.tool };
    case "notification":
      if (prev.tipo === "permiso") return prev;
      return { tipo: "atencion", accion: prev.accion, herramienta: null };
    case "stop":
      return { tipo: "turno", accion: prev.accion, herramienta: null };
  }
}

/** Danilo escribió en la terminal de la tarea: lo que esperaba (permiso/atención) se resolvió. */
export function estadoTrasInput(prev: EstadoAgente): EstadoAgente {
  return prev.tipo === "permiso" || prev.tipo === "atencion"
    ? { tipo: "trabajando", accion: prev.accion, herramienta: null }
    : prev;
}

/**
 * Aplica un lote (los eventos de una ventana de 100 ms) en orden. Si en el lote hubo un
 * `permission`/`notification` y al final quedó `trabajando`, gana el aviso: nadie
 * aprueba un permiso en menos de 100 ms, así que esa herramienta no es la respuesta.
 * Sigue haciendo falta con `atencion` (que un `post_tool` sí libera) y con un
 * `post_tool` de la misma herramienta pegado al pedido. La acción sí se actualiza.
 */
export function aplicarLote(prev: EstadoAgente, lote: readonly HookEvent[]): EstadoAgente {
  let s = prev;
  let aviso: EstadoAgente | null = null;
  for (const e of lote) {
    s = estadoAgente(s, e);
    if (s.tipo === "permiso" || s.tipo === "atencion") aviso = s;
  }
  if (aviso !== null && s.tipo === "trabajando") return { ...aviso, accion: s.accion };
  return s;
}

/**
 * Estado en vivo de la tarea `taskId`. Escucha `hook-event` mientras la tarea está viva
 * (hay `taskId` y no terminó), ignora otras tareas y agrupa en lotes de `LOTE_MS`.
 * `estado` es `null` si no hay tarea. `alEscribir` es la señal local "Danilo tecleó en la
 * terminal de la tarea" (sin el contenido): libera `permiso`/`atencion`.
 */
export function useAgentEvents(
  taskId: string | null,
  terminada: boolean,
): { estado: EstadoAgente | null; alEscribir: () => void } {
  // El estado lleva su `taskId`: al cambiar de tarea se parte de `ESPERANDO` sin efectos.
  const [guardado, setGuardado] = useState<{ taskId: string; est: EstadoAgente } | null>(null);

  // Aplica ya el lote pendiente de la tarea actual (lo usa `alEscribir`).
  const vaciarYa = useRef<(() => void) | null>(null);

  useEffect(() => {
    if (!taskId || terminada) return;
    let vivo = true;
    let unlisten: (() => void) | null = null;
    let lote: HookEvent[] = [];
    let timer: ReturnType<typeof setTimeout> | null = null;

    const vaciar = () => {
      if (timer !== null) clearTimeout(timer);
      timer = null;
      const eventos = lote;
      lote = [];
      if (!vivo || eventos.length === 0) return;
      setGuardado((g) => ({
        taskId,
        est: aplicarLote(g !== null && g.taskId === taskId ? g.est : ESPERANDO, eventos),
      }));
    };

    vaciarYa.current = vaciar;

    listen<unknown>("hook-event", (ev) => {
      const e = validarEvento(ev.payload);
      if (e === null || e.task_id !== taskId) return;
      lote.push(e);
      timer ??= setTimeout(vaciar, LOTE_MS);
    }).then(
      (u) => {
        // El componente pudo desmontarse antes de que `listen` resolviera: soltar ya.
        if (vivo) unlisten = u;
        else u();
      },
      () => {}, // sin canal de eventos (p. ej. fuera de Tauri) no hay estado en vivo
    );

    return () => {
      vivo = false;
      vaciarYa.current = null;
      if (timer !== null) clearTimeout(timer);
      unlisten?.();
    };
  }, [taskId, terminada]);

  const alEscribir = useCallback(() => {
    if (!taskId || terminada) return;
    vaciarYa.current?.(); // una tecla dentro de los 100 ms del lote también cuenta
    setGuardado((g) => {
      if (g === null || g.taskId !== taskId) return g;
      const est = estadoTrasInput(g.est);
      return est === g.est ? g : { taskId, est };
    });
  }, [taskId, terminada]);

  const actual = guardado !== null && guardado.taskId === taskId ? guardado.est : ESPERANDO;
  if (terminada) {
    return { estado: { tipo: "terminada", accion: actual.accion, herramienta: null }, alEscribir };
  }
  return { estado: taskId ? actual : null, alEscribir };
}
