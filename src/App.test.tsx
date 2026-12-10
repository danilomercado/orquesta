import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import App, { titulo } from "./App";

describe("App", () => {
  it("devuelve el título", () => {
    expect(titulo()).toBe("Orquesta");
  });

  it("muestra el título en pantalla", () => {
    render(<App />);
    expect(screen.getByRole("heading", { name: "Orquesta" })).toBeTruthy();
  });
});
