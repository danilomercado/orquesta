import { invoke, type Channel } from "@tauri-apps/api/core";
import { mensaje } from "../projects/OpenProject";
import { toProjectError } from "../projects/projectsApi";
import type { PtyMsg } from "../terminal/usePty";

/** Tope del prompt en caracteres Unicode (mismo que `validate_prompt` en Rust). */
export const MAX_PROMPT = 8000;

/** Largo como lo cuenta Rust: caracteres Unicode del texto sin espacios en los bordes. */
export const largoPrompt = (s: string): number => [...s.trim()].length;

/** Lo que devuelve `task_start`. */
export interface TaskStarted {
  pty_id: string;
  slug: string;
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

/** Mensaje fijo según el `kind` (y `reason`) de `TaskError`; nunca se muestra texto crudo. */
export function taskErrorMessage(e: unknown): string {
  const o = typeof e === "object" && e !== null ? (e as Record<string, unknown>) : {};
  switch (o.kind) {
    case "project":
      return mensaje(toProjectError(o.error));
    case "member":
      return "El agente elegido ya no está en el equipo o no desarrolla.";
    case "prompt":
      return typeof o.reason === "string" && Object.prototype.hasOwnProperty.call(PROMPT, o.reason)
        ? PROMPT[o.reason]
        : "El prompt no es válido.";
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
