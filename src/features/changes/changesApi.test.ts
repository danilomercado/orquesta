import { describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => h.invoke(...a) }));

import {
  changesErrorMessage,
  changesFile,
  changesList,
  esChanges,
  esFileVersions,
  esVersion,
} from "./changesApi";

const F = { path: "src/a.ts", status: "modified", additions: 3, deletions: null, binary: false };
const OK = { base: "abc", files: [F], truncated: false };

describe("esChanges", () => {
  it("acepta la forma de Rust", () => {
    expect(esChanges(OK)).toBe(true);
    expect(esChanges({ ...OK, files: [] })).toBe(true);
  });

  it.each([
    ["null", null],
    ["sin base", { files: [], truncated: false }],
    ["truncated no booleano", { ...OK, truncated: "no" }],
    ["files no es lista", { ...OK, files: {} }],
    ["status desconocido", { ...OK, files: [{ ...F, status: "renamed" }] }],
    ["additions texto", { ...OK, files: [{ ...F, additions: "3" }] }],
    ["additions negativo", { ...OK, files: [{ ...F, additions: -1 }] }],
    ["path no texto", { ...OK, files: [{ ...F, path: 1 }] }],
    ["binary faltante", { ...OK, files: [{ ...F, binary: undefined }] }],
  ])("rechaza %s", (_n, v) => expect(esChanges(v)).toBe(false));
});

describe("esVersion y esFileVersions", () => {
  it("acepta las cuatro versiones", () => {
    const vs = [
      { kind: "text", text: "" },
      { kind: "binary" },
      { kind: "too_large" },
      { kind: "missing" },
    ];
    for (const v of vs) expect(esVersion(v)).toBe(true);
    expect(esFileVersions({ base: { kind: "missing" }, current: { kind: "binary" } })).toBe(true);
  });

  it.each([{ kind: "text" }, { kind: "text", text: 1 }, { kind: "otra" }, null, "x"])(
    "rechaza %j",
    (v) => expect(esVersion(v)).toBe(false),
  );

  it("rechaza si falta un lado", () => {
    expect(esFileVersions({ base: { kind: "missing" } })).toBe(false);
  });
});

describe("changesList y changesFile", () => {
  it("devuelven lo que cumple la forma y mandan los argumentos tal cual", async () => {
    h.invoke.mockResolvedValueOnce(OK);
    expect(await changesList("C:/p", "s")).toEqual(OK);
    expect(h.invoke).toHaveBeenCalledWith("changes_list", { path: "C:/p", slug: "s" });
    const v = { base: { kind: "missing" }, current: { kind: "text", text: "x" } };
    h.invoke.mockResolvedValueOnce(v);
    expect(await changesFile("C:/p", "s", "a.ts")).toEqual(v);
    expect(h.invoke).toHaveBeenLastCalledWith("changes_file", {
      path: "C:/p",
      slug: "s",
      file: "a.ts",
    });
  });

  it("una respuesta con forma rara es un error genérico", async () => {
    h.invoke.mockResolvedValueOnce({ base: 1 });
    const e = await changesList("C:/p", "s").catch((x: unknown) => x);
    expect(changesErrorMessage(e)).toBe("No se pudieron leer los cambios.");
  });
});

describe("changesErrorMessage", () => {
  it("texto fijo por kind", () => {
    expect(changesErrorMessage({ kind: "no_worktree" })).toBe(
      "El worktree de la tarea todavía no existe o ya no está.",
    );
    expect(changesErrorMessage({ kind: "git_missing" })).toMatch(/git/);
    expect(changesErrorMessage({ kind: "git_error" })).toMatch(/git/);
    expect(changesErrorMessage({ kind: "slug" })).toMatch(/worktree/);
    expect(changesErrorMessage({ kind: "file" })).toMatch(/archivo/);
    expect(changesErrorMessage({ kind: "project", error: { kind: "no_repo" } })).toMatch(
      /repositorio git/,
    );
  });

  it("nunca muestra un message de Rust ni formas raras", () => {
    const g = "No se pudieron leer los cambios.";
    expect(changesErrorMessage({ kind: "raro", message: "C:/secreto" })).toBe(g);
    expect(changesErrorMessage("C:/secreto")).toBe(g);
    expect(changesErrorMessage(null)).toBe(g);
  });
});
