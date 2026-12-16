import { useEffect, useRef } from "react";
import { DiffEditor, type DiffOnMount } from "@monaco-editor/react";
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
  const editor = useRef<Parameters<DiffOnMount>[0] | null>(null);
  // Al desmontar, `DiffEditor` (4.7) dispone los modelos ANTES de que el widget suelte los
  // suyos y Monaco tira "TextModel got disposed before DiffEditorWidget model got reset".
  // React corre el cleanup del padre antes que el del hijo, así que este corre primero:
  // suelta los modelos del widget (`setModel(null)`) y recién después los dispone. Cuando
  // la librería limpia, el widget ya no tiene modelo (su `getModel()?.…` no hace nada) y
  // solo dispone el widget; los modelos no quedan colgados porque los disponemos acá.
  useEffect(
    () => () => {
      const ed = editor.current;
      editor.current = null;
      if (ed === null) return;
      try {
        const m = ed.getModel();
        ed.setModel(null);
        m?.original.dispose();
        m?.modified.dispose();
      } catch {
        // Si la librería ya había limpiado (otro orden), no queda nada por soltar.
      }
    },
    [],
  );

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
      onMount={(ed) => {
        editor.current = ed;
      }}
    />
  );
}
