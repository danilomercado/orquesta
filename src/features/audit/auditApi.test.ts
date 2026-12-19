import { describe, expect, it } from "vitest";
import { auditErrorMessage, validarHallazgos } from "./auditApi";

const KINDS = [
  "slug",
  "member",
  "not_auditor",
  "not_finished",
  "task_gone",
  "member_busy",
  "audit_busy",
  "project_busy",
  "claude_missing",
  "too_many_terminals",
  "pty",
  "hooks",
  "git",
  "diff",
  "interrupted",
];

describe("auditErrorMessage", () => {
  it("cada kind tiene un mensaje propio y fijo", () => {
    const textos = KINDS.map((kind) => auditErrorMessage({ kind, message: "C:/secreto" }));
    expect(new Set(textos).size).toBe(KINDS.length);
    for (const t of textos) {
      expect(t).not.toContain("secreto");
      expect(t).not.toBe("No se pudo arrancar la auditoría.");
    }
  });

  it("los kinds de ocupación explican qué esperar", () => {
    expect(auditErrorMessage({ kind: "not_finished" })).toMatch(/todavía no terminó/);
    expect(auditErrorMessage({ kind: "member_busy" })).toMatch(/otra tarea/);
    expect(auditErrorMessage({ kind: "audit_busy" })).toMatch(/ya hay una auditoría/i);
    expect(auditErrorMessage({ kind: "project_busy" })).toMatch(/otra acción/);
  });

  it("project reutiliza el mensaje de proyecto", () => {
    expect(auditErrorMessage({ kind: "project", error: { kind: "git_missing" } })).toBe(
      "No se encontró git en este equipo.",
    );
  });

  it("lo desconocido o sin forma cae en el genérico", () => {
    for (const e of [{ kind: "otra" }, null, "x", 3, {}]) {
      expect(auditErrorMessage(e)).toBe("No se pudo arrancar la auditoría.");
    }
  });
});

const ob = { archivo: "src/a.ts", linea: 3, severidad: "alta", texto: "Falta validar" };
const ok = { task_id: "a-1", estado: "ok", observaciones: [ob], descartadas: 0 };

describe("validarHallazgos", () => {
  it("los topes cuentan code points como Rust, no unidades UTF-16", () => {
    const con = (campo: string, n: number) =>
      validarHallazgos({ ...ok, observaciones: [{ ...ob, [campo]: "😀".repeat(n) }] });
    expect(con("texto", 2000)?.hallazgos.observaciones).toHaveLength(1);
    expect(con("texto", 2001)).toBeNull();
    expect(con("archivo", 512)?.hallazgos.observaciones).toHaveLength(1);
    expect(con("archivo", 513)).toBeNull();
  });

  it("acepta un payload válido", () => {
    expect(validarHallazgos(ok)).toEqual({
      taskId: "a-1",
      hallazgos: { estado: "ok", observaciones: [ob], descartadas: 0 },
    });
  });

  it("linea null o ausente es sin línea; inválido sin observaciones es válido", () => {
    const sin = { archivo: "a.ts", severidad: "baja", texto: "x" };
    const r = validarHallazgos({ ...ok, observaciones: [sin, { ...ob, linea: null }] });
    expect(r?.hallazgos.observaciones.map((o) => o.linea)).toEqual([null, null]);
    expect(
      validarHallazgos({ task_id: "a-2", estado: "invalido", observaciones: [], descartadas: 0 }),
    ).not.toBeNull();
  });

  it("rechaza todo lo que no cumple la forma", () => {
    const malos: unknown[] = [
      null,
      "x",
      [],
      {},
      { ...ok, task_id: "" },
      { ...ok, task_id: 1 },
      { ...ok, estado: "raro" },
      { ...ok, observaciones: "no" },
      { ...ok, descartadas: -1 },
      { ...ok, descartadas: 1.5 },
      { ...ok, descartadas: "2" },
      { ...ok, observaciones: [{ ...ob, severidad: "critica" }] },
      { ...ok, observaciones: [{ ...ob, severidad: "ALTA" }] },
      { ...ok, observaciones: [{ ...ob, linea: 0 }] },
      { ...ok, observaciones: [{ ...ob, linea: "3" }] },
      { ...ok, observaciones: [{ ...ob, archivo: "" }] },
      { ...ok, observaciones: [{ ...ob, archivo: "a".repeat(513) }] },
      { ...ok, observaciones: [{ ...ob, texto: "t".repeat(2001) }] },
      { ...ok, observaciones: [null] },
      { ...ok, observaciones: Array.from({ length: 201 }, () => ob) },
    ];
    for (const m of malos) expect(validarHallazgos(m), JSON.stringify(m)).toBeNull();
  });
});
