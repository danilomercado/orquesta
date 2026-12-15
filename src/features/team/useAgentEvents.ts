import { useEffect, useState } from "react";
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
}

export const ESPERANDO: EstadoAgente = { tipo: "esperando", accion: null };
export const TERMINADA: EstadoAgente = { tipo: "terminada", accion: null };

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
  return { task_id, kind: kind as Kind, tool, file };
}

/** "Edit · src/login.ts", solo la herramienta si no hay archivo, "Trabajando…" si no hay nada. */
function accionDe(e: HookEvent): string {
  if (e.tool === null || e.tool === "") return "Trabajando…";
  return e.file === null || e.file === "" ? e.tool : `${e.tool} · ${e.file}`;
}

/**
 * Reductor puro: (estado anterior, evento) -> estado nuevo. Sin efectos ni reloj, así
 * cada secuencia de eventos se prueba con simples llamadas. `terminada` es final.
 */
export function estadoAgente(prev: EstadoAgente, e: HookEvent): EstadoAgente {
  if (prev.tipo === "terminada") return prev;
  switch (e.kind) {
    case "post_tool":
    case "pre_tool":
    case "activity":
      return { tipo: "trabajando", accion: accionDe(e) };
    case "permission":
      return { tipo: "permiso", accion: prev.accion };
    case "notification":
      return { tipo: "atencion", accion: prev.accion };
    case "stop":
      return { tipo: "turno", accion: prev.accion };
  }
}

/**
 * Aplica un lote (los eventos de una ventana de 100 ms) en orden. Si en el lote hubo un
 * `permission`/`notification` y al final quedó `trabajando`, gana el aviso: una
 * herramienta que llega en el mismo lote no puede ser la respuesta a un permiso que
 * Danilo todavía no vio (100 ms), y perder el aviso lo dejaría esperando sin saberlo.
 * La acción sí se actualiza. El próximo evento fuera del lote lo limpia.
 */
export function aplicarLote(prev: EstadoAgente, lote: readonly HookEvent[]): EstadoAgente {
  let s = prev;
  let aviso: TipoEstado | null = null;
  for (const e of lote) {
    s = estadoAgente(s, e);
    if (s.tipo === "permiso" || s.tipo === "atencion") aviso = s.tipo;
  }
  if (aviso !== null && s.tipo === "trabajando") return { tipo: aviso, accion: s.accion };
  return s;
}

/**
 * Estado en vivo de la tarea `taskId`. Escucha `hook-event` mientras la tarea está viva
 * (hay `taskId` y no terminó), ignora otras tareas y agrupa en lotes de `LOTE_MS`.
 * Devuelve `null` si no hay tarea.
 */
export function useAgentEvents(taskId: string | null, terminada: boolean): EstadoAgente | null {
  // El estado lleva su `taskId`: al cambiar de tarea se parte de `ESPERANDO` sin efectos.
  const [guardado, setGuardado] = useState<{ taskId: string; est: EstadoAgente } | null>(null);

  useEffect(() => {
    if (!taskId || terminada) return;
    let vivo = true;
    let unlisten: (() => void) | null = null;
    let lote: HookEvent[] = [];
    let timer: ReturnType<typeof setTimeout> | null = null;

    const vaciar = () => {
      timer = null;
      const eventos = lote;
      lote = [];
      if (!vivo || eventos.length === 0) return;
      setGuardado((g) => ({
        taskId,
        est: aplicarLote(g !== null && g.taskId === taskId ? g.est : ESPERANDO, eventos),
      }));
    };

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
      if (timer !== null) clearTimeout(timer);
      unlisten?.();
    };
  }, [taskId, terminada]);

  if (terminada) return TERMINADA;
  if (!taskId) return null;
  return guardado !== null && guardado.taskId === taskId ? guardado.est : ESPERANDO;
}
