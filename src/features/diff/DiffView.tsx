import { useEffect, useRef } from "react";
import { DiffEditor, type DiffOnMount } from "@monaco-editor/react";
import type { Version } from "../changes/changesApi";
import { languageFor } from "./languages";
import { setupMonaco, THEME } from "./monaco";

/** Pedido de llevar el diff a una línea del lado modificado. Cada clic crea un objeto nuevo. */
export interface IrA {
  linea: number;
}

type ModifiedEditor = ReturnType<Parameters<DiffOnMount>[0]["getModifiedEditor"]>;

/** Líneas del lado modificado que ocupa un bloque, y si Danilo ya lo aceptó. */
export interface Marca {
  desde: number;
  hasta: number;
  aceptado: boolean;
}

interface Props {
  path: string;
  base: Version;
  current: Version;
  /** Si llega, el lado modificado se centra en esa línea (con el texto ya cargado). */
  irA?: IrA;
  /** Decoraciones de los bloques (aceptado / sin decidir) sobre el lado modificado. */
  marcas?: readonly Marca[];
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
export function DiffView({ path, base, current, irA, marcas }: Props) {
  const editor = useRef<Parameters<DiffOnMount>[0] | null>(null);
  const colecciones = useRef<ReturnType<ModifiedEditor["createDecorationsCollection"]> | null>(
    null,
  );
  // Salto pendiente: se cumple cuando el editor existe y el modelo ya tiene el texto actual
  // (la librería crea el editor y carga los textos después del primer render).
  const pendiente = useRef<IrA | null>(null);
  const textoActual = textOf(current);
  // Monaco elige el fin de línea del modelo (el mayoritario: un archivo CRLF queda en "\r\n"),
  // así que se le pide el texto con "\n" (`getValue(1)`, EndOfLinePreference.LF) y se compara
  // contra el texto del archivo llevado a "\n".
  const normalizado = textoActual.replace(/\r\n?/g, "\n");
  const revelar = () => {
    const p = pendiente.current;
    const lado = editor.current?.getModifiedEditor();
    const modelo = lado?.getModel();
    if (p === null || !lado || !modelo || modelo.getValue(1) !== normalizado) return;
    const linea = Math.max(1, Math.min(p.linea, modelo.getLineCount()));
    lado.revealLineInCenter(linea);
    lado.setPosition({ lineNumber: linea, column: 1 });
    pendiente.current = null;
  };
  // Decoraciones por línea completa: clases globales de `App.css` (`bloque-*`). Se vuelven a
  // poner cuando cambian las marcas o el texto (el modelo de Monaco se actualiza después).
  const pintar = () => {
    const lado = editor.current?.getModifiedEditor();
    const modelo = lado?.getModel();
    if (!lado || !modelo || typeof lado.createDecorationsCollection !== "function") return;
    const ultima = modelo.getLineCount();
    const decos = (marcas ?? [])
      .filter((m) => m.desde <= ultima)
      .map((m) => {
        const sufijo = m.aceptado ? "ok" : "pend";
        return {
          range: {
            startLineNumber: Math.max(1, m.desde),
            startColumn: 1,
            endLineNumber: Math.min(ultima, Math.max(m.desde, m.hasta)),
            endColumn: 1,
          },
          options: {
            isWholeLine: true,
            className: `bloque-${sufijo}`,
            linesDecorationsClassName: `bloque-gut-${sufijo}`,
          },
        };
      });
    if (colecciones.current) colecciones.current.set(decos);
    else colecciones.current = lado.createDecorationsCollection(decos);
  };
  useEffect(() => {
    pintar();
    // `pintar` solo lee refs y `marcas`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [marcas, textoActual]);
  useEffect(() => {
    pendiente.current = irA ?? null;
    revelar();
    // `revelar` solo lee refs y `textoActual`: se reintenta cuando cambian el pedido o el texto.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [irA, textoActual]);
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
      colecciones.current = null;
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
        colecciones.current = null;
        revelar();
        pintar();
      }}
    />
  );
}
