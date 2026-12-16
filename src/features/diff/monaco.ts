import { loader } from "@monaco-editor/react";
import * as monaco from "monaco-editor/editor/editor.api";
import EditorWorker from "monaco-editor/editor/editor.worker?worker";
// Resaltado de sintaxis (monarch, corre en el hilo principal, sin workers). Solo los
// lenguajes de la tabla de `languages.ts`; json y toml quedan como texto plano.
import "monaco-editor/languages/definitions/css/register";
import "monaco-editor/languages/definitions/html/register";
import "monaco-editor/languages/definitions/javascript/register";
import "monaco-editor/languages/definitions/markdown/register";
import "monaco-editor/languages/definitions/python/register";
import "monaco-editor/languages/definitions/rust/register";
import "monaco-editor/languages/definitions/typescript/register";
import "monaco-editor/languages/definitions/yaml/register";

export const THEME = "orquesta";

/** Valor de una variable CSS del documento (los tokens de `tokens.css`), o `fallback`. */
function token(name: string, fallback: string): string {
  const v = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return /^#[0-9a-f]{6}$/i.test(v) ? v : fallback;
}

/** Tema oscuro con los tokens de DESIGN.md. Sin violeta: esa tinta es solo del auditor. */
export function defineTheme(): void {
  const dev = token("--dev", "#FF8A3D");
  const bad = token("--bad", "#FF4D6D");
  const text = token("--text", "#ECE8F5");
  const faint = token("--faint", "#8F88AB");
  monaco.editor.defineTheme(THEME, {
    base: "vs-dark",
    inherit: true,
    rules: [],
    colors: {
      "editor.background": token("--panel", "#12101D"),
      "editor.foreground": text,
      "editorLineNumber.foreground": faint,
      "editorLineNumber.activeForeground": text,
      "diffEditor.insertedLineBackground": `${dev}26`,
      "diffEditor.insertedTextBackground": `${dev}40`,
      "diffEditor.removedLineBackground": `${bad}26`,
      "diffEditor.removedTextBackground": `${bad}40`,
    },
  });
}

let listo = false;

/**
 * Prepara Monaco una sola vez, antes de montar cualquier editor: el Monaco del bundle
 * (sin esto el loader lo bajaría de un CDN), el worker local y el tema.
 */
export function setupMonaco(): void {
  if (listo) return;
  self.MonacoEnvironment = { getWorker: () => new EditorWorker() };
  loader.config({ monaco });
  defineTheme();
  listo = true; // al final: si algo tira, la próxima llamada reintenta
}
