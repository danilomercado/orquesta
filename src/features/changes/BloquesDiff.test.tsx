import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

const h = vi.hoisted(() => ({ rechazar: vi.fn<(...a: string[]) => Promise<void>>() }));
vi.mock("./changesApi", async (orig) => ({
  ...(await orig<typeof import("./changesApi")>()),
  changesRejectHunk: (...a: string[]) => h.rechazar(...a),
}));

import type { FileHunks } from "./changesApi";
import { BloquesDiff, cabecera } from "./BloquesDiff";
import { ENTERO } from "./decisiones";

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const hk = (id: string, old_start: number, fn: string | null = null) => ({
  id,
  old_start,
  old_lines: 7,
  new_start: old_start + 1,
  new_lines: 8,
  fn,
});
const TRES: FileHunks = {
  whole: false,
  hunks: [hk("a-0", 3, "login()"), hk("b-0", 30), hk("c-0", 60)],
};

function montar(p: Partial<React.ComponentProps<typeof BloquesDiff>> = {}) {
  const props = {
    path: "C:/p",
    slug: "s1",
    archivo: "src/a.ts",
    hunks: TRES,
    error: null,
    aceptados: [] as string[],
    deshabilitado: false,
    onAlternar: vi.fn(),
    onAceptarTodo: vi.fn(),
    onRechazarArchivo: vi.fn(),
    onIr: vi.fn(),
    onEnCurso: vi.fn(),
    onHecho: vi.fn(),
    ...p,
  };
  render(<BloquesDiff {...props} />);
  return props;
}

describe("BloquesDiff", () => {
  it("una tarjeta por bloque con su cabecera, etiquetas con el número y estado", () => {
    montar({ aceptados: ["b-0"] });
    const items = screen.getAllByRole("listitem");
    expect(items).toHaveLength(3);
    expect(within(items[0]).getByText("@@ −3,7 +4,8 @@ login()")).toBeTruthy();
    expect(within(items[1]).getByText("Aceptado")).toBeTruthy();
    expect(within(items[0]).getByText("Sin decidir")).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Aceptar el bloque 2" }).getAttribute("aria-pressed"),
    ).toBe("true");
    expect(screen.getByRole("button", { name: "Rechazar el bloque 3" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Ir al bloque 1" })).toBeTruthy();
    expect(screen.getByText("3 bloques")).toBeTruthy();
  });

  it("cabecera sin fn o con caracteres de control", () => {
    expect(cabecera(hk("x", 1))).toBe("@@ −1,7 +2,8 @@");
    expect(cabecera(hk("x", 1, "f\u202e()"))).toBe("@@ −1,7 +2,8 @@ f?()");
  });

  it("Aceptar alterna, Aceptar todo el archivo y Ir al bloque llaman a sus callbacks", () => {
    const p = montar();
    fireEvent.click(screen.getByRole("button", { name: "Aceptar el bloque 2" }));
    expect(p.onAlternar).toHaveBeenCalledWith("b-0");
    fireEvent.click(screen.getByRole("button", { name: "Aceptar todo el archivo" }));
    expect(p.onAceptarTodo).toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Ir al bloque 3" }));
    expect(p.onIr).toHaveBeenCalledWith(61);
  });

  it("Aceptar todo el archivo se apaga si ya está todo aceptado", () => {
    montar({ aceptados: ["a-0", "b-0", "c-0"] });
    expect(
      screen.getByRole("button", { name: "Aceptar todo el archivo" }).hasAttribute("disabled"),
    ).toBe(true);
  });

  it("Rechazar un bloque no abre diálogo: avisa, llama a Rust y relee al terminar", async () => {
    let soltar!: () => void;
    h.rechazar.mockReturnValue(new Promise<void>((r) => (soltar = r)));
    const p = montar();
    fireEvent.click(screen.getByRole("button", { name: "Rechazar el bloque 2" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(h.rechazar).toHaveBeenCalledWith("C:/p", "s1", "src/a.ts", "b-0");
    expect(p.onEnCurso).toHaveBeenLastCalledWith(true);
    expect(screen.getByRole("status").textContent).toMatch(/Rechazando el bloque 2/);
    await act(async () => soltar());
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toMatch(/Bloque 2 rechazado/),
    );
    expect(p.onEnCurso).toHaveBeenLastCalledWith(false);
    expect(p.onHecho).toHaveBeenCalledTimes(1);
  });

  it("el doble clic manda un solo pedido y los botones se apagan mientras corre", async () => {
    let soltar!: () => void;
    h.rechazar.mockReturnValue(new Promise<void>((r) => (soltar = r)));
    montar();
    const boton = screen.getByRole("button", { name: "Rechazar el bloque 1" });
    fireEvent.click(boton);
    fireEvent.click(boton);
    fireEvent.click(screen.getByRole("button", { name: "Rechazar el bloque 3" }));
    expect(h.rechazar).toHaveBeenCalledTimes(1);
    expect(boton.hasAttribute("disabled")).toBe(true);
    expect(
      screen.getByRole("button", { name: "Aceptar el bloque 1" }).hasAttribute("disabled"),
    ).toBe(true);
    await act(async () => soltar());
    await waitFor(() => expect(boton.hasAttribute("disabled")).toBe(false));
  });

  it("si Rust falla, el aviso es el mensaje fijo del kind y se relee igual", async () => {
    h.rechazar.mockRejectedValue({ kind: "hunk" });
    const p = montar();
    fireEvent.click(screen.getByRole("button", { name: "Rechazar el bloque 1" }));
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toBe(
        "El bloque ya no está o no se pudo revertir. Recargá la lista.",
      ),
    );
    expect(p.onHecho).toHaveBeenCalledTimes(1);
    expect(p.onEnCurso).toHaveBeenLastCalledWith(false);
  });

  it("deshabilitado (tarea viva, auditando, cerrada) apaga Aceptar y Rechazar", () => {
    montar({ deshabilitado: true });
    for (const n of [1, 2, 3]) {
      expect(
        screen.getByRole("button", { name: `Aceptar el bloque ${n}` }).hasAttribute("disabled"),
      ).toBe(true);
      expect(
        screen.getByRole("button", { name: `Rechazar el bloque ${n}` }).hasAttribute("disabled"),
      ).toBe(true);
    }
    fireEvent.click(screen.getByRole("button", { name: "Rechazar el bloque 1" }));
    expect(h.rechazar).not.toHaveBeenCalled();
  });

  it("un archivo entero es un solo bloque: Aceptar alterna ENTERO y Rechazar es el del archivo", () => {
    const p = montar({ hunks: { whole: true, hunks: [] } });
    expect(screen.getByText("Archivo entero")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Ir al bloque 1" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Aceptar el archivo" }));
    expect(p.onAlternar).toHaveBeenCalledWith(ENTERO);
    fireEvent.click(screen.getByRole("button", { name: "Rechazar el archivo" }));
    expect(p.onRechazarArchivo).toHaveBeenCalledTimes(1);
    expect(h.rechazar).not.toHaveBeenCalled();
  });

  it("sin bloques todavía o con error: sin tarjetas, y el error se anuncia", () => {
    montar({ hunks: null, error: "No se pudieron leer los cambios." });
    expect(screen.queryAllByRole("listitem")).toHaveLength(0);
    expect(screen.getByRole("alert").textContent).toMatch(/No se pudieron leer/);
  });
});
