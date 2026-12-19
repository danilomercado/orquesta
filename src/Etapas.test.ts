import { describe, expect, it } from "vitest";
import { etapaActual } from "./App";

const base = { estado: "corriendo" as const, decision: null, auditoria: null };

describe("etapaActual", () => {
  it("con el desarrollo corriendo es Desarrollo", () => {
    expect(etapaActual(base)).toBe(0);
    expect(etapaActual({ ...base, estado: "error" })).toBe(0);
  });
  it("con el desarrollo terminado y sin auditoría es Tu revisión", () => {
    expect(etapaActual({ ...base, estado: "terminada" })).toBe(2);
  });
  it("con la auditoría corriendo es Auditoría", () => {
    expect(etapaActual({ ...base, estado: "terminada", auditoria: { estado: "corriendo" } })).toBe(
      1,
    );
  });
  it("con la auditoría terminada es Tu revisión", () => {
    expect(etapaActual({ ...base, estado: "terminada", auditoria: { estado: "terminada" } })).toBe(
      2,
    );
  });
  it("con la tarea decidida es Tu revisión", () => {
    expect(etapaActual({ ...base, decision: "aplicada" })).toBe(2);
  });
});
