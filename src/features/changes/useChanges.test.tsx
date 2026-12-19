import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, renderHook } from "@testing-library/react";

const h = vi.hoisted(() => ({
  invoke: vi.fn<(cmd: string, args: Record<string, string>) => Promise<unknown>>(),
  listen: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (c: string, a: Record<string, string>) => h.invoke(c, a),
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: h.listen }));

import { DEBOUNCE_MS, MAX_ESPERA_MS, useChanges } from "./useChanges";

const file = (path: string, additions = 1) => ({
  path,
  status: "modified",
  additions,
  deletions: 0,
  binary: false,
});
const lista = (...paths: string[]) => ({
  base: "b",
  files: paths.map((p) => file(p)),
  truncated: false,
  root_branch: "main",
});
const bloques = (...ids: string[]) => ({
  whole: false,
  hunks: ids.map((id) => ({
    id,
    old_start: 1,
    old_lines: 3,
    new_start: 1,
    new_lines: 4,
    fn: null,
  })),
});
const versiones = (text: string) => ({
  base: { kind: "text", text: "viejo" },
  current: { kind: "text", text },
});

let emitir: (payload: unknown) => void;
let unlisten: ReturnType<typeof vi.fn>;
let pendiente: Record<string, { files: string[] }>;

beforeEach(() => {
  vi.useFakeTimers();
  pendiente = {};
  unlisten = vi.fn();
  emitir = () => {};
  h.listen.mockImplementation((_n: string, fn: (e: { payload: unknown }) => void) => {
    emitir = (payload) => fn({ payload });
    return Promise.resolve(unlisten);
  });
  h.invoke.mockImplementation((cmd, a) => {
    if (cmd === "changes_list")
      return Promise.resolve(lista(...(pendiente[a.slug]?.files ?? ["a.ts", "b.ts"])));
    if (cmd === "changes_hunks") return Promise.resolve(bloques(`${a.slug}:${a.file}`));
    return Promise.resolve(versiones(`${a.slug}:${a.file}`));
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.clearAllMocks();
});

const flush = () => act(async () => {});
const llamadas = (cmd: string) => h.invoke.mock.calls.filter((c) => c[0] === cmd).length;
const ev = (task_id: string, kind: string) => ({ task_id, kind, tool: "Edit", file: null });

describe("useChanges", () => {
  it("carga la lista y las versiones del primer archivo", async () => {
    const { result } = renderHook(() => useChanges("C:/p", "s1", "t1"));
    expect(result.current.cargando).toBe(true);
    expect(result.current.rootBranch).toBeUndefined();
    await flush();
    expect(result.current.files?.map((f) => f.path)).toEqual(["a.ts", "b.ts"]);
    expect(result.current.seleccionado).toBe("a.ts");
    expect(result.current.versiones?.current).toEqual({ kind: "text", text: "s1:a.ts" });
    expect(result.current.cargando).toBe(false);
    expect(result.current.rootBranch).toBe("main");
  });

  it("lee los bloques del archivo seleccionado y los relee con la lista", async () => {
    const { result } = renderHook(() => useChanges("C:/p", "s1", "t1"));
    await flush();
    expect(result.current.hunks?.hunks.map((x) => x.id)).toEqual(["s1:a.ts"]);
    expect(llamadas("changes_hunks")).toBe(1);
    act(() => result.current.refrescar());
    await flush();
    expect(llamadas("changes_hunks")).toBe(2);
    act(() => result.current.elegir("b.ts"));
    await flush();
    expect(result.current.hunks?.hunks.map((x) => x.id)).toEqual(["s1:b.ts"]);
  });

  it("descarta los bloques de una respuesta vieja al cambiar de archivo", async () => {
    let soltarViejo!: (v: unknown) => void;
    h.invoke.mockImplementation((cmd, a) => {
      if (cmd === "changes_list") return Promise.resolve(lista("a.ts", "b.ts"));
      if (cmd === "changes_hunks" && a.file === "a.ts")
        return new Promise((r) => (soltarViejo = r));
      if (cmd === "changes_hunks") return Promise.resolve(bloques("de-b"));
      return Promise.resolve(versiones("x"));
    });
    const { result } = renderHook(() => useChanges("C:/p", "s1", "t1"));
    await flush();
    act(() => result.current.elegir("b.ts"));
    await flush();
    expect(result.current.hunks?.hunks[0].id).toBe("de-b");
    await act(async () => soltarViejo(bloques("de-a")));
    expect(result.current.hunks?.hunks[0].id).toBe("de-b");
  });

  it("too_large en los bloques se trata como archivo entero; otro error da mensaje", async () => {
    h.invoke.mockImplementation((cmd, a) => {
      if (cmd === "changes_list") return Promise.resolve(lista("a.ts", "b.ts"));
      if (cmd === "changes_hunks")
        return Promise.reject({ kind: a.file === "a.ts" ? "too_large" : "hunk" });
      return Promise.resolve(versiones("x"));
    });
    const { result } = renderHook(() => useChanges("C:/p", "s1", "t1"));
    await flush();
    expect(result.current.hunks).toEqual({ whole: true, hunks: [] });
    expect(result.current.errorHunks).toBeNull();
    act(() => result.current.elegir("b.ts"));
    await flush();
    expect(result.current.hunks).toBeNull();
    expect(result.current.errorHunks).toMatch(/Recargá la lista/);
  });

  it("sin tarea (slug null) no pide nada", async () => {
    renderHook(() => useChanges("C:/p", null, null));
    await flush();
    expect(h.invoke).not.toHaveBeenCalled();
  });

  it("descarta la respuesta vieja al cambiar de slug", async () => {
    let soltarViejo!: (v: unknown) => void;
    h.invoke.mockImplementation((cmd, a) => {
      if (cmd === "changes_list" && a.slug === "viejo")
        return new Promise((r) => (soltarViejo = r));
      if (cmd === "changes_list") return Promise.resolve(lista("nuevo.ts"));
      return Promise.resolve(versiones(a.slug));
    });
    const { result, rerender } = renderHook(({ s }) => useChanges("C:/p", s, "t"), {
      initialProps: { s: "viejo" },
    });
    rerender({ s: "nuevo" });
    await flush();
    expect(result.current.seleccionado).toBe("nuevo.ts");
    await act(async () => soltarViejo(lista("viejo.ts")));
    expect(result.current.files?.map((f) => f.path)).toEqual(["nuevo.ts"]);
  });

  it("al cambiar de slug no se muestra la lista de la tarea anterior", async () => {
    const { result, rerender } = renderHook(({ s }) => useChanges("C:/p", s, "t"), {
      initialProps: { s: "s1" },
    });
    await flush();
    h.invoke.mockImplementation(() => new Promise(() => {}));
    rerender({ s: "s2" });
    expect(result.current.files).toBeNull();
    expect(result.current.versiones).toBeNull();
  });

  it("refresca con post_tool y stop de SU task_id, con debounce, y no con otro", async () => {
    renderHook(() => useChanges("C:/p", "s1", "t1"));
    await flush();
    expect(llamadas("changes_list")).toBe(1);

    act(() => emitir(ev("otra", "post_tool")));
    act(() => emitir(ev("t1", "pre_tool")));
    act(() => emitir(ev("t1", "notification")));
    act(() => emitir({ basura: true }));
    await act(async () => vi.advanceTimersByTime(DEBOUNCE_MS + 10));
    expect(llamadas("changes_list")).toBe(1);

    // Una ráfaga es una sola lectura, y espera a que pase el silencio.
    act(() => emitir(ev("t1", "post_tool")));
    await act(async () => vi.advanceTimersByTime(DEBOUNCE_MS - 100));
    act(() => emitir(ev("t1", "post_tool")));
    await act(async () => vi.advanceTimersByTime(DEBOUNCE_MS - 100));
    expect(llamadas("changes_list")).toBe(1);
    await act(async () => vi.advanceTimersByTime(200));
    expect(llamadas("changes_list")).toBe(2);
    expect(llamadas("changes_file")).toBe(2);

    act(() => emitir(ev("t1", "stop")));
    await act(async () => vi.advanceTimersByTime(DEBOUNCE_MS + 10));
    expect(llamadas("changes_list")).toBe(3);
  });

  it("si los eventos no paran, refresca a los 3 s del primero", async () => {
    renderHook(() => useChanges("C:/p", "s1", "t1"));
    await flush();
    // Un evento cada 400 ms: el debounce de 500 ms nunca vence.
    for (let t = 0; t < MAX_ESPERA_MS - 400; t += 400) {
      act(() => emitir(ev("t1", "post_tool")));
      await act(async () => vi.advanceTimersByTime(400));
    }
    expect(llamadas("changes_list")).toBe(1);
    act(() => emitir(ev("t1", "post_tool")));
    await act(async () => vi.advanceTimersByTime(400));
    expect(llamadas("changes_list")).toBe(2);
    // La ráfaga siguiente arranca su propio tope.
    act(() => emitir(ev("t1", "stop")));
    await act(async () => vi.advanceTimersByTime(DEBOUNCE_MS + 10));
    expect(llamadas("changes_list")).toBe(3);
  });

  it("una versión que responde tarde no se muestra con otro archivo elegido", async () => {
    let soltarA!: (v: unknown) => void;
    h.invoke.mockImplementation((cmd, a) => {
      if (cmd === "changes_list") return Promise.resolve(lista("a.ts", "b.ts"));
      if (a.file === "a.ts" && !soltarA) return new Promise((r) => (soltarA = r));
      return Promise.resolve(versiones(a.file));
    });
    const { result } = renderHook(() => useChanges("C:/p", "s1", "t1"));
    await flush();
    act(() => result.current.elegir("b.ts"));
    await flush();
    expect(result.current.versiones?.current).toEqual({ kind: "text", text: "b.ts" });
    await act(async () => soltarA(versiones("a.ts")));
    expect(result.current.seleccionado).toBe("b.ts");
    expect(result.current.versiones?.current).toEqual({ kind: "text", text: "b.ts" });
  });

  it("refresca al terminar la tarea y con refrescar()", async () => {
    const { result, rerender } = renderHook(({ t }) => useChanges("C:/p", "s1", "t1", t), {
      initialProps: { t: false },
    });
    await flush();
    rerender({ t: true });
    await flush();
    expect(llamadas("changes_list")).toBe(2);
    act(() => result.current.refrescar());
    await flush();
    expect(llamadas("changes_list")).toBe(3);
  });

  it("la selección se mantiene al refrescar y cae al primero si el archivo desaparece", async () => {
    pendiente.s1 = { files: ["a.ts", "b.ts", "c.ts"] };
    const { result } = renderHook(() => useChanges("C:/p", "s1", "t1"));
    await flush();
    act(() => result.current.elegir("b.ts"));
    await flush();
    expect(result.current.seleccionado).toBe("b.ts");
    expect(result.current.versiones?.current).toEqual({ kind: "text", text: "s1:b.ts" });

    act(() => result.current.refrescar());
    await flush();
    expect(result.current.seleccionado).toBe("b.ts");

    pendiente.s1 = { files: ["a.ts", "c.ts"] };
    act(() => result.current.refrescar());
    await flush();
    expect(result.current.seleccionado).toBe("a.ts");
  });

  it("un error de la lista da su texto fijo y uno de versiones también", async () => {
    h.invoke.mockImplementation((cmd) =>
      cmd === "changes_list"
        ? Promise.reject({ kind: "no_worktree", message: "C:/secreto" })
        : Promise.resolve(versiones("x")),
    );
    const { result } = renderHook(() => useChanges("C:/p", "s1", "t1"));
    await flush();
    expect(result.current.error).toBe("El worktree de la tarea todavía no existe o ya no está.");
    expect(result.current.files).toBeNull();

    h.invoke.mockImplementation((cmd) =>
      cmd === "changes_list" ? Promise.resolve(lista("a.ts")) : Promise.reject({ kind: "file" }),
    );
    act(() => result.current.refrescar());
    await flush();
    expect(result.current.error).toBeNull();
    expect(result.current.errorVersion).toBe("Ese archivo no está entre los cambiados.");
  });

  it("suelta el oyente al desmontar, también si listen resuelve después", async () => {
    const a = renderHook(() => useChanges("C:/p", "s1", "t1"));
    await flush();
    a.unmount();
    expect(unlisten).toHaveBeenCalledTimes(1);

    let resolver!: (u: () => void) => void;
    h.listen.mockImplementation(() => new Promise((r) => (resolver = r)));
    const tarde = vi.fn();
    const b = renderHook(() => useChanges("C:/p", "s1", "t1"));
    b.unmount();
    await act(async () => resolver(tarde));
    expect(tarde).toHaveBeenCalledTimes(1);
  });
});
