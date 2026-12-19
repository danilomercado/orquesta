import { describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => h.invoke(...a) }));

import {
  changesApply,
  limpio,
  changesDiscard,
  changesErrorMessage,
  changesFile,
  changesHunks,
  changesList,
  changesReject,
  changesRejectHunk,
  esApplied,
  esChanges,
  esFileHunks,
  esFileVersions,
  esVersion,
} from "./changesApi";

const F = { path: "src/a.ts", status: "modified", additions: 3, deletions: null, binary: false };
const OK = { base: "abc", files: [F], truncated: false, root_branch: "main" };

describe("esChanges", () => {
  it("acepta la forma de Rust", () => {
    expect(esChanges(OK)).toBe(true);
    expect(esChanges({ ...OK, files: [] })).toBe(true);
    expect(esChanges({ ...OK, root_branch: null })).toBe(true);
  });

  it.each([
    ["sin root_branch", { base: "abc", files: [F], truncated: false }],
    ["root_branch número", { ...OK, root_branch: 3 }],
    ["root_branch lista", { ...OK, root_branch: ["main"] }],
  ])("rechaza %s", (_n, v) => expect(esChanges(v)).toBe(false));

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

describe("changesReject, changesDiscard y changesApply", () => {
  it("mandan los argumentos tal cual a su comando", async () => {
    h.invoke.mockResolvedValueOnce(null);
    await expect(changesReject("C:/p", "s", "a/b.ts")).resolves.toBeUndefined();
    expect(h.invoke).toHaveBeenLastCalledWith("changes_reject", {
      path: "C:/p",
      slug: "s",
      file: "a/b.ts",
    });
    h.invoke.mockResolvedValueOnce(null);
    await changesDiscard("C:/p", "s");
    expect(h.invoke).toHaveBeenLastCalledWith("changes_discard", { path: "C:/p", slug: "s" });
    h.invoke.mockResolvedValueOnce({ cleaned: false });
    expect(await changesApply("C:/p", "s", "feat/x")).toEqual({ cleaned: false });
    expect(h.invoke).toHaveBeenLastCalledWith("changes_apply", {
      path: "C:/p",
      slug: "s",
      branch: "feat/x",
    });
  });

  it("propagan el error de Rust tal cual", async () => {
    h.invoke.mockRejectedValueOnce({ kind: "busy" });
    await expect(changesDiscard("C:/p", "s")).rejects.toEqual({ kind: "busy" });
  });

  it.each([null, undefined, {}, { cleaned: "si" }, { cleaned: 1 }, "ok", []])(
    "apply con respuesta mal formada (%j) es un error genérico",
    async (r) => {
      expect(esApplied(r)).toBe(false);
      h.invoke.mockResolvedValueOnce(r);
      const e = await changesApply("C:/p", "s", "main").catch((x: unknown) => x);
      expect(changesErrorMessage(e, "aplicar")).toBe("No se pudo aplicar la tarea.");
    },
  );
});

describe("changesErrorMessage de las acciones", () => {
  const KINDS = [
    "slug",
    "file",
    "detached",
    "in_progress",
    "dirty",
    "uncommitted",
    "git_programs",
    "claude_dir",
    "empty",
    "conflict",
    "git_identity",
    "links",
    "would_overwrite",
    "root_dirty_after_error",
    "branch",
    "branch_changed",
    "busy",
    "project_busy",
    "hunk",
    "too_large",
    "no_worktree",
    "git_error",
    "git_missing",
  ];

  it("cada kind tiene su mensaje propio, distinto del genérico", () => {
    const vistos = new Set<string>();
    for (const kind of KINDS) {
      const m = changesErrorMessage({ kind }, "aplicar");
      expect(m, kind).not.toBe("No se pudo aplicar la tarea.");
      vistos.add(m);
    }
    expect(vistos.size).toBe(KINDS.length);
  });

  it("textos clave por kind", () => {
    const m = (kind: string) => changesErrorMessage({ kind }, "aplicar");
    expect(m("busy")).toMatch(/sigue corriendo/);
    expect(m("project_busy")).toMatch(/otra acción/);
    expect(m("branch_changed")).toBe(
      "La rama de la raíz cambió desde que abriste la lista. Revisala y volvé a confirmar.",
    );
    expect(m("conflict")).toMatch(/como estaba/);
    expect(m("git_identity")).toMatch(/user\.name/);
    expect(m("root_dirty_after_error")).toMatch(/Revisala con git/);
    expect(m("uncommitted")).toMatch(/repo anidado/);
    // Sin culpar: no dice "tu archivo" y aclara que no se tocó nada.
    for (const k of ["would_overwrite", "links"]) {
      expect(m(k)).toMatch(/No se tocó nada/);
      expect(m(k)).not.toMatch(/tu archivo|tuyo/i);
    }
  });

  it("git_programs lista las claves y sugiere config global o descartar", () => {
    const m = changesErrorMessage({
      kind: "git_programs",
      keys: ["filter.lfs.clean", "gpg.program"],
    });
    expect(m).toContain("(filter.lfs.clean, gpg.program)");
    expect(m).toMatch(/config global/);
    expect(m).toMatch(/descartá la tarea/);
    expect(m).toMatch(/no lista, rechaza ni aplica/);
  });

  it("claude_dir lista las rutas con tope de 20 y limpia caracteres de control", () => {
    const paths = Array.from({ length: 25 }, (_, i) => `.claude/f${i}`);
    const m = changesErrorMessage({ kind: "claude_dir", paths });
    expect(m).toContain(".claude/f19");
    expect(m).not.toContain(".claude/f20");
    expect(m).toContain("y 5 más");
    const raro = changesErrorMessage({ kind: "claude_dir", paths: [".claude/a\nb\u202e"] });
    expect(raro).toContain(".claude/a?b?");
  });

  it("keys o paths mal formados no rompen: el mensaje sale sin lista", () => {
    for (const keys of [undefined, null, "x", [1], [], {}]) {
      const m = changesErrorMessage({ kind: "git_programs", keys });
      expect(m).toMatch(/define programas que git ejecutaría\./);
    }
    expect(changesErrorMessage({ kind: "claude_dir" })).toMatch(/bajo \.claude\/\./);
  });

  it("git_error y lo desconocido dependen de la acción", () => {
    expect(changesErrorMessage({ kind: "git_error" }, "rechazar")).toMatch(
      /Si sigue fallando, resolvelo a mano/,
    );
    expect(changesErrorMessage({ kind: "git_error" }, "aplicar")).toMatch(/aplicar/);
    expect(changesErrorMessage({ kind: "git_error" }, "descartar")).toMatch(/descartar/);
    expect(changesErrorMessage({ kind: "raro" }, "descartar")).toBe(
      "No se pudo descartar la tarea.",
    );
    expect(changesErrorMessage({ kind: "raro" }, "rechazar")).toBe(
      "No se pudo rechazar el archivo.",
    );
  });
});

describe("limpio", () => {
  it("reemplaza control, bidi, ancho cero y separadores de línea", () => {
    const raros = [0x0, 0x7f, 0x61c, 0x200b, 0x200f, 0x2028, 0x2029, 0x202e, 0x2066, 0xfeff];
    for (const c of raros) expect(limpio(`a${String.fromCodePoint(c)}b`), String(c)).toBe("a?b");
    expect(limpio("normal ñ/é.ts")).toBe("normal ñ/é.ts");
  });

  it("corta a 200 puntos de código con puntos suspensivos, sin partir un emoji", () => {
    const r = limpio("😀".repeat(250));
    expect(Array.from(r)).toHaveLength(201);
    expect(r.endsWith("…")).toBe(true);
    expect(r.startsWith("😀".repeat(200))).toBe(true);
    expect(limpio("a".repeat(200))).toBe("a".repeat(200));
  });
});

const HK = { id: "ab12-0", old_start: 3, old_lines: 7, new_start: 3, new_lines: 8, fn: "login()" };

describe("esFileHunks", () => {
  it("acepta la forma de Rust, con fn texto o null", () => {
    expect(esFileHunks({ whole: false, hunks: [HK, { ...HK, id: "ab12-1", fn: null }] })).toBe(
      true,
    );
    expect(esFileHunks({ whole: true, hunks: [] })).toBe(true);
  });

  it("ignora campos de más y rechaza campos que faltan o de otro tipo", () => {
    expect(esFileHunks({ whole: false, hunks: [{ ...HK, extra: 1 }], otro: true })).toBe(true);
    for (const campo of Object.keys(HK)) {
      const sin: Record<string, unknown> = { ...HK };
      delete sin[campo];
      expect(esFileHunks({ whole: false, hunks: [sin] }), campo).toBe(false);
    }
    // `fn` ausente (undefined) no vale: Rust lo manda como null.
    expect(esFileHunks({ whole: false, hunks: [{ ...HK, fn: undefined }] })).toBe(false);
  });

  it.each([
    ["null", null],
    ["sin whole", { hunks: [] }],
    ["whole texto", { whole: "si", hunks: [] }],
    ["hunks no es lista", { whole: false, hunks: {} }],
    ["id vacío", { whole: false, hunks: [{ ...HK, id: "" }] }],
    ["id número", { whole: false, hunks: [{ ...HK, id: 3 }] }],
    ["rango negativo", { whole: false, hunks: [{ ...HK, old_start: -1 }] }],
    ["rango decimal", { whole: false, hunks: [{ ...HK, new_lines: 1.5 }] }],
    ["fn número", { whole: false, hunks: [{ ...HK, fn: 5 }] }],
    ["un hunk nulo", { whole: false, hunks: [null] }],
  ])("rechaza %s", (_n, v) => expect(esFileHunks(v)).toBe(false));
});

describe("changesHunks y changesRejectHunk", () => {
  it("piden los comandos con los argumentos que espera Tauri (hunkId, no hunk_id)", async () => {
    h.invoke.mockResolvedValueOnce({ whole: false, hunks: [HK] });
    await expect(changesHunks("C:/p", "s1", "a.ts")).resolves.toEqual({
      whole: false,
      hunks: [HK],
    });
    expect(h.invoke).toHaveBeenLastCalledWith("changes_hunks", {
      path: "C:/p",
      slug: "s1",
      file: "a.ts",
    });
    h.invoke.mockResolvedValueOnce(null);
    await expect(changesRejectHunk("C:/p", "s1", "a.ts", "ab12-0")).resolves.toBeUndefined();
    expect(h.invoke).toHaveBeenLastCalledWith("changes_reject_hunk", {
      path: "C:/p",
      slug: "s1",
      file: "a.ts",
      hunkId: "ab12-0",
    });
  });

  it("una respuesta con forma rara es un error", async () => {
    h.invoke.mockResolvedValueOnce({ whole: false });
    await expect(changesHunks("C:/p", "s1", "a.ts")).rejects.toEqual({ kind: "forma" });
  });
});

describe("mensajes de bloque", () => {
  it("hunk y too_large tienen texto fijo", () => {
    expect(changesErrorMessage({ kind: "hunk" }, "rechazar_bloque")).toBe(
      "El bloque ya no está o no se pudo revertir. Recargá la lista.",
    );
    expect(changesErrorMessage({ kind: "too_large" }, "listar")).toMatch(/demasiado grande/);
    expect(changesErrorMessage({ kind: "git_error" }, "rechazar_bloque")).toMatch(/bloque/);
    expect(changesErrorMessage({ kind: "x" }, "rechazar_bloque")).toBe(
      "No se pudo rechazar el bloque.",
    );
  });
});
