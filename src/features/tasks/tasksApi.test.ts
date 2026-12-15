import { describe, expect, it } from "vitest";
import { largoPrompt, taskErrorMessage } from "./tasksApi";

describe("taskErrorMessage", () => {
  it("un mensaje fijo por kind", () => {
    expect(taskErrorMessage({ kind: "claude_missing" })).toBe(
      "No se encontró claude.exe. Instalá Claude Code con el instalador nativo.",
    );
    expect(taskErrorMessage({ kind: "too_many_terminals" })).toBe(
      "Hay demasiadas terminales abiertas.",
    );
    expect(taskErrorMessage({ kind: "member" })).toContain("ya no está en el equipo");
  });

  it("project reutiliza los mensajes de proyecto", () => {
    expect(taskErrorMessage({ kind: "project", error: { kind: "git_missing" } })).toBe(
      "No se encontró git en este equipo.",
    );
    expect(taskErrorMessage({ kind: "project" })).toBe("No se pudo leer o escribir en la carpeta.");
  });

  it("prompt distingue la razón", () => {
    expect(taskErrorMessage({ kind: "prompt", reason: "too_long" })).toContain("8000");
    expect(taskErrorMessage({ kind: "prompt", reason: "hidden" })).toContain("invisibles");
    expect(taskErrorMessage({ kind: "prompt", reason: "__proto__" })).toBe(
      "El prompt no es válido.",
    );
  });

  it("lo desconocido o sin forma da el genérico sin eco", () => {
    const crudo = { kind: "algo_nuevo", message: "C:/secreto/x" };
    expect(taskErrorMessage(crudo)).toBe("No se pudo arrancar la tarea.");
    expect(taskErrorMessage("C:/secreto")).toBe("No se pudo arrancar la tarea.");
    expect(taskErrorMessage(null)).toBe("No se pudo arrancar la tarea.");
  });
});

describe("largoPrompt", () => {
  it("cuenta caracteres Unicode y recorta bordes", () => {
    expect(largoPrompt("  😀a  ")).toBe(2);
    expect(largoPrompt("   ")).toBe(0);
  });
});
