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
const fakeEditor = {
  current: modelos as typeof modelos | null,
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
});
