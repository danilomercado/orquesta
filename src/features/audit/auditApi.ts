import { invoke, type Channel } from "@tauri-apps/api/core";
import { mensaje } from "../projects/OpenProject";
import { toProjectError } from "../projects/projectsApi";
import type { PtyMsg } from "../terminal/usePty";

/** Lo que devuelve `audit_start`: la terminal del auditor y su id en los eventos (`a-N`). */
export interface AuditStarted {
  pty_id: string;
  task_id: string;
}

const esStarted = (r: unknown): r is AuditStarted => {
  if (typeof r !== "object" || r === null) return false;
  const o = r as Record<string, unknown>;
  return typeof o.pty_id === "string" && typeof o.task_id === "string" && o.task_id !== "";
};

/**
 * Todo viaja tal cual: Rust ubica el worktree, valida el miembro, genera el diff y arma el
 * comando. El front no manda rutas de archivos ni prompts.
 */
export const auditStart = (
  path: string,
  slug: string,
  auditId: string,
  rows: number,
  cols: number,
  onEvent: Channel<PtyMsg>,
) =>
  invoke<unknown>("audit_start", { path, slug, auditId, rows, cols, onEvent }).then((r) => {
    if (esStarted(r)) return r;
    throw { kind: "forma" };
  });

/** Cierra la terminal del auditor. Responde cuando Rust ya liberó al auditor. */
export const auditStop = (ptyId: string) => invoke<unknown>("pty_close", { id: ptyId });

/** Mensaje fijo según el `kind` de `AuditStartError`; nunca se muestra texto crudo. */
export function auditErrorMessage(e: unknown): string {
  const o = typeof e === "object" && e !== null ? (e as Record<string, unknown>) : {};
  switch (o.kind) {
    case "project":
      return mensaje(toProjectError(o.error));
    case "slug":
      return "El nombre del worktree de la tarea no es válido.";
    case "member":
      return "El agente elegido ya no está en el equipo.";
    case "not_auditor":
      return "El agente elegido no audita.";
    case "not_finished":
      return "Quien desarrolla la tarea todavía no terminó. Esperá a que termine.";
    case "task_gone":
      return "La tarea ya no existe o su worktree no está completo.";
    case "member_busy":
      return "Ese agente ya está auditando otra tarea.";
    case "audit_busy":
      return "Ya hay una auditoría corriendo sobre esta tarea.";
    case "project_busy":
      return "Hay otra acción sobre este proyecto en curso. Esperá a que termine y reintentá.";
    case "claude_missing":
      return "No se encontró claude.exe. Instalá Claude Code con el instalador nativo.";
    case "too_many_terminals":
      return "Hay demasiadas terminales abiertas.";
    case "pty":
      return "No se pudo abrir la terminal de claude.";
    case "hooks":
      return "No está disponible el canal de eventos de la app.";
    case "git":
      return "git no pudo preparar los cambios para auditar.";
    case "diff":
      return "No se pudo guardar el diff para el auditor.";
    case "interrupted":
      return "La auditoría se interrumpió antes de arrancar.";
    default:
      return "No se pudo arrancar la auditoría.";
  }
}

export type Severidad = "alta" | "media" | "baja";
export const SEVERIDADES: readonly Severidad[] = ["alta", "media", "baja"];

/** Una observación del auditor (ya validada por Rust; acá se vuelve a revisar la forma). */
export interface Observacion {
  archivo: string;
  linea: number | null;
  severidad: Severidad;
  texto: string;
}

/** Contenido de un evento `audit-findings`. */
export interface Hallazgos {
  estado: "ok" | "invalido";
  observaciones: Observacion[];
  descartadas: number;
}

/** Topes del lado de Rust (`findings.rs`): lo que los pase no es de fiar. */
const MAX_OBS = 200;
const MAX_ARCHIVO = 512;
const MAX_TEXTO = 2000;

/** Largo en code points (como `chars().count()` de Rust), no en unidades UTF-16 de `.length`. */
function largo(s: string): number {
  let n = 0;
  for (const _c of s) {
    void _c;
    n++;
  }
  return n;
}

function observacion(x: unknown): Observacion | null {
  if (typeof x !== "object" || x === null) return null;
  const { archivo, linea, severidad, texto } = x as Record<string, unknown>;
  if (typeof archivo !== "string" || archivo === "" || largo(archivo) > MAX_ARCHIVO) return null;
  if (typeof texto !== "string" || largo(texto) > MAX_TEXTO) return null;
  if (!SEVERIDADES.includes(severidad as Severidad)) return null;
  if (linea !== null && linea !== undefined) {
    if (typeof linea !== "number" || !Number.isInteger(linea) || linea < 1) return null;
  }
  return { archivo, linea: linea ?? null, severidad: severidad as Severidad, texto };
}

/**
 * El payload de `audit-findings` viene de otro proceso: no se confía en su forma. Devuelve
 * `{ taskId, hallazgos }` o `null` si algo no cumple (se ignora el evento entero).
 */
export function validarHallazgos(p: unknown): { taskId: string; hallazgos: Hallazgos } | null {
  if (typeof p !== "object" || p === null) return null;
  const o = p as Record<string, unknown>;
  if (typeof o.task_id !== "string" || o.task_id === "") return null;
  if (o.estado !== "ok" && o.estado !== "invalido") return null;
  if (!Array.isArray(o.observaciones) || o.observaciones.length > MAX_OBS) return null;
  const d = o.descartadas;
  if (typeof d !== "number" || !Number.isInteger(d) || d < 0) return null;
  const observaciones: Observacion[] = [];
  for (const x of o.observaciones) {
    const ob = observacion(x);
    if (ob === null) return null;
    observaciones.push(ob);
  }
  return { taskId: o.task_id, hallazgos: { estado: o.estado, observaciones, descartadas: d } };
}
