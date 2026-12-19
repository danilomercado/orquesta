import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { Avatar, iniciales, textoSobre } from "./Avatar";
import { TeamPanel } from "./TeamPanel";
import type { TeamMember } from "./teamApi";

vi.mock("./teamApi", async (orig) => ({
  ...(await orig<typeof import("./teamApi")>()),
  teamGet: vi.fn(),
}));
import { teamGet } from "./teamApi";

afterEach(cleanup);

describe("iniciales", () => {
  it("dos palabras: la inicial de cada una", () => {
    expect(iniciales("Claude Opus")).toBe("CO");
    expect(iniciales("ana maría pérez")).toBe("AM");
  });
  it("una palabra: sus dos primeras letras", () => {
    expect(iniciales("Sonnet")).toBe("SO");
    expect(iniciales("x")).toBe("X");
  });
  it("espacios de más, guiones y acentos", () => {
    expect(iniciales("   dev   uno  ")).toBe("DU");
    expect(iniciales("Álvaro")).toBe("AL");
    expect(iniciales("rev-1")).toBe("R1");
  });
  it("emoji o vacío: cae en ? o ignora el emoji", () => {
    expect(iniciales("")).toBe("?");
    expect(iniciales("   ")).toBe("?");
    expect(iniciales("🎻🎻")).toBe("?");
    expect(iniciales("🎻 Violín")).toBe("VI");
  });
  it("es estable", () => {
    expect(iniciales("Agente 1")).toBe(iniciales("Agente 1"));
  });
});

describe("textoSobre", () => {
  it("fondo claro: texto oscuro; fondo oscuro: texto claro", () => {
    expect(textoSobre("#F5C84B")).toBe("#0c0b14");
    expect(textoSobre("#B7E35A")).toBe("#0c0b14");
    expect(textoSobre("#1a1728")).toBe("#ece8f5");
  });
  it("color inválido: texto claro", () => {
    expect(textoSobre("rojo")).toBe("#ece8f5");
  });
});

describe("Avatar", () => {
  it("con el nombre al lado queda oculto a lectores de pantalla", () => {
    const { container } = render(<Avatar nombre="Sonnet" color="#FF8A3D" />);
    const el = container.querySelector(".avatar");
    expect(el?.getAttribute("aria-hidden")).toBe("true");
    expect(el?.textContent).toBe("SO");
  });
  it("solo, se anuncia con el nombre", () => {
    render(<Avatar nombre="Sonnet" color="#FF8A3D" nombreAlLado={false} />);
    expect(screen.getByRole("img", { name: "Sonnet" })).toBeTruthy();
  });
});

describe("avatar y pulso en el panel del equipo", () => {
  const equipo: TeamMember[] = [
    { id: "a1", name: "Sonnet", model: "sonnet", kind: "desarrolla", role: "", color: "#FF8A3D" },
    { id: "a2", name: "Opus Rev", model: "opus", kind: "audita", role: "", color: "#5B7CFF" },
  ];
  it("cada agente tiene su avatar; solo el que trabaja lleva el pulso", async () => {
    vi.mocked(teamGet).mockResolvedValue(equipo);
    const { container } = render(
      <TeamPanel
        project={{ path: String.raw`C:\p`, name: "p" }}
        onArrancar={() => {}}
        vivos={{
          a1: { tipo: "trabajando", accion: null, herramienta: null },
          a2: { tipo: "esperando", accion: null, herramienta: null },
        }}
      />,
    );
    await waitFor(() => expect(container.querySelectorAll(".avatar").length).toBe(2));
    expect([...container.querySelectorAll(".avatar")].map((a) => a.textContent)).toEqual([
      "SO",
      "OR",
    ]);
    expect(container.querySelectorAll(".dot.trabajando").length).toBe(1);
    expect(container.querySelector(".agent:nth-of-type(2) .dot")?.className).toBe("dot esperando");
  });
  it("en reposo no hay pulso", async () => {
    vi.mocked(teamGet).mockResolvedValue(equipo);
    const { container } = render(
      <TeamPanel project={{ path: String.raw`C:\p`, name: "p" }} onArrancar={() => {}} />,
    );
    await waitFor(() => expect(container.querySelectorAll(".avatar").length).toBe(2));
    expect(container.querySelectorAll(".dot.trabajando").length).toBe(0);
  });
});

describe("CSS del pulso", () => {
  const css = readFileSync("src/App.css", "utf8");
  it("la animación es solo de .dot.trabajando y hay regla de movimiento reducido", () => {
    const usos = css.match(/animation:\s*pulse/g) ?? [];
    expect(usos.length).toBe(1);
    expect(css).toMatch(/\.dot\.trabajando\s*\{\s*animation: pulse/);
    expect(css).toMatch(/prefers-reduced-motion: reduce\)\s*\{\s*\.dot\.trabajando/);
  });
});
