import { DiffEditor } from "@monaco-editor/react";
import type { Version } from "../changes/changesApi";
import { languageFor } from "./languages";
import { setupMonaco, THEME } from "./monaco";

interface Props {
  path: string;
  base: Version;
  current: Version;
}

const OPTIONS = {
  readOnly: true,
  originalEditable: false,
  renderSideBySide: true,
  // En línea cuando el panel es angosto (menos de 700 px).
  useInlineViewWhenSpaceIsLimited: true,
  renderSideBySideInlineBreakpoint: 700,
  minimap: { enabled: false },
  // El texto lo escribe el agente: ni enlaces con Ctrl+clic ni hover que abran algo.
  links: false,
  hover: { enabled: "off" },
  automaticLayout: true,
  scrollBeyondLastLine: false,
  fontFamily: '"Geist Mono", ui-monospace, Consolas, monospace',
  fontSize: 12.5,
} as const;

/** Un archivo sin versión de ese lado (agregado o borrado) se compara contra vacío. */
const textOf = (v: Version) => (v.kind === "text" ? v.text : "");

/** Diff de solo lectura de un archivo. Los textos van como modelos de Monaco, nunca como HTML. */
export function DiffView({ path, base, current }: Props) {
  const kinds = [base.kind, current.kind];
  const aviso = kinds.includes("binary")
    ? "Archivo binario: no se puede mostrar."
    : kinds.includes("too_large")
      ? "Archivo muy grande (más de 1 MB)."
      : null;
  if (aviso) return <p className="diff-note">{aviso}</p>;

  setupMonaco();
  return (
    <DiffEditor
      original={textOf(base)}
      modified={textOf(current)}
      language={languageFor(path)}
      theme={THEME}
      options={OPTIONS}
    />
  );
}
