// json y toml no están: sin worker (json) o sin definición (toml) no tienen resaltado,
// así que caen en `plaintext`.
const POR_EXTENSION: Record<string, string> = {
  ts: "typescript",
  tsx: "typescript",
  js: "javascript",
  jsx: "javascript",
  css: "css",
  html: "html",
  md: "markdown",
  rs: "rust",
  py: "python",
  yaml: "yaml",
  yml: "yaml",
};

/** Lenguaje de Monaco según la extensión de la ruta; lo desconocido es `plaintext`. */
export function languageFor(path: string): string {
  const name = path.split("/").pop() ?? "";
  const i = name.lastIndexOf(".");
  if (i <= 0) return "plaintext";
  return POR_EXTENSION[name.slice(i + 1).toLowerCase()] ?? "plaintext";
}
