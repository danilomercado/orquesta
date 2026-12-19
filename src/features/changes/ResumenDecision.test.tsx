import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { puedeAplicarCon, ResumenDecision } from "./ResumenDecision";

afterEach(cleanup);

describe("puedeAplicarCon", () => {
  it("solo con todo decidido y al menos un bloque aceptado", () => {
    expect(puedeAplicarCon({ pendientes: 0, aceptados: 2, sinAbrir: 0 })).toBe(true);
    expect(puedeAplicarCon({ pendientes: 1, aceptados: 2, sinAbrir: 0 })).toBe(false);
    expect(puedeAplicarCon({ pendientes: 0, aceptados: 0, sinAbrir: 0 })).toBe(false);
    expect(puedeAplicarCon({ pendientes: 3, aceptados: 0, sinAbrir: 3 })).toBe(false);
  });
});

describe("ResumenDecision", () => {
  it("con pendientes dice cuántos y cuántos archivos faltan abrir", () => {
    render(<ResumenDecision resumen={{ pendientes: 3, aceptados: 1, sinAbrir: 2 }} />);
    const r = screen.getByRole("status");
    expect(r.textContent).toContain("3 por decidir");
    expect(r.textContent).toContain("1 bloque aceptado");
    expect(r.textContent).toContain("2 archivos sin abrir");
  });

  it("todo decidido, con singular y sin la nota de archivos", () => {
    render(<ResumenDecision resumen={{ pendientes: 0, aceptados: 4, sinAbrir: 0 }} />);
    const r = screen.getByRole("status");
    expect(r.textContent).toContain("Todo decidido");
    expect(r.textContent).toContain("4 bloques aceptados");
    expect(r.textContent).not.toContain("sin abrir");
  });

  it("todo decidido pero sin aceptar nada pide aceptar algo", () => {
    render(<ResumenDecision resumen={{ pendientes: 0, aceptados: 0, sinAbrir: 0 }} />);
    expect(screen.getByRole("status").textContent).toContain("Aceptá algo para poder aplicar");
  });
});
