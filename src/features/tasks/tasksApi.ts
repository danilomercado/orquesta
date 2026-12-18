import { invoke, type Channel } from "@tauri-apps/api/core";
import { mensaje } from "../projects/OpenProject";
import { toProjectError } from "../projects/projectsApi";
import type { PtyMsg } from "../terminal/usePty";

/** Tope del prompt en caracteres Unicode (mismo que `validate_prompt` en Rust). */
export const MAX_PROMPT = 8000;

/**
 * `str::trim` de Rust recorta la propiedad Unicode White_Space: el `\s` de JS menos U+FEFF
 * y más U+0085. Por eso el `trim` de JS no sirve para predecir lo que decide Rust.
 */
const ESPACIOS = new Set<number>([
  0x20,
  0x85,
  0xa0,
  0x1680,
  0x2028,
  0x2029,
  0x202f,
  0x205f,
  0x3000,
  ...Array.from({ length: 5 }, (_, k) => 9 + k), // U+0009..U+000D
  ...Array.from({ length: 11 }, (_, k) => 0x2000 + k), // U+2000..U+200A
]);
const esEspacio = (c: string) => ESPACIOS.has(c.codePointAt(0) ?? -1);

/** Recorta por los dos extremos en tiempo lineal (sin regex: no hay retroceso que explotar). */
export function recortar(s: string): string {
  const cps = [...s];
  let i = 0;
  let j = cps.length;
  while (i < j && esEspacio(cps[i])) i++;
  while (j > i && esEspacio(cps[j - 1])) j--;
  return cps.slice(i, j).join("");
}

/** Largo como lo cuenta Rust: caracteres Unicode del texto sin espacios en los bordes. */
export const largoPrompt = (s: string): number => [...recortar(s)].length;

/** Mismos chequeos y orden que `validate_prompt` de Rust, solo para avisar antes de enviar. */
export function problemaPrompt(s: string): "empty" | "too_long" | "nul" | "hidden" | null {
  const t = recortar(s);
  if (t.includes("\0")) return "nul";
  let n = 0;
  for (const ch of t) {
    const cp = ch.codePointAt(0) ?? 0;
    if (cp >= 0xe0000 && cp <= 0xe007f) return "hidden";
    n++;
  }
  if (n === 0) return "empty";
  return n > MAX_PROMPT ? "too_long" : null;
}

/** Lo que devuelve `task_start`. */
export interface TaskStarted {
  pty_id: string;
  slug: string;
  /** Identifica la tarea en los `hook-event`. */
  task_id: string;
}

/** Todo viaja tal cual: Rust valida el proyecto, el agente y el prompt, y arma el comando. */
export const taskStart = (
  path: string,
  prompt: string,
  devId: string,
  rows: number,
  cols: number,
  onEvent: Channel<PtyMsg>,
) => invoke<TaskStarted>("task_start", { path, prompt, devId, rows, cols, onEvent });

/** Slug que tocaría hoy; no reserva nada. */
export const taskPreview = (path: string, prompt: string) =>
  invoke<{ slug: string }>("task_preview", { path, prompt });

const PROMPT: Record<string, string> = {
  empty: "Escribí qué tiene que hacer el agente.",
  too_long: "El prompt admite hasta 8000 caracteres.",
  nul: "El prompt no puede tener caracteres nulos.",
  hidden: "El prompt tiene caracteres invisibles que no se admiten.",
};

/** Mensaje fijo de una razón de `prompt` (también la usa la validación local). */
export const mensajePrompt = (reason: unknown): string =>
  typeof reason === "string" && Object.prototype.hasOwnProperty.call(PROMPT, reason)
    ? PROMPT[reason]
    : "El prompt no es válido.";

/** Mensaje fijo según el `kind` (y `reason`) de `TaskError`; nunca se muestra texto crudo. */
export function taskErrorMessage(e: unknown): string {
  const o = typeof e === "object" && e !== null ? (e as Record<string, unknown>) : {};
  switch (o.kind) {
    case "project":
      return mensaje(toProjectError(o.error));
    case "member":
      return "El agente elegido ya no está en el equipo o no desarrolla.";
    case "prompt":
      return mensajePrompt(o.reason);
    case "member_busy":
      return "Ese agente ya tiene una tarea corriendo en este proyecto.";
    case "too_many_tasks":
      return "Ya hay 3 tareas corriendo. Esperá a que termine alguna.";
    case "slug":
      return "No se pudo armar un nombre libre para el worktree.";
    case "claude_missing":
      return "No se encontró claude.exe. Instalá Claude Code con el instalador nativo.";
    case "exclude":
      return "No se pudo preparar .git/info/exclude del proyecto.";
    case "too_many_terminals":
      return "Hay demasiadas terminales abiertas.";
    case "pty":
      return "No se pudo abrir la terminal de claude.";
    default:
      return "No se pudo arrancar la tarea.";
  }
}
