import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import { act, cleanup, fireEvent, render } from "@testing-library/react";

type Fn = (...a: unknown[]) => unknown;
interface FakeTerm {
  rows: number;
  cols: number;
  write: Mock<(d: string) => void>;
  dispose: Mock<Fn>;
  focus: Mock<Fn>;
  handler: (d: string) => void;
  keyHandler: (...a: unknown[]) => void;
  listener: { dispose: Mock<Fn> };
  opts: { theme: { background: string } };
}
interface FakeChannel {
  onmessage: (m: unknown) => void;
}
interface FakeObserver {
  cb: () => void;
  disconnect: Mock<Fn>;
}

const h = vi.hoisted(() => ({
  invoke: vi.fn<(...a: unknown[]) => Promise<string | void>>(),
  terms: [] as FakeTerm[],
  fits: [] as { fit: Mock<Fn> }[],
  channels: [] as FakeChannel[],
  observers: [] as FakeObserver[],
}));

vi.mock("@tauri-apps/api/core", () => {
  class Channel {
    onmessage: (m: unknown) => void = () => {};
    constructor() {
      h.channels.push(this);
    }
  }
  return { Channel, invoke: (...a: unknown[]) => h.invoke(...a) };
});

vi.mock("@xterm/xterm", () => {
  class Terminal {
    rows = 24;
    cols = 80;
    write = vi.fn();
    dispose = vi.fn();
    focus = vi.fn();
    loadAddon = vi.fn();
    open = vi.fn();
    handler: (d: string) => void = () => {};
    keyHandler: () => void = () => {};
    listener = { dispose: vi.fn() };
    onKey(fn: () => void) {
      this.keyHandler = fn;
      return { dispose: vi.fn() };
    }
    onData(fn: (d: string) => void) {
      this.handler = fn;
      return this.listener;
    }
    constructor(public opts: unknown) {
      h.terms.push(this as unknown as FakeTerm);
    }
  }
  return { Terminal };
});
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit = vi.fn();
    constructor() {
      h.fits.push(this);
    }
  },
}));
vi.mock("@xterm/xterm/css/xterm.css", () => ({}));

import { Terminal } from "./Terminal";
import { LaunchError, type Launch } from "./launch";

class FakeRO {
  disconnect = vi.fn();
  observe = vi.fn();
  constructor(public cb: () => void) {
    h.observers.push(this);
  }
}

let launch: Mock<Launch>;
let abrir: (id: string) => void;
let fallar: (e: unknown) => void;

const llamadas = (nombre: string) =>
  h.invoke.mock.calls.filter((c) => c[0] === nombre) as [string, { id: string; data: string }][];
const term = () => h.terms[h.terms.length - 1];
const canal = () => h.channels[h.channels.length - 1];
const obs = () => h.observers[h.observers.length - 1];
const tick = () => act(async () => {});
/** Desmonta y deja pasar el turno en que la terminal cierra su PTY. */
const desmontar = async (unmount: () => void) => {
  unmount();
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
};
/** jsdom no mide nada: el tamaño del contenedor se simula (0 = oculto con display: none). */
let medida = 400;
const montar = () => render(<Terminal launch={launch} />);

beforeEach(() => {
  h.terms.length = 0;
  h.fits.length = 0;
  h.channels.length = 0;
  h.observers.length = 0;
  h.invoke.mockReset();
  h.invoke.mockImplementation(() => Promise.resolve());
  launch = vi.fn(
    () =>
      new Promise<string>((res, rej) => {
        abrir = res;
        fallar = rej;
      }),
  );
  medida = 400;
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(() => medida);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(() => medida);
  vi.stubGlobal("ResizeObserver", FakeRO);
  vi.stubGlobal("requestAnimationFrame", (cb: (t: number) => void) => {
    cb(0);
    return 1;
  });
  vi.stubGlobal("cancelAnimationFrame", vi.fn());
});
afterEach(async () => {
  cleanup();
  // El cierre de cada terminal corre un turno después: que no se filtre al test siguiente.
  await new Promise((r) => setTimeout(r, 0));
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  Reflect.deleteProperty(document, "fonts");
});

async function montarConId() {
  const r = montar();
  abrir("t1");
  await tick();
  return r;
}

describe("terminal", () => {
  it("llama a launch una vez con el tamaño del fit y el Channel; data va a term.write", async () => {
    montar();
    expect(launch).toHaveBeenCalledTimes(1);
    expect(launch).toHaveBeenCalledWith(24, 80, canal());
    abrir("t1");
    await tick();
    canal().onmessage({ kind: "data", data: "hola" });
    expect(term().write).toHaveBeenCalledWith("hola");
  });

  it("onData se reenvía a pty_write con el id", async () => {
    await montarConId();
    term().handler("ls\r");
    await tick();
    expect(h.invoke).toHaveBeenCalledWith("pty_write", { id: "t1", data: "ls\r" });
  });

  describe("señal de input", () => {
    it("una tecla real llama a onInput una vez y sin argumentos", async () => {
      const onInput = vi.fn();
      render(<Terminal launch={launch} onInput={onInput} />);
      abrir("t1");
      await tick();
      term().keyHandler({ key: "y", domEvent: {} });
      expect(onInput).toHaveBeenCalledTimes(1);
      expect(onInput).toHaveBeenCalledWith();
    });

    it("las respuestas automáticas de xterm no cuentan, pero siguen llegando al PTY", async () => {
      const onInput = vi.fn();
      render(<Terminal launch={launch} onInput={onInput} />);
      abrir("t1");
      await tick();
      term().handler("[12;40R");
      term().handler("[O");
      await tick();
      expect(onInput).not.toHaveBeenCalled();
      expect(llamadas("pty_write").map((c) => c[1].data)).toEqual(["[12;40R", "[O"]);
    });

    it("un pegado cuenta y su texto sigue llegando al PTY", async () => {
      const onInput = vi.fn();
      const r = render(<Terminal launch={launch} onInput={onInput} />);
      abrir("t1");
      await tick();
      fireEvent.paste(r.getByTestId("terminal"));
      term().handler("pegado");
      await tick();
      expect(onInput).toHaveBeenCalledTimes(1);
      expect(onInput).toHaveBeenCalledWith();
      expect(h.invoke).toHaveBeenCalledWith("pty_write", { id: "t1", data: "pegado" });
    });

    it("el pegado cuenta aunque un hijo (como xterm) frene la propagación", async () => {
      const onInput = vi.fn();
      const r = render(<Terminal launch={launch} onInput={onInput} />);
      abrir("t1");
      await tick();
      const hijo = document.createElement("textarea");
      hijo.addEventListener("paste", (ev) => ev.stopPropagation());
      r.getByTestId("terminal").appendChild(hijo);
      fireEvent.paste(hijo);
      expect(onInput).toHaveBeenCalledTimes(1);
    });

    it("sin onInput y tras terminar no pasa nada", async () => {
      await montarConId();
      expect(() => term().keyHandler({ key: "a" })).not.toThrow();
    });
  });

  it("el input anterior al id se manda en orden cuando llega", async () => {
    montar();
    term().handler("a");
    term().handler("b");
    expect(llamadas("pty_write")).toHaveLength(0);
    abrir("t1");
    await tick();
    expect(llamadas("pty_write").map((c) => c[1].data)).toEqual(["a", "b"]);
  });

  it("divide un pegado enorme en trozos bajo el tope, en orden y completo", async () => {
    await montarConId();
    const original = "x".repeat(40000);
    term().handler(original);
    await tick();
    const w = llamadas("pty_write");
    expect(w.length).toBe(3);
    expect(w.every((c) => c[1].data.length <= 16384)).toBe(true);
    expect(w.map((c) => c[1].data).join("")).toBe(original);
  });

  it("no parte un par sustituto entre dos trozos", async () => {
    await montarConId();
    const original = "x".repeat(16383) + "😀" + "y".repeat(20000);
    term().handler(original);
    await tick();
    const trozos = llamadas("pty_write").map((c) => c[1].data);
    for (const t of trozos) {
      const u = t.charCodeAt(t.length - 1);
      expect(u >= 0xd800 && u <= 0xdbff).toBe(false);
    }
    expect(trozos.join("")).toBe(original);
  });

  it("serializa los writes: el segundo no sale hasta que se resuelve el primero", async () => {
    const resolvers: (() => void)[] = [];
    const base = h.invoke.getMockImplementation()!;
    h.invoke.mockImplementation((cmd: unknown, ...r: unknown[]) =>
      cmd === "pty_write" ? new Promise<void>((res) => resolvers.push(res)) : base(cmd, ...r),
    );
    await montarConId();
    term().handler("a");
    term().handler("b");
    await tick();
    expect(llamadas("pty_write").map((c) => c[1].data)).toEqual(["a"]);
    resolvers[0]();
    await tick();
    expect(llamadas("pty_write").map((c) => c[1].data)).toEqual(["a", "b"]);
  });

  it("un write que falla no corta la cadena", async () => {
    const base = h.invoke.getMockImplementation()!;
    let n = 0;
    h.invoke.mockImplementation((cmd: unknown, ...r: unknown[]) =>
      cmd === "pty_write" && n++ === 0 ? Promise.reject("x") : base(cmd, ...r),
    );
    await montarConId();
    term().handler("a");
    term().handler("b");
    await tick();
    expect(llamadas("pty_write").map((c) => c[1].data)).toEqual(["a", "b"]);
  });

  it("un resize antes del id se aplica cuando llega", async () => {
    montar();
    term().rows = 30;
    obs().cb();
    expect(llamadas("pty_resize")).toHaveLength(0);
    abrir("t1");
    await tick();
    expect(h.invoke).toHaveBeenCalledWith("pty_resize", { id: "t1", rows: 30, cols: 80 });
  });

  it("resize: cambia el tamaño -> pty_resize; mismo tamaño -> no llama", async () => {
    await montarConId();
    obs().cb();
    expect(llamadas("pty_resize")).toHaveLength(0);
    term().rows = 30;
    term().cols = 100;
    obs().cb();
    expect(h.invoke).toHaveBeenCalledWith("pty_resize", { id: "t1", rows: 30, cols: 100 });
    obs().cb();
    expect(llamadas("pty_resize")).toHaveLength(1);
  });

  it("oculta (tamaño 0) no ajusta ni manda resize; al verse ajusta y manda", async () => {
    await montarConId();
    const ajustes = h.fits[h.fits.length - 1].fit.mock.calls.length;
    medida = 0;
    term().rows = 1;
    term().cols = 2;
    obs().cb();
    expect(h.fits[h.fits.length - 1].fit.mock.calls.length).toBe(ajustes);
    expect(llamadas("pty_resize")).toHaveLength(0);
    medida = 400;
    term().rows = 30;
    term().cols = 100;
    obs().cb();
    expect(h.invoke).toHaveBeenCalledWith("pty_resize", { id: "t1", rows: 30, cols: 100 });
  });

  it("resize: recorta a los topes", async () => {
    await montarConId();
    term().rows = 9999;
    term().cols = 99999;
    obs().cb();
    expect(h.invoke).toHaveBeenCalledWith("pty_resize", { id: "t1", rows: 500, cols: 1000 });
  });

  it("desmontar cierra el PTY, desconecta el observer y libera xterm", async () => {
    const { unmount } = await montarConId();
    const t = term();
    const o = obs();
    const c = canal();
    await desmontar(unmount);
    expect(h.invoke).toHaveBeenCalledWith("pty_close", { id: "t1" });
    expect(o.disconnect).toHaveBeenCalled();
    expect(t.listener.dispose).toHaveBeenCalled();
    expect(t.dispose).toHaveBeenCalled();
    c.onmessage({ kind: "data", data: "tarde" });
    expect(t.write).not.toHaveBeenCalled();
  });

  it("desmontar antes de tener el id cierra igual cuando llega", async () => {
    const { unmount } = montar();
    term().handler("a");
    await desmontar(unmount);
    expect(llamadas("pty_close")).toHaveLength(0);
    abrir("t9");
    await tick();
    expect(h.invoke).toHaveBeenCalledWith("pty_close", { id: "t9" });
    expect(llamadas("pty_write")).toHaveLength(0);
  });

  it("StrictMode: launch se llama una sola vez y el PTY no se cierra en el remontaje", async () => {
    const { StrictMode } = await import("react");
    launch.mockImplementation(() => Promise.resolve("s1"));
    const { unmount } = render(
      <StrictMode>
        <Terminal launch={launch} />
      </StrictMode>,
    );
    await tick();
    expect(launch).toHaveBeenCalledTimes(1);
    expect(llamadas("pty_close")).toHaveLength(0);
    term().handler("a");
    await tick();
    expect(h.invoke).toHaveBeenCalledWith("pty_write", { id: "s1", data: "a" });
    await desmontar(unmount);
    expect(llamadas("pty_close").map((c) => c[1].id)).toEqual(["s1"]);
  });

  it("exit muestra aviso con el código y corta el input", async () => {
    await montarConId();
    canal().onmessage({ kind: "exit", code: 3 });
    expect(term().write.mock.calls.some((c: string[]) => c[0].includes("código 3"))).toBe(true);
    term().handler("x");
    expect(llamadas("pty_write")).toHaveLength(0);
  });

  it("cerrada desde afuera muestra el fin una vez y no escribe más al proceso", async () => {
    const { rerender } = render(<Terminal launch={launch} />);
    abrir("s1");
    await tick();
    rerender(<Terminal launch={launch} cerrada />);
    const fin = () =>
      term().write.mock.calls.filter((c: string[]) => c[0].includes("El programa terminó"));
    expect(fin()).toHaveLength(1);
    term().handler("x");
    await tick();
    expect(llamadas("pty_write")).toHaveLength(0);
    rerender(<Terminal launch={launch} cerrada />);
    expect(fin()).toHaveLength(1);
  });

  it("un exit real tras cerrarla desde afuera no repite el aviso, pero avisa al padre", async () => {
    const onExit = vi.fn();
    const { rerender } = render(<Terminal launch={launch} onExit={onExit} />);
    abrir("s1");
    await tick();
    rerender(<Terminal launch={launch} onExit={onExit} cerrada />);
    canal().onmessage({ kind: "exit", code: 0 });
    const fines = term().write.mock.calls.filter((c: string[]) => c[0].includes("terminó"));
    expect(fines).toHaveLength(1);
    expect(onExit).toHaveBeenCalledWith(0);
  });

  it("sin cerrar, la terminal no muestra el fin", async () => {
    await montarConId();
    expect(term().write.mock.calls.some((c: string[]) => c[0].includes("terminó"))).toBe(false);
  });

  it("launch que falla: mensaje fijo, sin texto crudo y sin llamadas con id indefinido", async () => {
    const { unmount } = montar();
    term().handler("x");
    fallar("secreto-crudo en la ruta C: archivo.txt");
    await tick();
    const escrito = term()
      .write.mock.calls.map((c: string[]) => c[0])
      .join("");
    expect(escrito).toContain("No se pudo abrir la terminal.");
    expect(escrito).not.toContain("secreto");
    obs().cb();
    term().rows = 40;
    obs().cb();
    await desmontar(unmount);
    for (const n of ["pty_write", "pty_resize", "pty_close"]) expect(llamadas(n)).toHaveLength(0);
  });

  it("al abrir la sesión la terminal toma el foco, salvo que haya un diálogo abierto", async () => {
    await montarConId();
    expect(term().focus).toHaveBeenCalledTimes(1);
    cleanup();
    const dlg = document.createElement("div");
    dlg.setAttribute("role", "dialog");
    document.body.append(dlg);
    await montarConId();
    expect(term().focus).not.toHaveBeenCalled();
    dlg.remove();
  });

  it("el color del tema llega sin espacios", () => {
    vi.spyOn(window, "getComputedStyle").mockImplementation(
      () => ({ getPropertyValue: () => " #12101d " }) as unknown as CSSStyleDeclaration,
    );
    montar();
    expect(term().opts.theme.background).toBe("#12101d");
  });

  it("al cargar las fuentes vuelve a ajustar y avisa a Rust si cambia el tamaño", async () => {
    let listas!: () => void;
    Object.defineProperty(document, "fonts", {
      configurable: true,
      value: { ready: new Promise<void>((r) => (listas = r)) },
    });
    await montarConId();
    const fit = h.fits[h.fits.length - 1].fit;
    const antes = fit.mock.calls.length;
    term().cols = 60;
    await act(async () => {
      listas();
    });
    expect(fit.mock.calls.length).toBe(antes + 1);
    expect(h.invoke).toHaveBeenCalledWith("pty_resize", { id: "t1", rows: 24, cols: 60 });
  });

  it("el guard de fuentes: si cargan después de desmontar no hay fit ni pty_resize", async () => {
    let listas!: () => void;
    Object.defineProperty(document, "fonts", {
      configurable: true,
      value: { ready: new Promise<void>((r) => (listas = r)) },
    });
    const { unmount } = await montarConId();
    const fit = h.fits[h.fits.length - 1].fit;
    term().cols = 60;
    await desmontar(unmount);
    const antes = fit.mock.calls.length;
    await act(async () => {
      listas();
    });
    expect(fit.mock.calls.length).toBe(antes);
    expect(llamadas("pty_resize")).toHaveLength(0);
  });

  it("un write encolado se descarta si llega exit", async () => {
    const resolvers: (() => void)[] = [];
    const base = h.invoke.getMockImplementation()!;
    h.invoke.mockImplementation((cmd: unknown, ...r: unknown[]) =>
      cmd === "pty_write" ? new Promise<void>((res) => resolvers.push(res)) : base(cmd, ...r),
    );
    await montarConId();
    term().handler("a");
    term().handler("b");
    await tick();
    canal().onmessage({ kind: "exit", code: 0 });
    resolvers[0]();
    await tick();
    expect(llamadas("pty_write").map((c) => c[1].data)).toEqual(["a"]);
  });

  it("un write encolado se descarta si se desmonta con otro en vuelo", async () => {
    const resolvers: (() => void)[] = [];
    const base = h.invoke.getMockImplementation()!;
    h.invoke.mockImplementation((cmd: unknown, ...r: unknown[]) =>
      cmd === "pty_write" ? new Promise<void>((res) => resolvers.push(res)) : base(cmd, ...r),
    );
    const { unmount } = await montarConId();
    term().handler("a");
    term().handler("b");
    await tick();
    await desmontar(unmount);
    resolvers[0]();
    await tick();
    expect(llamadas("pty_write").map((c) => c[1].data)).toEqual(["a"]);
  });

  const avisos = (texto: string) =>
    term().write.mock.calls.filter((c: string[]) => c[0].includes(texto)).length;

  it("un pegado de N trozos que falla avisa una sola vez", async () => {
    const base = h.invoke.getMockImplementation()!;
    h.invoke.mockImplementation((cmd: unknown, ...r: unknown[]) =>
      cmd === "pty_write" ? Promise.reject("x") : base(cmd, ...r),
    );
    await montarConId();
    term().handler("x".repeat(40000));
    await tick();
    expect(avisos("No se pudo enviar")).toBe(1);
  });

  it("tras un pegado fallido, el siguiente write llega y el aviso sale una sola vez", async () => {
    const base = h.invoke.getMockImplementation()!;
    let n = 0;
    h.invoke.mockImplementation((cmd: unknown, ...r: unknown[]) =>
      cmd === "pty_write" && n++ === 0 ? Promise.reject("x") : base(cmd, ...r),
    );
    await montarConId();
    term().handler("x".repeat(40000));
    await tick();
    term().handler("b");
    await tick();
    expect(llamadas("pty_write").map((c) => c[1].data)).toEqual(["x".repeat(16384), "b"]);
    expect(avisos("No se pudo enviar")).toBe(1);
  });

  it("no avisa 'No se pudo enviar' si el write en vuelo falla tras el exit", async () => {
    const rechazos: ((e: unknown) => void)[] = [];
    const base = h.invoke.getMockImplementation()!;
    h.invoke.mockImplementation((cmd: unknown, ...r: unknown[]) =>
      cmd === "pty_write" ? new Promise<void>((_, rej) => rechazos.push(rej)) : base(cmd, ...r),
    );
    await montarConId();
    term().handler("a");
    await tick();
    canal().onmessage({ kind: "exit", code: 0 });
    rechazos[0]("terminal inexistente");
    await tick();
    expect(avisos("No se pudo enviar")).toBe(0);
  });

  it("no avisa 'No se pudo redimensionar' si el resize en vuelo falla tras el exit", async () => {
    const rechazos: ((e: unknown) => void)[] = [];
    const base = h.invoke.getMockImplementation()!;
    h.invoke.mockImplementation((cmd: unknown, ...r: unknown[]) =>
      cmd === "pty_resize" ? new Promise<void>((_, rej) => rechazos.push(rej)) : base(cmd, ...r),
    );
    await montarConId();
    term().rows = 30;
    obs().cb();
    expect(rechazos).toHaveLength(1);
    canal().onmessage({ kind: "exit", code: 0 });
    rechazos[0]("la terminal ya terminó");
    await tick();
    expect(avisos("No se pudo redimensionar")).toBe(0);
  });

  it("sí avisa si el resize falla con el programa vivo", async () => {
    const base = h.invoke.getMockImplementation()!;
    h.invoke.mockImplementation((cmd: unknown, ...r: unknown[]) =>
      cmd === "pty_resize" ? Promise.reject("x") : base(cmd, ...r),
    );
    await montarConId();
    term().rows = 30;
    obs().cb();
    await tick();
    expect(avisos("No se pudo redimensionar")).toBe(1);
  });

  it("rAF: un ajuste ajeno no libera el 'programado' y el cleanup cancela el frame", async () => {
    const frames: (() => void)[] = [];
    vi.stubGlobal("requestAnimationFrame", (cb: () => void) => frames.push(cb));
    const { unmount } = montar();
    obs().cb();
    expect(frames).toHaveLength(1);
    // launch resuelve -> el `ajustar` interno no debe permitir un segundo frame.
    abrir("t1");
    await tick();
    obs().cb();
    expect(frames).toHaveLength(1);
    frames[0]();
    obs().cb();
    expect(frames).toHaveLength(2);
    await desmontar(unmount);
    expect(globalThis.cancelAnimationFrame).toHaveBeenCalledWith(2);
  });

  it("launch que rechaza con LaunchError muestra solo su mensaje fijo", async () => {
    montar();
    fallar(new LaunchError("Hay demasiadas terminales abiertas."));
    await tick();
    expect(avisos("Hay demasiadas terminales abiertas.")).toBe(1);
    expect(avisos("No se pudo abrir la terminal.")).toBe(0);
  });

  it("exit avisa al padre con el código", async () => {
    const onExit = vi.fn();
    render(<Terminal launch={launch} onExit={onExit} />);
    abrir("t1");
    await tick();
    canal().onmessage({ kind: "exit", code: 7 });
    expect(onExit).toHaveBeenCalledWith(7);
  });

  it("sin launch: muestra 'Sin tarea' y no abre xterm ni llama a ningún comando", () => {
    const { getByText } = render(<Terminal launch={null} />);
    expect(getByText("Sin tarea")).toBeTruthy();
    expect(h.terms).toHaveLength(0);
    expect(h.channels).toHaveLength(0);
    expect(h.invoke).not.toHaveBeenCalled();
  });

  it("cambiar la key desmonta la terminal y cierra su PTY", async () => {
    const { rerender } = render(<Terminal key="a" launch={launch} />);
    abrir("t1");
    await tick();
    rerender(<Terminal key="b" launch={null} />);
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(h.invoke).toHaveBeenCalledWith("pty_close", { id: "t1" });
  });
});
