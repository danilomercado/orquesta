/** Una versión de un archivo, como la devuelve `changes_file` (ver `git/versions.rs`). */
export type Version =
  { kind: "text"; text: string } | { kind: "binary" } | { kind: "too_large" } | { kind: "missing" };

/** Respuesta de `changes_file`. */
export interface FileVersions {
  base: Version;
  current: Version;
}
