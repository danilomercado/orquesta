import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";

const h = vi.hoisted(() => ({
  editor: vi.fn<(p: Record<string, unknown>) => void>(),
  setup: vi.fn(),
  /** Orden de lo que pasa al desmontar: nuestro cleanup contra el de la librería. */
  log: [] as string[],
}));

vi.mock("@monaco-editor/react", async () => {
  const { useEffect } = await import("react");
  return {
    // Como la real: avisa `onMount` con el editor y, al desmontarse, dispone los modelos que
    // el widget todavía tenga y después el widget.
    DiffEditor: (p: Record<string, unknown>) => {
      h.editor(p);
      useEffect(() => {
        (p.onMount as (e: unknown) => void)?.(fakeEditor);
        return () => {
          const m = fakeEditor.getModel();
          h.log.push(m === null ? "libreria: sin modelos" : "libreria: dispone modelos");
          m?.original.dispose();
          m?.modified.dispose();
          h.log.push("libreria: dispone widget");
        };
        // eslint-disable-next-line react-hooks/exhaustive-deps
      }, []);
      return <div data-testid="diff" />;
    },
  };
});

const modelos = {
  original: { dispose: vi.fn(() => h.log.push("modelo original dispuesto")) },
  modified: { dispose: vi.fn(() => h.log.push("modelo modificado dispuesto")) },
};
const lado = {
  texto: "uno\ndos\ntres",
  getModel: () => ({
    // Como Monaco: el modelo usa el fin de línea mayoritario ("\r\n" si los CR son más de la
    // mitad de los saltos) y `getValue()` lo devuelve así; con 1 (LF) lo lleva todo a "\n".
    getValue: (pref?: number) => {
      const partes = lado.texto.split(/\r\n|\r|\n/);
      const saltos = partes.length - 1;
      const cr = (lado.texto.match(/\r/g) ?? []).length;
      return partes.join(pref === 1 ? "\n" : cr > saltos / 2 ? "\r\n" : "\n");
    },
    getLineCount: () => lado.texto.replace(/\r\n?/g, "\n").split("\n").length,
  }),
  revealLineInCenter: vi.fn(),
  setPosition: vi.fn(),
  // Decoraciones: cada colección guarda lo último que se le puso.
  colecciones: [] as { set: ReturnType<typeof vi.fn> }[],
  createDecorationsCollection: vi.fn(function (this: { colecciones: unknown[] }, d: unknown) {
    const c = { set: vi.fn(), inicial: d };
    this.colecciones.push(c);
    return c;
  }),
};
const fakeEditor = {
  current: modelos as typeof modelos | null,
  getModifiedEditor: () => lado,
  getModel() {
    return this.current;
  },
  setModel: vi.fn(function (this: { current: unknown }, m: unknown) {
    h.log.push(`setModel(${m === null ? "null" : "modelo"})`);
    this.current = m as typeof modelos | null;
  }),
};
vi.mock("./monaco", () => ({ setupMonaco: h.setup, THEME: "orquesta" }));

import { DiffView } from "./DiffView";

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  h.log.length = 0;
  fakeEditor.current = modelos;
  lado.texto = "uno\ndos\ntres";
  lado.colecciones.length = 0;
});

describe("DiffView", () => {
  it("monta el editor con original, modificado y lenguaje por extensión", () => {
    render(
      <DiffView
        path="src/a.rs"
        base={{ kind: "text", text: "viejo" }}
        current={{ kind: "text", text: "nuevo" }}
      />,
    );
    expect(screen.getByTestId("diff")).toBeTruthy();
    expect(h.setup).toHaveBeenCalled();
    const p = h.editor.mock.calls[0][0];
    expect(p).toMatchObject({
      original: "viejo",
      modified: "nuevo",
      language: "rust",
      theme: "orquesta",
    });
    expect(p.options).toMatchObject({
      readOnly: true,
      originalEditable: false,
      links: false,
      hover: { enabled: "off" },
    });
  });

  it("missing se compara como texto vacío", () => {
    render(
      <DiffView path="n.txt" base={{ kind: "missing" }} current={{ kind: "text", text: "x" }} />,
    );
    expect(h.editor.mock.calls[0][0]).toMatchObject({
      original: "",
      modified: "x",
      language: "plaintext",
    });
    cleanup();
    render(
      <DiffView path="n.txt" base={{ kind: "text", text: "x" }} current={{ kind: "missing" }} />,
    );
    expect(h.editor.mock.calls[1][0]).toMatchObject({ original: "x", modified: "" });
  });

  it("binary y too_large muestran el aviso y no montan el editor", () => {
    render(
      <DiffView path="a.png" base={{ kind: "binary" }} current={{ kind: "text", text: "" }} />,
    );
    expect(screen.getByText("Archivo binario: no se puede mostrar.")).toBeTruthy();
    cleanup();
    render(
      <DiffView path="a.txt" base={{ kind: "text", text: "" }} current={{ kind: "too_large" }} />,
    );
    expect(screen.getByText("Archivo muy grande (más de 1 MB).")).toBeTruthy();
    expect(h.editor).not.toHaveBeenCalled();
    expect(h.setup).not.toHaveBeenCalled();
  });

  it("al desmontar suelta los modelos del widget ANTES de disponerlos y la librería ya no los toca", () => {
    const { unmount } = render(
      <DiffView
        path="a.ts"
        base={{ kind: "text", text: "a" }}
        current={{ kind: "text", text: "b" }}
      />,
    );
    unmount();
    expect(h.log).toEqual([
      "setModel(null)",
      "modelo original dispuesto",
      "modelo modificado dispuesto",
      "libreria: sin modelos",
      "libreria: dispone widget",
    ]);
    expect(modelos.original.dispose).toHaveBeenCalledTimes(1);
    expect(modelos.modified.dispose).toHaveBeenCalledTimes(1);
  });

  it("si el editor ya fue limpiado por la librería, desmontar no rompe", () => {
    const { unmount } = render(
      <DiffView
        path="a.ts"
        base={{ kind: "text", text: "a" }}
        current={{ kind: "text", text: "b" }}
      />,
    );
    fakeEditor.setModel.mockImplementationOnce(() => {
      throw new Error("editor disposed");
    });
    expect(() => unmount()).not.toThrow();
  });

  describe("marcas", () => {
    const base = { kind: "text", text: "" } as const;
    const actual = { kind: "text", text: "uno\ndos\ntres" } as const;
    const marcas = [
      { desde: 1, hasta: 2, aceptado: true },
      { desde: 3, hasta: 9, aceptado: false },
      { desde: 8, hasta: 9, aceptado: false },
    ];
    type Deco = {
      range: { startLineNumber: number; endLineNumber: number };
      options: { className: string; linesDecorationsClassName: string; isWholeLine: boolean };
    };

    it("decora las líneas de cada bloque (aceptado / sin decidir) y recorta al modelo", () => {
      render(<DiffView path="a.ts" base={base} current={actual} marcas={marcas} />);
      expect(lado.colecciones).toHaveLength(1);
      const decos = (lado.colecciones[0] as unknown as { inicial: Deco[] }).inicial;
      // El bloque 3 empieza después de la última línea del modelo (3): no se decora.
      expect(decos).toHaveLength(2);
      expect(decos[0].range).toMatchObject({ startLineNumber: 1, endLineNumber: 2 });
      expect(decos[0].options).toMatchObject({
        isWholeLine: true,
        className: "bloque-ok",
        linesDecorationsClassName: "bloque-gut-ok",
      });
      expect(decos[1].range).toMatchObject({ startLineNumber: 3, endLineNumber: 3 });
      expect(decos[1].options.className).toBe("bloque-pend");
    });

    it("al cambiar las marcas actualiza la misma colección, sin crear otra", () => {
      const { rerender } = render(
        <DiffView path="a.ts" base={base} current={actual} marcas={marcas} />,
      );
      rerender(
        <DiffView
          path="a.ts"
          base={base}
          current={actual}
          marcas={[{ desde: 1, hasta: 1, aceptado: false }]}
        />,
      );
      expect(lado.colecciones).toHaveLength(1);
      const llamadas = lado.colecciones[0].set.mock.calls;
      expect(llamadas[llamadas.length - 1][0]).toHaveLength(1);
    });

    it("sin marcas no decora nada", () => {
      render(<DiffView path="a.ts" base={base} current={actual} />);
      const decos = (lado.colecciones[0] as unknown as { inicial: Deco[] } | undefined)?.inicial;
      expect(decos ?? []).toEqual([]);
    });
  });

  describe("irA", () => {
    const base = { kind: "text", text: "" } as const;
    const actual = { kind: "text", text: "uno\ndos\ntres" } as const;

    it("centra el lado modificado en la línea pedida", () => {
      render(<DiffView path="a.ts" base={base} current={actual} irA={{ linea: 2 }} />);
      expect(lado.revealLineInCenter).toHaveBeenCalledWith(2);
      expect(lado.setPosition).toHaveBeenCalledWith({ lineNumber: 2, column: 1 });
    });

    it("sin irA no mueve nada", () => {
      render(<DiffView path="a.ts" base={base} current={actual} />);
      expect(lado.revealLineInCenter).not.toHaveBeenCalled();
    });

    it("una línea pasada del final se acota; 0 sube a 1", () => {
      const r = render(<DiffView path="a.ts" base={base} current={actual} irA={{ linea: 99 }} />);
      expect(lado.revealLineInCenter).toHaveBeenLastCalledWith(3);
      r.rerender(<DiffView path="a.ts" base={base} current={actual} irA={{ linea: 0 }} />);
      expect(lado.revealLineInCenter).toHaveBeenLastCalledWith(1);
    });

    it("espera a que el modelo tenga el texto actual y recién ahí salta", () => {
      lado.texto = "";
      const ir = { linea: 3 };
      const r = render(<DiffView path="a.ts" base={base} current={actual} irA={ir} />);
      expect(lado.revealLineInCenter).not.toHaveBeenCalled();
      // Llega el texto nuevo: el modelo se actualiza y el salto pendiente se cumple una vez.
      const nuevo = { kind: "text", text: "uno\ndos\ntres\ncuatro" } as const;
      lado.texto = nuevo.text;
      r.rerender(<DiffView path="a.ts" base={base} current={nuevo} irA={ir} />);
      expect(lado.revealLineInCenter).toHaveBeenCalledTimes(1);
      expect(lado.revealLineInCenter).toHaveBeenCalledWith(3);
      r.rerender(<DiffView path="a.ts" base={base} current={nuevo} irA={ir} />);
      expect(lado.revealLineInCenter).toHaveBeenCalledTimes(1);
    });

    it("con fin de línea mezclado igual salta (se compara normalizado)", () => {
      const mezcla = { kind: "text", text: "uno\r\ndos\rtres\ncuatro" } as const;
      lado.texto = mezcla.text;
      render(<DiffView path="a.ts" base={base} current={mezcla} irA={{ linea: 4 }} />);
      expect(lado.revealLineInCenter).toHaveBeenCalledWith(4);
    });

    it("archivo CRLF puro: salta aunque el modelo guarde \r\n", () => {
      const crlf = { kind: "text", text: "uno\r\ndos\r\ntres" } as const;
      lado.texto = crlf.text;
      expect(lado.getModel().getValue()).toBe(crlf.text);
      render(<DiffView path="a.ts" base={base} current={crlf} irA={{ linea: 3 }} />);
      expect(lado.revealLineInCenter).toHaveBeenCalledWith(3);
    });

    it("mezcla con predominio CRLF: salta", () => {
      const mezcla = { kind: "text", text: "a\r\nb\r\nc\r\nd\ne" } as const;
      lado.texto = mezcla.text;
      expect(lado.getModel().getValue()).toContain("\r\n");
      render(<DiffView path="a.ts" base={base} current={mezcla} irA={{ linea: 5 }} />);
      expect(lado.revealLineInCenter).toHaveBeenCalledWith(5);
    });

    it("LF puro sigue saltando; texto distinto no salta", () => {
      render(<DiffView path="a.ts" base={base} current={actual} irA={{ linea: 2 }} />);
      expect(lado.revealLineInCenter).toHaveBeenCalledTimes(1);
      cleanup();
      lado.revealLineInCenter.mockClear();
      lado.texto = "otro\r\ntexto";
      render(<DiffView path="a.ts" base={base} current={actual} irA={{ linea: 2 }} />);
      expect(lado.revealLineInCenter).not.toHaveBeenCalled();
    });

    it("un clic nuevo (otro objeto irA) vuelve a saltar", () => {
      const r = render(<DiffView path="a.ts" base={base} current={actual} irA={{ linea: 1 }} />);
      r.rerender(<DiffView path="a.ts" base={base} current={actual} irA={{ linea: 1 }} />);
      expect(lado.revealLineInCenter).toHaveBeenCalledTimes(2);
    });
  });
});
