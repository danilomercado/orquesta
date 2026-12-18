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

/** Lo que el hook necesita saber de cada tarea: su id de hooks y si ya terminó. */
export interface TareaEscuchada {
  taskId: string | null;
  terminada: boolean;
}

/**
 * Estado en vivo de varias tareas a la vez, por `taskId`. Un solo oyente de `hook-event`
 * mientras haya alguna tarea viva (con `taskId` y sin terminar); ignora las demás y agrupa
 * los eventos en lotes de `LOTE_MS` (un lote puede traer eventos de varias tareas).
 * `estadoDe` da `null` si la tarea no tiene `taskId` todavía. `alEscribir(taskId)` es la
 * señal local "Danilo tecleó en la terminal de esa tarea" (sin el contenido): libera
 * `permiso`/`atencion` solo de esa tarea.
 */
export function useAgentEvents(tareas: readonly TareaEscuchada[]): {
  estadoDe: (taskId: string | null) => EstadoAgente | null;
  alEscribir: (taskId: string | null) => void;
} {
  const [guardado, setGuardado] = useState<Record<string, EstadoAgente>>({});

  // Ids vivos que ve el oyente (siempre lo último renderizado, sin re-suscribirse).
  const vivas = useRef<ReadonlySet<string>>(new Set());
  const ids = tareas.flatMap((t) => (t.taskId && !t.terminada ? [t.taskId] : []));
  useEffect(() => {
    vivas.current = new Set(ids);
  });
  const hayVivas = ids.length > 0;

  // Se olvida el estado de las tareas que ya no están en la lista (cerradas a mano o todas
  // por cambio de proyecto): si no, `guardado` crecería sin límite. Es el patrón de React
  // para ajustar estado al cambiar lo que llega por props: se corrige durante el render.
  const quedan = new Set(tareas.flatMap((t) => (t.taskId ? [t.taskId] : [])));
  if (Object.keys(guardado).some((id) => !quedan.has(id))) {
    setGuardado(Object.fromEntries(Object.entries(guardado).filter(([id]) => quedan.has(id))));
  }

  // Aplica ya el lote pendiente (lo usa `alEscribir`).
  const vaciarYa = useRef<(() => void) | null>(null);

  useEffect(() => {
    if (!hayVivas) return;
    let vivo = true;
    let unlisten: (() => void) | null = null;
    let lote = new Map<string, HookEvent[]>();
    let timer: ReturnType<typeof setTimeout> | null = null;

    const vaciar = () => {
      if (timer !== null) clearTimeout(timer);
      timer = null;
      const porTarea = lote;
      lote = new Map();
      if (!vivo) return;
      const aplicables = [...porTarea].filter(([id]) => vivas.current.has(id));
      if (aplicables.length === 0) return;
      setGuardado((g) => {
        const sig = { ...g };
        for (const [id, eventos] of aplicables) sig[id] = aplicarLote(g[id] ?? ESPERANDO, eventos);
        return sig;
      });
    };

    vaciarYa.current = vaciar;

    listen<unknown>("hook-event", (ev) => {
      const e = validarEvento(ev.payload);
      if (e === null || !vivas.current.has(e.task_id)) return;
      const lista = lote.get(e.task_id) ?? [];
      lista.push(e);
      lote.set(e.task_id, lista);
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
  }, [hayVivas]);

  const alEscribir = useCallback((taskId: string | null) => {
    if (!taskId || !vivas.current.has(taskId)) return;
    vaciarYa.current?.(); // una tecla dentro de los 100 ms del lote también cuenta
    setGuardado((g) => {
      const prev = g[taskId];
      if (prev === undefined) return g;
      const est = estadoTrasInput(prev);
      return est === prev ? g : { ...g, [taskId]: est };
    });
  }, []);

  const estadoDe = (taskId: string | null): EstadoAgente | null => {
    if (!taskId) return null;
    const actual = guardado[taskId] ?? ESPERANDO;
    if (tareas.some((t) => t.taskId === taskId && t.terminada)) {
      return { tipo: "terminada", accion: actual.accion, herramienta: null };
    }
    return actual;
  };
  return { estadoDe, alEscribir };
}
