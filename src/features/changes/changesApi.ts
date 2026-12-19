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

/** Respuesta de `changes_apply`: el merge ya está hecho; `cleaned` dice si también se limpió. */
export interface Applied {
  cleaned: boolean;
}

/** Respuesta de `changes_list`. */
export interface Changes {
  base: string;
  files: ChangedFile[];
  truncated: boolean;
  /** Rama actual de la raíz, a la que aplicaría la tarea; `null` con HEAD suelto. */
  root_branch: string | null;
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
    (o.root_branch === null || typeof o.root_branch === "string") &&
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

/** Un bloque del diff de un archivo (ver `HunkInfo` en `git/hunks.rs`). `fn` llega `null`, no ausente. */
export interface Hunk {
  id: string;
  old_start: number;
  old_lines: number;
  new_start: number;
  new_lines: number;
  fn: string | null;
}

/** Respuesta de `changes_hunks`. `whole`: el archivo es un solo bloque (todo o nada) y `hunks` va vacía. */
export interface FileHunks {
  whole: boolean;
  hunks: Hunk[];
}

const natural = (n: unknown) => typeof n === "number" && Number.isInteger(n) && n >= 0;

function esHunk(h: unknown): h is Hunk {
  if (typeof h !== "object" || h === null) return false;
  const o = h as Record<string, unknown>;
  return (
    typeof o.id === "string" &&
    o.id !== "" &&
    natural(o.old_start) &&
    natural(o.old_lines) &&
    natural(o.new_start) &&
    natural(o.new_lines) &&
    (o.fn === null || typeof o.fn === "string")
  );
}

/** Campos de más se ignoran (como en los demás validadores); faltantes o de otro tipo, no. */
export function esFileHunks(r: unknown): r is FileHunks {
  if (typeof r !== "object" || r === null) return false;
  const o = r as Record<string, unknown>;
  return typeof o.whole === "boolean" && Array.isArray(o.hunks) && o.hunks.every(esHunk);
}

/** Bloques de `file` (una de las rutas de `changesList`); Rust valida todo y regenera el diff. */
export const changesHunks = (path: string, slug: string, file: string) =>
  invoke<unknown>("changes_hunks", { path, slug, file }).then((r) => verificar(r, esFileHunks));

/**
 * Revierte un bloque en el worktree, sin vuelta atrás. `hunkId` es el `id` tal cual llegó de
 * `changesHunks`; Tauri espera el argumento como `hunk_id`. Rust busca el id en un diff
 * recién generado: si ya no está da `hunk` y no toca nada. Para archivos `whole` no sirve
 * (da `hunk`): se usa `changesReject`.
 */
export const changesRejectHunk = (path: string, slug: string, file: string, hunkId: string) =>
  invoke<unknown>("changes_reject_hunk", { path, slug, file, hunkId }).then(() => undefined);

export function esApplied(r: unknown): r is Applied {
  return (
    typeof r === "object" &&
    r !== null &&
    typeof (r as Record<string, unknown>).cleaned === "boolean"
  );
}

/** `file` debe ser una de las rutas de `changesList`; Rust lo verifica. Devuelve `null` (sin datos). */
export const changesReject = (path: string, slug: string, file: string) =>
  invoke<unknown>("changes_reject", { path, slug, file }).then(() => undefined);

export const changesDiscard = (path: string, slug: string) =>
  invoke<unknown>("changes_discard", { path, slug }).then(() => undefined);

/**
 * `branch` es `root_branch` TAL CUAL llegó de `changes_list` (nunca el texto limpiado para
 * mostrar): Rust lo compara con la rama real de la raíz y, si no coincide, no toca nada.
 * `cleaned: false` = el merge se hizo pero el worktree y la rama no se pudieron borrar. */
export const changesApply = (path: string, slug: string, branch: string) =>
  invoke<unknown>("changes_apply", { path, slug, branch }).then((r) => verificar(r, esApplied));

/** Qué estaba haciendo la app cuando falló: algunos kinds se explican distinto según la acción. */
export type Accion = "listar" | "rechazar" | "rechazar_bloque" | "aplicar" | "descartar";

const TOPE_LISTA = 20;

/** Lo que Rust manda como texto (claves, rutas) se muestra limpio: sin control ni bidi, y acotado. */
export function limpio(x: string): string {
  // Por puntos de código (no por unidades UTF-16): no se parte un carácter en dos.
  const chars = Array.from(x);
  let s = "";
  for (const ch of chars.slice(0, 200)) {
    const c = ch.codePointAt(0) ?? 0;
    const raro =
      c < 32 ||
      (c >= 127 && c <= 159) ||
      c === 0x061c ||
      (c >= 0x200b && c <= 0x200f) ||
      c === 0x2028 ||
      c === 0x2029 ||
      (c >= 0x202a && c <= 0x202e) ||
      (c >= 0x2066 && c <= 0x2069) ||
      c === 0xfeff;
    s += raro ? "?" : ch;
  }
  return chars.length > 200 ? `${s}…` : s;
}

/** " (a, b)" con hasta 20 elementos de texto, o "" si no llegó una lista de textos. */
function lista(v: unknown): string {
  if (!Array.isArray(v) || !v.every((x) => typeof x === "string") || v.length === 0) return "";
  const resto = v.length - TOPE_LISTA;
  const txt = (v as string[]).slice(0, TOPE_LISTA).map(limpio).join(", ");
  return ` (${txt}${resto > 0 ? `, y ${resto} más` : ""})`;
}

const POR_ACCION: Record<Accion, { git: string; otro: string }> = {
  listar: { git: "git falló al leer los cambios.", otro: "No se pudieron leer los cambios." },
  rechazar: {
    git: "git falló al rechazar el archivo. Si sigue fallando, resolvelo a mano.",
    otro: "No se pudo rechazar el archivo.",
  },
  rechazar_bloque: {
    git: "git falló al rechazar el bloque. Recargá la lista y revisalo.",
    otro: "No se pudo rechazar el bloque.",
  },
  aplicar: {
    git: "git falló al aplicar la tarea. Podés reintentar; si sigue, revisalo con git.",
    otro: "No se pudo aplicar la tarea.",
  },
  descartar: {
    git: "git falló al descartar la tarea. Reintentar completa lo que quedó a medias.",
    otro: "No se pudo descartar la tarea.",
  },
};

/** Mensaje fijo según el `kind` del error; nunca se muestra texto crudo de Rust. */
export function changesErrorMessage(e: unknown, accion: Accion = "listar"): string {
  const o = typeof e === "object" && e !== null ? (e as Record<string, unknown>) : {};
  switch (o.kind) {
    case "project":
      return mensaje(toProjectError(o.error));
    case "slug":
      return "El nombre del worktree de la tarea no es válido.";
    case "no_worktree":
      return "El worktree de la tarea todavía no existe o ya no está.";
    case "git_error":
      return POR_ACCION[accion].git;
    case "git_missing":
      return "No se encontró git en este equipo.";
    case "file":
      return "Ese archivo no está entre los cambiados.";
    case "branch_changed":
      return "La rama de la raíz cambió desde que abriste la lista. Revisala y volvé a confirmar.";
    case "hunk":
      return "El bloque ya no está o no se pudo revertir. Recargá la lista.";
    case "too_large":
      return "El diff de este archivo es demasiado grande para decidirlo por bloques. Se decide entero.";
    case "busy":
      return "La tarea sigue corriendo. Esperá a que termine.";
    case "project_busy":
      return "Hay otra acción sobre este proyecto en curso. Esperá a que termine y reintentá.";
    case "branch":
      return "La rama del worktree no es la de esta tarea, o la raíz del proyecto está parada en ella. No se tocó nada.";
    case "detached":
      return "La raíz del proyecto no está en una rama (HEAD suelto). Pasate a una rama y reintentá.";
    case "in_progress":
      return "La raíz del proyecto tiene un merge, cherry-pick, revert o rebase sin terminar. Terminalo o abortalo y reintentá.";
    case "dirty":
      return "La raíz del proyecto tiene cambios sin commitear en archivos con seguimiento. Commitealos o guardalos con stash y reintentá.";
    case "uncommitted":
      return "Hay algo en el worktree que no se puede commitear automáticamente (por ejemplo un repo anidado o un submódulo con cambios). Resolvelo a mano o descartá la tarea.";
    case "git_programs":
      return `La config local del repo (.git/config) define programas que git ejecutaría${lista(o.keys)}. Por seguridad Orquesta no lista, rechaza ni aplica cambios así. Si es legítimo (por ejemplo git lfs install --local), pasalo a la config global de git; si no, descartá la tarea.`;
    case "claude_dir":
      return `La tarea toca archivos bajo .claude/${lista(o.paths)}. Orquesta no los aplica. Resolvelo a mano o descartá la tarea.`;
    case "empty":
      return "La tarea no tiene cambios para aplicar.";
    case "conflict":
      return "El merge tuvo conflictos y se abortó. La rama de la raíz quedó como estaba.";
    case "git_identity":
      return "Falta configurar user.name y user.email en git. Configuralos y reintentá.";
    case "links":
      return "Una ruta de los cambios pasa por un enlace (o tiene un nombre que no se puede comprobar con seguridad). No se tocó nada. Resolvelo a mano o descartá la tarea.";
    case "would_overwrite":
      return "Una ruta de los cambios choca con algo que ya existe en la raíz del proyecto (puede ser un archivo contra una carpeta, o una diferencia de mayúsculas). No se tocó nada. Resolvelo a mano o descartá la tarea.";
    case "root_dirty_after_error":
      return "Algo falló y la raíz del proyecto puede no haber quedado como estaba (a veces el merge igual se hizo). Revisala con git (status y log) antes de seguir.";
    default:
      return POR_ACCION[accion].otro;
  }
}
