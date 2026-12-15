import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";

const h = vi.hoisted(() => ({
  editor: vi.fn<(p: Record<string, unknown>) => void>(),
  setup: vi.fn(),
}));

vi.mock("@monaco-editor/react", () => ({
  DiffEditor: (p: Record<string, unknown>) => {
    h.editor(p);
    return <div data-testid="diff" />;
  },
}));
vi.mock("./monaco", () => ({ setupMonaco: h.setup, THEME: "orquesta" }));

import { DiffView } from "./DiffView";

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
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
});
