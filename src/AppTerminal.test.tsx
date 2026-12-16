import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";

// App con la Terminal REAL: solo se simulan `invoke`, xterm y el observador de tamaño.
const h = vi.hoisted(() => ({
  invoke: vi.fn<(cmd: string, args?: Record<string, unknown>) => Promise<unknown>>(),
  teclear: (() => {}) as () => void,
  oyentes: [] as ((e: { payload: unknown }) => void)[],
  // Hay más de un oyente de `hook-event` (estado en vivo y cambios): el evento les llega a todos.
  evento: (e: { payload: unknown }) => h.oyentes.forEach((f) => f(e)),
}));
vi.mock("@tauri-apps/api/core", () => {
  class Channel {
    onmessage: (m: unknown) => void = () => {};
  }
  return { Channel, invoke: (c: string, a?: Record<string, unknown>) => h.invoke(c, a) };
});
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    rows = 24;
    cols = 80;
    write = vi.fn();
    dispose = vi.fn();
    focus = vi.fn();
    loadAddon = vi.fn();
    open = vi.fn();
    onData = () => ({ dispose: vi.fn() });
    onKey(fn: () => void) {
      h.teclear = fn;
      return { dispose: vi.fn() };
    }
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (_n: string, fn: (e: { payload: unknown }) => void) => {
    h.oyentes.push(fn);
    return Promise.resolve(() => {});
  },
}));
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit = vi.fn();
  },
}));
vi.mock("@xterm/xterm/css/xterm.css", () => ({}));

import App from "./App";

const P = { path: "C:/proy/demo", name: "demo" };
const B = { path: "C:/proy/otro", name: "otro" };
const DEV = {
  id: "a1",
  name: "Sonnet",
  model: "sonnet",
  kind: "desarrolla",
  role: "",
  color: "#FF8A3D",
};

beforeEach(() => {
  h.oyentes.length = 0;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe = vi.fn();
      disconnect = vi.fn();
    },
  );
  vi.stubGlobal("requestAnimationFrame", () => 1);
  vi.stubGlobal("cancelAnimationFrame", vi.fn());
});
afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  vi.unstubAllGlobals();
});

describe("App con la terminal real", () => {
  it("un task_start que responde DESPUÉS de 'Cerrar y cambiar' no pisa el estado y cierra su PTY", async () => {
    let responder!: (r: { pty_id: string; slug: string }) => void;
    h.invoke.mockReset();
    h.invoke.mockImplementation((cmd, args) => {
      switch (cmd) {
        case "project_recent":
          return Promise.resolve([P]);
        case "project_open":
          return Promise.resolve(args?.path === B.path ? B : P);
        case "project_pick":
          return Promise.resolve(B.path);
        case "team_get":
          return Promise.resolve([DEV]);
        case "task_start":
          return new Promise((res) => (responder = res));
        default:
          return Promise.resolve();
      }
    });
    render(<App />);
    await screen.findByRole("button", { name: "demo" });
    await screen.findByText("Sonnet");
    fireEvent.click(screen.getByRole("button", { name: "Nueva tarea" }));
    fireEvent.change(screen.getByLabelText("Qué tiene que hacer"), { target: { value: "hacé X" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Arrancar" }));
    });
    expect(h.invoke).toHaveBeenCalledWith(
      "task_start",
      expect.objectContaining({ path: P.path, prompt: "hacé X", devId: "a1", rows: 24, cols: 80 }),
    );

    fireEvent.click(screen.getByRole("button", { name: "demo" }));
    fireEvent.click(screen.getByRole("button", { name: "Abrir carpeta…" }));
    await screen.findByRole("dialog");
    fireEvent.click(screen.getByRole("button", { name: "Cerrar y cambiar" }));
    await screen.findByRole("button", { name: "otro" });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });

    await act(async () => responder({ pty_id: "tarde-1", slug: "slug-tardio" }));
    expect(h.invoke).toHaveBeenCalledWith("pty_close", { id: "tarde-1" });
    expect(screen.queryByText(/slug-tardio/)).toBeNull();
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Sin tarea");
  });

  it("teclear en la terminal con un permiso abierto pasa la tarjeta a trabajando", async () => {
    h.invoke.mockReset();
    h.invoke.mockImplementation((cmd) => {
      switch (cmd) {
        case "project_recent":
          return Promise.resolve([P]);
        case "project_open":
          return Promise.resolve(P);
        case "team_get":
          return Promise.resolve([DEV]);
        case "task_start":
          return Promise.resolve({ pty_id: "p1", slug: "x", task_id: "t1" });
        default:
          return Promise.resolve();
      }
    });
    render(<App />);
    await screen.findByText("Sonnet");
    fireEvent.click(screen.getByRole("button", { name: "Nueva tarea" }));
    fireEvent.change(screen.getByLabelText("Qué tiene que hacer"), { target: { value: "hacé X" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Arrancar" }));
    });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    await act(async () => {
      h.evento({ payload: { task_id: "t1", kind: "permission", tool: "Bash", file: null } });
      await new Promise((r) => setTimeout(r, 150));
    });
    expect(screen.getByText("Pide permiso en la terminal")).toBeTruthy();
    act(() => h.teclear());
    expect(screen.getByText("Trabajando")).toBeTruthy();
  });
});
