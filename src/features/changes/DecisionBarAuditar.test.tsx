import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { DecisionBar } from "./DecisionBar";

const UNO = [{ id: "m1", name: "Vera" }];
const DOS = [...UNO, { id: "m2", name: "Ona" }];

type Props = Parameters<typeof DecisionBar>[0];
function montar(o: Partial<Props> = {}) {
  const p: Props = {
    path: "C:/p",
    slug: "tarea",
    archivo: "src/a.ts",
    rama: "main",
    terminada: true,
    auditores: UNO,
    onAuditar: vi.fn(),
    onHecho: vi.fn(),
    onEnCurso: vi.fn(),
    onFin: vi.fn(),
    ...o,
  };
  const r = render(<DecisionBar {...p} />);
  return { p, ...r };
}
const boton = (n: string | RegExp) => screen.getByRole("button", { name: n });
const apagado = (n: string | RegExp) => boton(n).hasAttribute("disabled");

afterEach(cleanup);

describe("botón Auditar", () => {
  it("con desarrollo terminado y un solo auditor, lo usa sin menú", () => {
    const { p } = montar();
    fireEvent.click(boton("Auditar"));
    expect(p.onAuditar).toHaveBeenCalledWith("m1");
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("con varios auditores abre un menú y elige uno", () => {
    const { p } = montar({ auditores: DOS });
    fireEvent.click(boton("Auditar"));
    expect(p.onAuditar).not.toHaveBeenCalled();
    expect(screen.getAllByRole("menuitem").map((x) => x.textContent)).toEqual(["Vera", "Ona"]);
    fireEvent.click(screen.getByRole("menuitem", { name: "Ona" }));
    expect(p.onAuditar).toHaveBeenCalledWith("m2");
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("Escape cierra el menú sin auditar", () => {
    const { p } = montar({ auditores: DOS });
    fireEvent.click(boton("Auditar"));
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(p.onAuditar).not.toHaveBeenCalled();
  });

  it("apagado con el desarrollo vivo", () => {
    montar({ tareaViva: true, terminada: false });
    expect(apagado("Auditar")).toBe(true);
  });

  it("apagado si el desarrollo no terminó (aún sin estado terminada)", () => {
    montar({ terminada: false });
    expect(apagado("Auditar")).toBe(true);
  });

  it("apagado con una auditoría corriendo", () => {
    montar({ auditando: true });
    expect(apagado("Auditar")).toBe(true);
    expect(screen.getByText(/auditoría en curso/)).toBeTruthy();
  });

  it("apagado con la tarea decidida", () => {
    montar({ decision: "aplicada" });
    expect(apagado("Auditar")).toBe(true);
  });

  it("apagado sin tarea y sin auditores (con aviso)", () => {
    montar({ slug: null });
    expect(apagado("Auditar")).toBe(true);
    cleanup();
    montar({ auditores: [] });
    expect(apagado("Auditar")).toBe(true);
    expect(screen.getByText("El equipo no tiene a nadie que audite.")).toBeTruthy();
  });

  it("con auditoría previa dice 'Auditar de nuevo' y se puede repetir", () => {
    const { p } = montar({ auditada: true });
    fireEvent.click(boton("Auditar de nuevo"));
    expect(p.onAuditar).toHaveBeenCalledWith("m1");
  });

  it("el menú abierto se cierra si la auditoría arranca (no queda un menú viejo)", () => {
    const { p, rerender } = montar({ auditores: DOS });
    fireEvent.click(boton("Auditar"));
    rerender(<DecisionBar {...p} auditando />);
    expect(screen.queryByRole("menu")).toBeNull();
  });
});

describe("mientras audita", () => {
  it("aplicar, descartar y rechazar quedan apagados", () => {
    montar({ auditando: true });
    for (const n of ["Rechazar archivo", "Descartar worktree", "Aplicar a la rama actual"])
      expect(apagado(n), n).toBe(true);
  });

  it("sin auditoría siguen habilitados", () => {
    montar();
    for (const n of ["Rechazar archivo", "Descartar worktree", "Aplicar a la rama actual"])
      expect(apagado(n), n).toBe(false);
  });
});

describe("una acción en curso", () => {
  it("apaga Auditar mientras corre y lo habilita al terminar", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    let ok!: (v: unknown) => void;
    vi.mocked(invoke).mockReturnValueOnce(new Promise((r) => (ok = r)));
    montar();
    fireEvent.click(boton("Rechazar archivo"));
    const dlg = screen.getByRole("dialog");
    fireEvent.click(within(dlg).getByRole("button", { name: "Rechazar archivo" }));
    expect(apagado("Auditar")).toBe(true);
    ok(null);
    await vi.waitFor(() => expect(apagado("Auditar")).toBe(false));
  });
});
