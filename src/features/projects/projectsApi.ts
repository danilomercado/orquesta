import { invoke } from "@tauri-apps/api/core";

/** Lo que Rust devuelve de un proyecto ya validado. */
export interface Project {
  path: string;
  name: string;
}

/** Error de Rust: `{kind: ...}` (ver `ProjectError` en projects/mod.rs). */
export interface ProjectError {
  kind: string;
  message?: string;
}

/** Normaliza lo que rechaza `invoke`: si no tiene forma de ProjectError, `io` genérico. */
export function toProjectError(e: unknown): ProjectError {
  if (typeof e === "object" && e !== null && typeof (e as { kind?: unknown }).kind === "string") {
    return e as ProjectError;
  }
  return { kind: "io" };
}

/** Abre el selector nativo (lo abre Rust con opciones fijas). `null` = canceló. */
export const projectPick = () => invoke<string | null>("project_pick");
/** La ruta va tal cual: Rust la valida y canonicaliza. */
export const projectOpen = (path: string) => invoke<Project>("project_open", { path });
export const projectRecent = () => invoke<Project[]>("project_recent");
export const projectInit = (path: string) => invoke<Project>("project_init", { path });
