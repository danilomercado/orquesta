import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, renderHook } from "@testing-library/react";
import {
  ESPERANDO,
  TERMINADA,
  aplicarLote,
  estadoAgente,
  useAgentEvents,
  validarEvento,
  type HookEvent,
} from "./useAgentEvents";

const ev = vi.hoisted(() => ({
  listen: vi.fn(),
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: ev.listen }));

const e = (kind: HookEvent["kind"], tool: string | null = null, file: string | null = null) => ({
  task_id: "t1",
  kind,
  tool,
  file,
});

describe("reductor", () => {
  it("recorre arranque, trabajo, permiso, trabajo, turno y fin", () => {
    let s = ESPERANDO;
    s = estadoAgente(s, e("post_tool", "Edit", "src/login.ts"));
    expect(s).toEqual({ tipo: "trabajando", accion: "Edit · src/login.ts" });
    s = estadoAgente(s, e("permission"));
    expect(s).toEqual({ tipo: "permiso", accion: "Edit · src/login.ts" });
    s = estadoAgente(s, e("pre_tool", "Bash"));
    expect(s).toEqual({ tipo: "trabajando", accion: "Bash" });
    s = estadoAgente(s, e("notification"));
    expect(s.tipo).toBe("atencion");
    s = estadoAgente(s, e("post_tool", "Read", "a.ts"));
    expect(s.tipo).toBe("trabajando");
    s = estadoAgente(s, e("stop"));
    expect(s).toEqual({ tipo: "turno", accion: "Read · a.ts" });
  });

  it("activity sin herramienta dice Trabajando…", () => {
    expect(estadoAgente(ESPERANDO, e("activity")).accion).toBe("Trabajando…");
  });

  it("después de terminada no cambia", () => {
    expect(estadoAgente(TERMINADA, e("post_tool", "Edit"))).toBe(TERMINADA);
  });

  it("en un lote, permiso no se pierde si le sigue una herramienta", () => {
    const s = aplicarLote(ESPERANDO, [e("permission"), e("post_tool", "Read", "x.ts")]);
    expect(s).toEqual({ tipo: "permiso", accion: "Read · x.ts" });
    expect(aplicarLote(ESPERANDO, [e("pre_tool", "A"), e("post_tool", "B")]).accion).toBe("B");
  });
});

describe("validarEvento", () => {
  it("acepta la forma correcta", () => {
    expect(validarEvento(e("stop"))).toEqual(e("stop"));
  });
  it.each([
    ["null", null],
    ["texto", "x"],
    ["sin task_id", { kind: "stop", tool: null, file: null }],
    ["task_id vacío", { task_id: "", kind: "stop", tool: null, file: null }],
    ["kind raro", { task_id: "t1", kind: "rm", tool: null, file: null }],
    ["tool numérico", { task_id: "t1", kind: "stop", tool: 3, file: null }],
    ["file objeto", { task_id: "t1", kind: "stop", tool: null, file: {} }],
    ["sin tool", { task_id: "t1", kind: "stop", file: null }],
  ])("descarta %s", (_n, p) => {
    expect(validarEvento(p)).toBeNull();
  });
});

describe("useAgentEvents", () => {
  let handler: (x: { payload: unknown }) => void;
  const unlisten = vi.fn();
  beforeEach(() => {
    vi.useFakeTimers();
    unlisten.mockReset();
    ev.listen.mockReset();
    ev.listen.mockImplementation((_n: string, h: typeof handler) => {
      handler = h;
      return Promise.resolve(unlisten);
    });
  });
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  const emitir = (p: unknown) => act(() => handler({ payload: p }));
  const avanzar = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

  it("sin tarea no escucha y devuelve null", () => {
    const { result } = renderHook(() => useAgentEvents(null, false));
    expect(result.current).toBeNull();
    expect(ev.listen).not.toHaveBeenCalled();
  });

  it("arranca esperando y agrupa cada 100 ms: gana el último", async () => {
    const { result } = renderHook(() => useAgentEvents("t1", false));
    await avanzar(0);
    expect(result.current).toEqual(ESPERANDO);
    emitir(e("pre_tool", "Read", "a.ts"));
    emitir(e("post_tool", "Edit", "b.ts"));
    await avanzar(99);
    expect(result.current).toEqual(ESPERANDO);
    await avanzar(1);
    expect(result.current).toEqual({ tipo: "trabajando", accion: "Edit · b.ts" });
  });

  it("un permiso en el mismo lote que una herramienta no se pierde", async () => {
    const { result } = renderHook(() => useAgentEvents("t1", false));
    await avanzar(0);
    emitir(e("permission"));
    emitir(e("pre_tool", "Bash"));
    await avanzar(100);
    expect(result.current?.tipo).toBe("permiso");
    emitir(e("post_tool", "Bash"));
    await avanzar(100);
    expect(result.current?.tipo).toBe("trabajando");
  });

  it("ignora otra tarea y payloads malformados", async () => {
    const { result } = renderHook(() => useAgentEvents("t1", false));
    await avanzar(0);
    emitir({ ...e("stop"), task_id: "vieja" });
    emitir({ task_id: "t1", kind: "bomba", tool: null, file: null });
    await avanzar(200);
    expect(result.current).toEqual(ESPERANDO);
  });

  it("al terminar devuelve terminada, suelta el listener y ignora lo que llegue", async () => {
    const { result, rerender } = renderHook(({ t }) => useAgentEvents("t1", t), {
      initialProps: { t: false },
    });
    await avanzar(0);
    emitir(e("post_tool", "Edit"));
    rerender({ t: true });
    expect(result.current).toEqual(TERMINADA);
    expect(unlisten).toHaveBeenCalledTimes(1);
    emitir(e("post_tool", "Edit"));
    await avanzar(200);
    expect(result.current).toEqual(TERMINADA);
  });

  it("unlisten al desmontar", async () => {
    const { unmount } = renderHook(() => useAgentEvents("t1", false));
    await avanzar(0);
    unmount();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("si listen resuelve después de desmontar, igual suelta", async () => {
    let resolver!: (u: () => void) => void;
    ev.listen.mockImplementation(() => new Promise((r) => (resolver = r)));
    const { unmount } = renderHook(() => useAgentEvents("t1", false));
    unmount();
    expect(unlisten).not.toHaveBeenCalled();
    await act(async () => resolver(unlisten));
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("un listen que falla no rompe", async () => {
    ev.listen.mockRejectedValue(new Error("sin tauri"));
    const { result } = renderHook(() => useAgentEvents("t1", false));
    await avanzar(0);
    expect(result.current).toEqual(ESPERANDO);
  });

  it("render sin tarea no deja timers vivos", () => {
    render(<div />);
    expect(vi.getTimerCount()).toBe(0);
  });
});
