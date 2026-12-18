import { describe, expect, it } from "vitest";
import { largoPrompt, problemaPrompt, recortar, taskErrorMessage } from "./tasksApi";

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

  it("agente ocupado y demasiadas tareas tienen mensaje propio", () => {
    expect(taskErrorMessage({ kind: "member_busy" })).toMatch(/ya tiene una tarea corriendo/);
    expect(taskErrorMessage({ kind: "too_many_tasks" })).toMatch(/3 tareas/);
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

describe("recortar y problemaPrompt (espejo de validate_prompt)", () => {
  it("recorta White_Space de Unicode como Rust: U+0085 sí, U+FEFF no", () => {
    expect(recortar("\u0085  x　 ")).toBe("x");
    expect(recortar("﻿x")).toBe("﻿x");
  });

  it("es lineal: 50000 espacios en el medio terminan al instante", () => {
    const t = "a" + " ".repeat(50000) + "b";
    const ini = performance.now();
    expect(recortar(" " + t + " ")).toBe(t);
    expect(performance.now() - ini).toBeLessThan(200);
    expect(recortar("   ")).toBe("");
    expect(recortar("")).toBe("");
  });

  it("devuelve la razón en el mismo orden que Rust", () => {
    expect(problemaPrompt("\u0085")).toBe("empty");
    expect(problemaPrompt("a\0b")).toBe("nul");
    expect(problemaPrompt("a\u{E007F}")).toBe("hidden");
    expect(problemaPrompt("a\u{E0080}")).toBeNull();
    expect(problemaPrompt("x".repeat(8001))).toBe("too_long");
    expect(problemaPrompt("😀".repeat(8000))).toBeNull();
    expect(problemaPrompt("\0" + "x".repeat(9000))).toBe("nul");
  });
});

describe("largoPrompt", () => {
  it("cuenta caracteres Unicode y recorta bordes", () => {
    expect(largoPrompt("  😀a  ")).toBe(2);
    expect(largoPrompt("   ")).toBe(0);
  });
});
