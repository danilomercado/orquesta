import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import App, { esVertical } from "./App";

vi.mock("./features/terminal/Terminal", () => ({ Terminal: () => <div data-testid="terminal" /> }));

function ventana(ancho: number, alto: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: ancho });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: alto });
}

afterEach(cleanup);

describe("App (layout vacío)", () => {
  it("muestra la marca y las cuatro zonas", () => {
    render(<App />);
    expect(screen.getByText("Orquesta")).toBeTruthy();
    expect(screen.getByRole("complementary", { name: "Equipo" })).toBeTruthy();
    expect(screen.getByRole("main")).toBeTruthy();
    expect(screen.getByRole("complementary", { name: "Auditoría" })).toBeTruthy();
    expect(screen.getByRole("region", { name: "Terminales" })).toBeTruthy();
  });

  it("muestra los tres tramos del progreso", () => {
    render(<App />);
    const steps = within(screen.getByLabelText("Progreso"));
    for (const step of ["Desarrollo", "Auditoría", "Tu revisión"]) {
      expect(steps.getByText(step)).toBeTruthy();
    }
  });

  it("sin proyecto, ninguna acción está habilitada", () => {
    render(<App />);
    for (const name of ["Agregar agente", "Nueva tarea", "Descartar worktree", "Aplicar a main"]) {
      expect(screen.getByRole("button", { name }).hasAttribute("disabled"), name).toBe(true);
    }
  });

  it("no muestra datos sintéticos del prototipo", () => {
    render(<App />);
    expect(screen.queryByText(/JWT|gigot/i)).toBeNull();
  });
});

describe("orientación", () => {
  it("es vertical solo si el alto supera al ancho", () => {
    expect(esVertical(1080, 1920)).toBe(true);
    expect(esVertical(1920, 1080)).toBe(false);
    expect(esVertical(1000, 1000)).toBe(false);
  });

  it("en 1920×1080 usa el layout horizontal", () => {
    ventana(1920, 1080);
    render(<App />);
    expect(screen.getByTestId("app").classList.contains("portrait")).toBe(false);
  });

  it("en 1080×1920 usa el layout vertical", () => {
    ventana(1080, 1920);
    render(<App />);
    expect(screen.getByTestId("app").classList.contains("portrait")).toBe(true);
  });

  it("cambia de layout al redimensionar la ventana", () => {
    ventana(1920, 1080);
    render(<App />);
    act(() => {
      ventana(1080, 1920);
      window.dispatchEvent(new Event("resize"));
    });
    expect(screen.getByTestId("app").classList.contains("portrait")).toBe(true);
    act(() => {
      ventana(1920, 1080);
      window.dispatchEvent(new Event("resize"));
    });
    expect(screen.getByTestId("app").classList.contains("portrait")).toBe(false);
  });
});
