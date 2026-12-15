import { invoke } from "@tauri-apps/api/core";
import { mensaje } from "../projects/OpenProject";
import { toProjectError } from "../projects/projectsApi";

/** Una versión de un archivo, como la devuelve `changes_file` (ver `git/versions.rs`). */
export type Version =
  { kind: "text"; text: string } | { kind: "binary" } | { kind: "too_large" } | { kind: "missing" };

/** Respuesta de `changes_file`. */
export interface FileVersions {
  base: Version;
  current: Version;
}

export type Status = "added" | "modified" | "deleted";

/** Un archivo cambiado (ver `ChangedFile` en `git/changes.rs`). */
export interface ChangedFile {
  path: string;
  status: Status;
  additions: number | null;
  deletions: number | null;
  binary: boolean;
}

/** Respuesta de `changes_list`. */
export interface Changes {
  base: string;
  files: ChangedFile[];
  truncated: boolean;
}

const STATUS: readonly string[] = ["added", "modified", "deleted"];
const conteo = (n: unknown) =>
  n === null || (typeof n === "number" && Number.isInteger(n) && n >= 0);

function esArchivo(f: unknown): f is ChangedFile {
  if (typeof f !== "object" || f === null) return false;
  const o = f as Record<string, unknown>;
  return (
    typeof o.path === "string" &&
    typeof o.status === "string" &&
    STATUS.includes(o.status) &&
    conteo(o.additions) &&
    conteo(o.deletions) &&
    typeof o.binary === "boolean"
  );
}

/** Lo que llega de Rust se revisa: si algo no cumple la forma, es un error. */
export function esChanges(r: unknown): r is Changes {
  if (typeof r !== "object" || r === null) return false;
  const o = r as Record<string, unknown>;
  return (
    typeof o.base === "string" &&
    typeof o.truncated === "boolean" &&
    Array.isArray(o.files) &&
    o.files.every(esArchivo)
  );
}

export function esVersion(v: unknown): v is Version {
  if (typeof v !== "object" || v === null) return false;
  const o = v as Record<string, unknown>;
  if (o.kind === "text") return typeof o.text === "string";
  return o.kind === "binary" || o.kind === "too_large" || o.kind === "missing";
}

export function esFileVersions(r: unknown): r is FileVersions {
  if (typeof r !== "object" || r === null) return false;
  const o = r as Record<string, unknown>;
  return esVersion(o.base) && esVersion(o.current);
}

/** Una respuesta con forma rara se rechaza con un error que cae en el texto genérico. */
const verificar = <T>(r: unknown, ok: (x: unknown) => x is T): T => {
  if (ok(r)) return r;
  throw { kind: "forma" };
};

/** La ruta del proyecto y el slug van tal cual: Rust los valida y canonicaliza. */
export const changesList = (path: string, slug: string) =>
  invoke<unknown>("changes_list", { path, slug }).then((r) => verificar(r, esChanges));

/** `file` debe ser una de las rutas de `changesList`; Rust lo verifica. */
export const changesFile = (path: string, slug: string, file: string) =>
  invoke<unknown>("changes_file", { path, slug, file }).then((r) => verificar(r, esFileVersions));

/** Mensaje fijo según el `kind` del error; nunca se muestra texto crudo de Rust. */
export function changesErrorMessage(e: unknown): string {
  const o = typeof e === "object" && e !== null ? (e as Record<string, unknown>) : {};
  switch (o.kind) {
    case "project":
      return mensaje(toProjectError(o.error));
    case "slug":
      return "El nombre del worktree de la tarea no es válido.";
    case "no_worktree":
      return "El worktree de la tarea todavía no existe o ya no está.";
    case "git_error":
      return "git falló al leer los cambios.";
    case "git_missing":
      return "No se encontró git en este equipo.";
    case "file":
      return "Ese archivo no está entre los cambiados.";
    default:
      return "No se pudieron leer los cambios.";
  }
}
