import { afterEach, describe, expect, it } from "vitest";
import { cleanup, render, screen, within } from "@testing-library/react";
import App from "./App";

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
