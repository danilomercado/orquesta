import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { StrictMode } from "react";
import { act, cleanup, renderHook } from "@testing-library/react";
import {
  ESPERANDO,
  aplicarLote,
  estadoAgente,
  estadoTrasInput,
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
    expect(s).toEqual({ tipo: "trabajando", accion: "Edit · src/login.ts", herramienta: null });
    s = estadoAgente(s, e("permission"));
    expect(s).toEqual({ tipo: "permiso", accion: "Edit · src/login.ts", herramienta: null });
    s = estadoTrasInput(s);
    expect(s).toEqual({ tipo: "trabajando", accion: "Edit · src/login.ts", herramienta: null });
    s = estadoAgente(s, e("notification"));
    expect(s.tipo).toBe("atencion");
    s = estadoAgente(s, e("post_tool", "Read", "a.ts"));
    expect(s.tipo).toBe("trabajando");
    s = estadoAgente(s, e("stop"));
    expect(s).toEqual({ tipo: "turno", accion: "Read · a.ts", herramienta: null });
  });

  it("activity sin herramienta dice Trabajando…", () => {
    expect(estadoAgente(ESPERANDO, e("activity")).accion).toBe("Trabajando…");
  });

  it("después de terminada no cambia", () => {
    const t = { tipo: "terminada", accion: "x", herramienta: null } as const;
    expect(estadoAgente(t, e("post_tool", "Edit"))).toBe(t);
  });

  describe("permiso pegajoso", () => {
    const perm = estadoAgente(
      estadoAgente(ESPERANDO, e("post_tool", "Read", "a.ts")),
      e("permission", "Bash"),
    );
    it("guarda la herramienta que pidió el permiso", () => {
      expect(perm).toEqual({ tipo: "permiso", accion: "Read · a.ts", herramienta: "Bash" });
    });
    it("un post_tool de otra herramienta actualiza la acción y sigue en permiso", () => {
      expect(estadoAgente(perm, e("post_tool", "Read", "b.ts"))).toEqual({
        tipo: "permiso",
        accion: "Read · b.ts",
        herramienta: "Bash",
      });
      expect(estadoAgente(perm, e("pre_tool", "Bash")).tipo).toBe("permiso");
    });
    it("el post_tool de la misma herramienta lo libera", () => {
      expect(estadoAgente(perm, e("post_tool", "Bash")).tipo).toBe("trabajando");
    });
    it("stop lo libera a turno", () => {
      expect(estadoAgente(perm, e("stop")).tipo).toBe("turno");
    });
    it("el input de Danilo lo libera conservando la acción", () => {
      expect(estadoTrasInput(perm)).toEqual({
        tipo: "trabajando",
        accion: "Read · a.ts",
        herramienta: null,
      });
      const aten = estadoAgente(ESPERANDO, e("notification"));
      expect(estadoTrasInput(aten).tipo).toBe("trabajando");
    });
    it("el input no cambia otros estados", () => {
      const t = estadoAgente(ESPERANDO, e("post_tool", "Edit"));
      expect(estadoTrasInput(t)).toBe(t);
    });
    it("un permiso sin herramienta no lo libera un post_tool", () => {
      const p = estadoAgente(ESPERANDO, e("permission"));
      expect(estadoAgente(p, e("post_tool")).tipo).toBe("permiso");
    });
    it("notification no pisa un permiso", () => {
      expect(estadoAgente(perm, e("notification"))).toBe(perm);
    });
    it("activity no pisa permiso ni atención", () => {
      expect(estadoAgente(perm, e("activity"))).toBe(perm);
      const aten = estadoAgente(ESPERANDO, e("notification"));
      expect(estadoAgente(aten, e("activity"))).toBe(aten);
    });
  });

  it("activity conserva la última acción si no trae herramienta", () => {
    const s = estadoAgente(estadoAgente(ESPERANDO, e("post_tool", "Edit", "a.ts")), e("stop"));
    expect(estadoAgente(s, e("activity"))).toEqual({
      tipo: "trabajando",
      accion: "Edit · a.ts",
      herramienta: null,
    });
  });

  it("en un lote, permiso no se pierde si le sigue una herramienta", () => {
    const s = aplicarLote(ESPERANDO, [e("permission", "Bash"), e("post_tool", "Bash")]);
    expect(s).toEqual({ tipo: "permiso", accion: "Bash", herramienta: "Bash" });
    expect(aplicarLote(ESPERANDO, [e("notification"), e("post_tool", "Read")]).tipo).toBe(
      "atencion",
    );
    expect(aplicarLote(ESPERANDO, [e("pre_tool", "A"), e("post_tool", "B")]).accion).toBe("B");
  });
});

describe("validarEvento", () => {
  it("acepta la forma correcta", () => {
    expect(validarEvento(e("stop"))).toEqual(e("stop"));
  });
  it("descarta solo el campo que pasa el largo máximo", () => {
    expect(validarEvento(e("stop", "x".repeat(129), "f"))).toEqual(e("stop", null, "f"));
    expect(validarEvento(e("stop", "t", "f".repeat(1025)))).toEqual(e("stop", "t", null));
    expect(validarEvento(e("stop", "x".repeat(128), "f".repeat(1024)))?.tool).toHaveLength(128);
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

  /** Una sola tarea, con la forma vieja de las pruebas. */
  function useUsar(id: string | null, terminada = false) {
    const h = useAgentEvents(id === null ? [] : [{ taskId: id, terminada }]);
    return { estado: h.estadoDe(id), alEscribir: () => h.alEscribir(id) };
  }

  const emitir = (p: unknown) => act(() => handler({ payload: p }));
  const avanzar = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

  it("sin tarea no escucha y devuelve null", () => {
    const { result } = renderHook(() => useUsar(null));
    expect(result.current.estado).toBeNull();
    expect(ev.listen).not.toHaveBeenCalled();
  });

  it("arranca esperando y agrupa cada 100 ms: gana el último", async () => {
    const { result } = renderHook(() => useUsar("t1"));
    await avanzar(0);
    expect(result.current.estado).toEqual(ESPERANDO);
    emitir(e("pre_tool", "Read", "a.ts"));
    emitir(e("post_tool", "Edit", "b.ts"));
    await avanzar(99);
    expect(result.current.estado).toEqual(ESPERANDO);
    await avanzar(1);
    expect(result.current.estado).toEqual({
      tipo: "trabajando",
      accion: "Edit · b.ts",
      herramienta: null,
    });
  });

  it("un permiso en el mismo lote que una herramienta no se pierde", async () => {
    const { result } = renderHook(() => useUsar("t1"));
    await avanzar(0);
    emitir(e("permission", "Bash"));
    emitir(e("pre_tool", "Bash"));
    await avanzar(100);
    expect(result.current.estado?.tipo).toBe("permiso");
    emitir(e("post_tool", "Bash"));
    await avanzar(100);
    expect(result.current.estado?.tipo).toBe("trabajando");
  });

  it("ignora otra tarea y payloads malformados", async () => {
    const { result } = renderHook(() => useUsar("t1"));
    await avanzar(0);
    emitir({ ...e("stop"), task_id: "vieja" });
    emitir({ task_id: "t1", kind: "bomba", tool: null, file: null });
    await avanzar(200);
    expect(result.current.estado).toEqual(ESPERANDO);
  });

  it("al terminar devuelve terminada, suelta el listener y ignora lo que llegue", async () => {
    const { result, rerender } = renderHook(({ t }) => useUsar("t1", t), {
      initialProps: { t: false },
    });
    await avanzar(0);
    emitir(e("post_tool", "Edit"));
    await avanzar(100);
    rerender({ t: true });
    expect(result.current.estado).toEqual({
      tipo: "terminada",
      accion: "Edit",
      herramienta: null,
    });
    expect(unlisten).toHaveBeenCalledTimes(1);
    emitir(e("post_tool", "Edit"));
    await avanzar(200);
    expect(result.current.estado?.tipo).toBe("terminada");
  });

  it("olvida el estado de las tareas que salen de la lista", async () => {
    type P = { tareas: { taskId: string | null; terminada: boolean }[] };
    const { result, rerender } = renderHook(({ tareas }: P) => useAgentEvents(tareas), {
      initialProps: { tareas: [{ taskId: "t1", terminada: false }] } as P,
    });
    await avanzar(0);
    emitir(e("post_tool", "Edit"));
    await avanzar(100);
    expect(result.current.estadoDe("t1")?.tipo).toBe("trabajando");
    rerender({ tareas: [] }); // la pestaña se cerró
    rerender({ tareas: [{ taskId: "t1", terminada: false }] }); // mismo id otra vez
    expect(result.current.estadoDe("t1")).toEqual(ESPERANDO);
  });

  it("al olvidar una tarea no se pierde el estado de las que quedan", async () => {
    type P = { tareas: { taskId: string | null; terminada: boolean }[] };
    const dos = [
      { taskId: "t1", terminada: false },
      { taskId: "t2", terminada: false },
    ];
    const { result, rerender } = renderHook(({ tareas }: P) => useAgentEvents(tareas), {
      initialProps: { tareas: dos } as P,
    });
    await avanzar(0);
    emitir({ ...e("post_tool", "Edit"), task_id: "t2" });
    await avanzar(100);
    rerender({ tareas: [dos[1]] });
    expect(result.current.estadoDe("t2")?.tipo).toBe("trabajando");
  });

  it("unlisten al desmontar", async () => {
    const { unmount } = renderHook(() => useUsar("t1"));
    await avanzar(0);
    unmount();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("si listen resuelve después de desmontar, igual suelta", async () => {
    let resolver!: (u: () => void) => void;
    ev.listen.mockImplementation(() => new Promise((r) => (resolver = r)));
    const { unmount } = renderHook(() => useUsar("t1"));
    unmount();
    expect(unlisten).not.toHaveBeenCalled();
    await act(async () => resolver(unlisten));
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("un listen que falla no rompe", async () => {
    ev.listen.mockRejectedValue(new Error("sin tauri"));
    const { result } = renderHook(() => useUsar("t1"));
    await avanzar(0);
    expect(result.current.estado).toEqual(ESPERANDO);
  });

  it("sin tarea no deja timers vivos", () => {
    renderHook(() => useUsar(null));
    expect(vi.getTimerCount()).toBe(0);
  });

  it("el input de Danilo libera el permiso", async () => {
    const { result } = renderHook(() => useUsar("t1"));
    await avanzar(0);
    emitir(e("permission", "Bash"));
    await avanzar(100);
    expect(result.current.estado?.tipo).toBe("permiso");
    act(() => result.current.alEscribir());
    expect(result.current.estado?.tipo).toBe("trabajando");
  });

  it("una tecla dentro de los 100 ms aplica el lote y después libera el permiso", async () => {
    const { result } = renderHook(() => useUsar("t1"));
    await avanzar(0);
    emitir(e("permission", "Bash"));
    act(() => result.current.alEscribir());
    expect(result.current.estado?.tipo).toBe("trabajando");
    expect(vi.getTimerCount()).toBe(0);
  });

  it("cambiar de tarea con un lote pendiente no lo aplica a la nueva", async () => {
    const { result, rerender } = renderHook(({ id }) => useUsar(id), {
      initialProps: { id: "t1" },
    });
    await avanzar(0);
    emitir(e("post_tool", "Edit"));
    rerender({ id: "t2" });
    await avanzar(300);
    expect(result.current.estado).toEqual(ESPERANDO);
  });

  it("desmontar con un timer pendiente no deja timers", async () => {
    const { unmount } = renderHook(() => useUsar("t1"));
    await avanzar(0);
    emitir(e("post_tool", "Edit"));
    expect(vi.getTimerCount()).toBe(1);
    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("en StrictMode queda un solo listener efectivo", async () => {
    renderHook(() => useUsar("t1"), { wrapper: StrictMode });
    await avanzar(0);
    expect(ev.listen).toHaveBeenCalledTimes(2);
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  describe("varias tareas", () => {
    function useVarias(ts: { taskId: string | null; terminada: boolean }[]) {
      return useAgentEvents(ts);
    }
    const ev2 = (id: string, kind: HookEvent["kind"], tool: string | null = null) => ({
      ...e(kind, tool),
      task_id: id,
    });

    it("cada tarea lleva su propio estado y un solo oyente", async () => {
      const { result } = renderHook(() =>
        useVarias([
          { taskId: "t1", terminada: false },
          { taskId: "t2", terminada: false },
        ]),
      );
      await avanzar(0);
      emitir(ev2("t1", "post_tool", "Edit"));
      emitir(ev2("t2", "permission", "Bash"));
      await avanzar(100);
      expect(result.current.estadoDe("t1")?.tipo).toBe("trabajando");
      expect(result.current.estadoDe("t2")?.tipo).toBe("permiso");
      expect(ev.listen).toHaveBeenCalledTimes(1);
    });

    it("el input en una tarea no libera el permiso de la otra", async () => {
      const { result } = renderHook(() =>
        useVarias([
          { taskId: "t1", terminada: false },
          { taskId: "t2", terminada: false },
        ]),
      );
      await avanzar(0);
      emitir(ev2("t1", "permission", "Bash"));
      emitir(ev2("t2", "permission", "Bash"));
      await avanzar(100);
      act(() => result.current.alEscribir("t1"));
      expect(result.current.estadoDe("t1")?.tipo).toBe("trabajando");
      expect(result.current.estadoDe("t2")?.tipo).toBe("permiso");
    });

    it("terminar una no corta a la otra; sin ninguna viva se suelta el oyente", async () => {
      const { result, rerender } = renderHook(
        ({ a }) =>
          useVarias([
            { taskId: "t1", terminada: a },
            { taskId: "t2", terminada: false },
          ]),
        { initialProps: { a: false } },
      );
      await avanzar(0);
      rerender({ a: true });
      expect(result.current.estadoDe("t1")?.tipo).toBe("terminada");
      expect(unlisten).not.toHaveBeenCalled();
      emitir(ev2("t1", "post_tool", "Edit"));
      emitir(ev2("t2", "post_tool", "Edit"));
      await avanzar(100);
      expect(result.current.estadoDe("t1")?.tipo).toBe("terminada");
      expect(result.current.estadoDe("t2")?.tipo).toBe("trabajando");
    });
  });
});
