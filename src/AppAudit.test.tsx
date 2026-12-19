import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import App from "./App";

const api = vi.hoisted(() => ({
  projectPick: vi.fn(),
  projectOpen: vi.fn(),
  projectInit: vi.fn(),
  projectRecent: vi.fn(),
}));
vi.mock("./features/projects/projectsApi", async (orig) => ({
  ...(await orig<typeof import("./features/projects/projectsApi")>()),
  ...api,
}));
vi.mock("./features/team/teamApi", async (orig) => ({
  ...(await orig<typeof import("./features/team/teamApi")>()),
  teamGet: vi.fn(),
}));

// Cada terminal montada con `launch` queda registrada (en orden de montaje).
interface Inst {
  onExit?: (c: number) => void;
  desmontada: boolean;
  cerrada?: boolean;
}
const term = vi.hoisted(() => ({
  insts: [] as Inst[],
  launches: [] as Promise<unknown>[],
  /** ids de PTY que llegaron cuando la terminal ya estaba desmontada (el hook real los cierra). */
  cierres: [] as string[],
}));
vi.mock("./features/terminal/Terminal", async () => {
  const { useEffect, useState } = await import("react");
  type P = {
    launch: ((r: number, c: number, ch: unknown) => Promise<string>) | null;
    onExit?: (c: number) => void;
    cerrada?: boolean;
  };
  return {
    Terminal: ({ launch, onExit, cerrada }: P) => {
      const [inst] = useState<Inst>(() => ({ desmontada: false }));
      inst.onExit = onExit;
      inst.cerrada = cerrada;
      useEffect(() => {
        if (!launch) return;
        term.insts.push(inst);
        term.launches.push(
          launch(24, 80, "canal")
            .then((id) => {
              if (inst.desmontada) term.cierres.push(id); // imita a `usePty`; esto prueba el mock, no el `pty_close` real (lo cubre Terminal.test)
              return id;
            })
            .catch(() => "error"),
        );
        return () => {
          inst.desmontada = true;
        };
        // eslint-disable-next-line react-hooks/exhaustive-deps
      }, []);
      return <div data-testid={launch ? "terminal-activa" : "terminal-vacia"} />;
    },
  };
});

const fx = vi.hoisted(() => ({ taskStart: vi.fn(), auditStart: vi.fn() }));
vi.mock("./features/tasks/tasksApi", async (orig) => ({
  ...(await orig<typeof import("./features/tasks/tasksApi")>()),
  taskStart: fx.taskStart,
}));
vi.mock("./features/audit/auditApi", async (orig) => ({
  ...(await orig<typeof import("./features/audit/auditApi")>()),
  auditStart: fx.auditStart,
}));

const core = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: core.invoke,
  Channel: class {
    onmessage: (m: unknown) => void = () => {};
  },
}));

// Deja a mano el \`onCerrar\` real de las pestañas para llamarlo sin pasar por el ✕ (que no se
// muestra con una auditoría corriendo): así se prueba el guardia de \`cerrarPestana\` en sí.
const pest = vi.hoisted(() => ({ onCerrar: undefined as ((key: number) => void) | undefined }));
vi.mock("./features/tasks/TaskTabs", async (orig) => {
  const m = await orig<typeof import("./features/tasks/TaskTabs")>();
  return {
    ...m,
    TaskTabs: (p: Parameters<typeof m.TaskTabs>[0]) => {
      pest.onCerrar = p.onCerrar;
      return m.TaskTabs(p);
    },
  };
});

const ev = vi.hoisted(() => ({
  hs: [] as ((x: { payload: unknown }) => void)[],
  emitir(payload: unknown) {
    for (const h of this.hs) h({ payload });
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (_n: string, h: (x: { payload: unknown }) => void) => {
    ev.hs.push(h);
    return Promise.resolve(() => {});
  },
}));

const cambios = vi.hoisted(() => ({ list: vi.fn(), file: vi.fn(), hunks: vi.fn() }));
vi.mock("./features/changes/changesApi", async (orig) => ({
  ...(await orig<typeof import("./features/changes/changesApi")>()),
  changesList: cambios.list,
  changesFile: cambios.file,
  changesHunks: cambios.hunks,
}));
vi.mock("./features/diff/DiffView", () => ({
  DiffView: (p: { path: string; irA?: { linea: number } }) => (
    <div data-testid="diff" data-path={p.path} data-linea={p.irA?.linea ?? ""} />
  ),
}));

const P = { path: String.raw`C:\proy\demo`, name: "demo" };
const B = { path: String.raw`C:\proy\otro`, name: "otro" };
const DEV = {
  id: "d1",
  name: "Sonnet",
  model: "sonnet",
  kind: "desarrolla",
  role: "",
  color: "#FF8A3D",
};
const AUD1 = { id: "u1", name: "Vera", model: "opus", kind: "audita", role: "", color: "#5B7CFF" };
const AUD2 = { id: "u2", name: "Ona", model: "haiku", kind: "audita", role: "", color: "#F5C84B" };
const LISTA = {
  base: "b",
  truncated: false,
  root_branch: "main",
  files: [
    { path: "a.ts", status: "modified", additions: 1, deletions: 0, binary: false },
    { path: "b.ts", status: "modified", additions: 1, deletions: 0, binary: false },
  ],
};

async function montar(equipo: unknown[] = [DEV, AUD1]) {
  const teamApi = await import("./features/team/teamApi");
  vi.mocked(teamApi.teamGet).mockResolvedValue(equipo as never);
  api.projectRecent.mockResolvedValue([P]);
  api.projectOpen.mockResolvedValue(P);
  render(<App />);
  await screen.findByRole("button", { name: "demo" });
  await screen.findByText("Sonnet");
}
const nueva = () => screen.getByRole("button", { name: "Nueva tarea" }) as HTMLButtonElement;
async function arrancar(texto: string) {
  await waitFor(() => expect(nueva().disabled).toBe(false));
  fireEvent.click(nueva());
  fireEvent.change(screen.getByLabelText("Qué tiene que hacer"), { target: { value: texto } });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Arrancar" }));
  });
  await act(async () => {
    await Promise.all(term.launches);
  });
}
const boton = (n: string | RegExp) => screen.getByRole("button", { name: n }) as HTMLButtonElement;
const apagado = (n: string | RegExp) => boton(n).disabled;
const auditar = async (nombre?: string) => {
  fireEvent.click(boton("Auditar"));
  if (nombre !== undefined) fireEvent.click(screen.getByRole("menuitem", { name: nombre }));
  await act(async () => {
    await Promise.all(term.launches);
  });
};
const TODOS = ["Rechazar archivo", "Descartar worktree", "Aplicar a la rama actual"];

beforeEach(() => {
  vi.clearAllMocks();
  core.invoke.mockResolvedValue(null);
  term.insts.length = 0;
  term.launches.length = 0;
  term.cierres.length = 0;
  ev.hs.length = 0;
  api.projectRecent.mockResolvedValue([]);
  cambios.list.mockResolvedValue(LISTA);
  cambios.hunks.mockResolvedValue({ whole: true, hunks: [] });
  cambios.file.mockResolvedValue({
    base: { kind: "missing" },
    current: { kind: "text", text: "" },
  });
  fx.taskStart.mockResolvedValue({ pty_id: "p1", slug: "uno", task_id: "t1" });
  fx.auditStart.mockResolvedValue({ pty_id: "p9", task_id: "a-1" });
});
afterEach(cleanup);

/** Tarea "uno" con el desarrollo ya terminado. */
/**
 * Acepta cada archivo de la lista (los mocks los devuelven de un solo bloque): para aplicar
 * hay que haber abierto y decidido todos. Sin esto "Aplicar" espera.
 */
async function aceptarArchivo() {
  const opciones = await screen.findAllByRole("option");
  for (const o of opciones) {
    fireEvent.click(o);
    const b = await screen.findByRole("button", { name: "Aceptar el archivo" });
    await waitFor(() => expect(b.hasAttribute("disabled")).toBe(false));
    if (b.getAttribute("aria-pressed") !== "true") fireEvent.click(b);
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "Aceptar el archivo" }).getAttribute("aria-pressed"),
      ).toBe("true"),
    );
  }
  fireEvent.click(opciones[0]);
}

async function terminada(equipo?: unknown[]) {
  await montar(equipo);
  await arrancar("uno");
  act(() => term.insts[0].onExit?.(0));
  await waitFor(() => expect(cambios.list).toHaveBeenCalled());
  await aceptarArchivo();
}

describe("Auditar en la app", () => {
  it("apagado con el desarrollo vivo; al terminar se habilita y lanza al auditor", async () => {
    await montar();
    await arrancar("uno");
    expect(apagado("Auditar")).toBe(true);
    act(() => term.insts[0].onExit?.(0));
    expect(apagado("Auditar")).toBe(false);
    await auditar();
    expect(fx.auditStart).toHaveBeenCalledWith(P.path, "uno", "u1", 24, 80, "canal");
    expect(term.insts).toHaveLength(2);
  });

  it("con varios auditores abre un menú y manda el elegido", async () => {
    await terminada([DEV, AUD1, AUD2]);
    await auditar("Ona");
    expect(fx.auditStart).toHaveBeenCalledWith(P.path, "uno", "u2", 24, 80, "canal");
  });

  it("sin nadie que audite avisa y el botón queda apagado", async () => {
    await terminada([DEV]);
    expect(apagado("Auditar")).toBe(true);
    expect(screen.getByText("El equipo no tiene a nadie que audite.")).toBeTruthy();
  });

  it("mientras audita: Auditar, aplicar, descartar y rechazar apagados; al terminar vuelven", async () => {
    await terminada();
    await auditar();
    await waitFor(() => expect(apagado("Aplicar a la rama actual")).toBe(true));
    for (const n of [...TODOS, "Auditar de nuevo"]) expect(apagado(n), n).toBe(true);
    act(() => term.insts[1].onExit?.(0));
    for (const n of TODOS) expect(apagado(n), n).toBe(false);
    expect(apagado("Auditar de nuevo")).toBe(false);
  });

  it("re-auditar monta una terminal nueva para el auditor", async () => {
    await terminada();
    await auditar();
    act(() => term.insts[1].onExit?.(0));
    fx.auditStart.mockResolvedValue({ pty_id: "p10", task_id: "a-2" });
    fireEvent.click(boton("Auditar de nuevo"));
    await act(async () => {
      await Promise.all(term.launches);
    });
    expect(fx.auditStart).toHaveBeenCalledTimes(2);
    expect(term.insts).toHaveLength(3);
    await waitFor(() => expect(term.insts[1].desmontada).toBe(true));
  });

  it("un error de Rust (not_finished) no deja la auditoría colgada: se puede reintentar", async () => {
    await terminada();
    fx.auditStart.mockRejectedValueOnce({ kind: "not_finished" });
    await auditar();
    await waitFor(() => expect(apagado("Auditar de nuevo")).toBe(false));
    expect(TODOS.every((n) => !apagado(n))).toBe(true);
  });

  it("cambiar de pestaña no desmonta la terminal del auditor", async () => {
    await terminada();
    await auditar();
    fx.taskStart.mockResolvedValue({ pty_id: "p2", slug: "dos", task_id: "t2" });
    await arrancar("dos");
    const [, auditor] = term.insts;
    expect(auditor.desmontada).toBe(false);
    fireEvent.click(screen.getAllByRole("tab")[0]);
    expect(auditor.desmontada).toBe(false);
    expect(term.insts.every((i) => !i.desmontada)).toBe(true);
  });

  it("cambiar de proyecto con una auditoría corriendo pide confirmar y la cierra", async () => {
    await terminada();
    await auditar();
    api.projectPick.mockResolvedValue(B.path);
    api.projectOpen.mockImplementation((p: string) => Promise.resolve(p === B.path ? B : P));
    fireEvent.click(boton("demo"));
    fireEvent.click(boton("Abrir carpeta…"));
    await screen.findByRole("dialog");
    fireEvent.click(boton("Cerrar y cambiar"));
    await screen.findByRole("button", { name: "otro" });
    await waitFor(() => expect(term.insts.every((i) => i.desmontada)).toBe(true));
  });

  it("el riel muestra al auditor en vivo con los eventos de su a-N; los ajenos se ignoran", async () => {
    await terminada();
    await auditar();
    await act(async () => {
      ev.emitir({ task_id: "a-9", kind: "permission", tool: "Read", file: null });
      ev.emitir({ task_id: "a-1", kind: "post_tool", tool: "Read", file: "a.ts" });
      await new Promise((r) => setTimeout(r, 150));
    });
    await waitFor(() => expect(screen.getByText("Read · a.ts")).toBeTruthy());
    expect(screen.queryByText("Pide permiso en la terminal")).toBeNull();
  });
});

const informe = (task_id: string, extra: object = {}) => ({
  task_id,
  estado: "ok",
  observaciones: [
    { archivo: "b.ts", linea: 7, severidad: "alta", texto: "Falta validar la entrada" },
    { archivo: "borrado.ts", linea: 2, severidad: "baja", texto: "Archivo fuera de la lista" },
  ],
  descartadas: 0,
  ...extra,
});
const recibir = (p: unknown) =>
  act(async () => {
    ev.emitir(p);
  });

describe("observaciones en la app", () => {
  it("sin informe: Auditando… y al terminar el proceso, Ver en la terminal", async () => {
    await terminada();
    await auditar();
    expect(screen.getByText("Auditando…")).toBeTruthy();
    act(() => term.insts[1].onExit?.(0));
    expect(screen.getByText("Ver en la terminal.")).toBeTruthy();
  });

  it("el informe llega por audit-findings y se muestra por severidad", async () => {
    await terminada();
    await auditar();
    await recibir(informe("a-1"));
    expect(screen.getByText("Falta validar la entrada")).toBeTruthy();
    expect(screen.getByRole("region", { name: "Severidad Alta" })).toBeTruthy();
    expect(screen.getByRole("region", { name: "Severidad Baja" })).toBeTruthy();
  });

  it("estado inválido y descartadas se explican", async () => {
    await terminada();
    await auditar();
    await recibir(informe("a-1", { estado: "invalido", observaciones: [] }));
    expect(screen.getByText("Ver en la terminal.")).toBeTruthy();
    await recibir(informe("a-1", { descartadas: 2 }));
    expect(screen.getByText("2 observaciones descartadas, ver en la terminal.")).toBeTruthy();
  });

  it("un evento de un a-N desconocido, de una tarea (t1) o mal formado se ignora", async () => {
    await terminada();
    await auditar();
    await recibir(informe("a-9"));
    await recibir(informe("t1"));
    await recibir({
      task_id: "a-1",
      estado: "ok",
      observaciones: [{ archivo: 3 }],
      descartadas: 0,
    });
    await recibir(null);
    expect(screen.getByText("Auditando…")).toBeTruthy();
    expect(screen.queryByText("Falta validar la entrada")).toBeNull();
  });

  it("el informe es de SU tarea: la otra pestaña no lo muestra", async () => {
    await terminada();
    await auditar();
    fx.taskStart.mockResolvedValue({ pty_id: "p2", slug: "dos", task_id: "t2" });
    await arrancar("dos");
    await recibir(informe("a-1"));
    expect(screen.queryByText("Falta validar la entrada")).toBeNull();
    fireEvent.click(screen.getAllByRole("tab")[0]);
    expect(screen.getByText("Falta validar la entrada")).toBeTruthy();
  });

  it("clic en una observación elige el archivo y lleva el diff a la línea", async () => {
    await terminada();
    await auditar();
    await recibir(informe("a-1"));
    expect(screen.getByTestId("diff").getAttribute("data-path")).toBe("a.ts");
    fireEvent.click(screen.getByRole("button", { name: /b\.ts:7/ }));
    await waitFor(() => expect(screen.getByTestId("diff").getAttribute("data-path")).toBe("b.ts"));
    expect(screen.getByTestId("diff").getAttribute("data-linea")).toBe("7");
    // El archivo que no está en la lista de cambios no tiene enlace.
    expect(screen.queryByRole("button", { name: /borrado\.ts/ })).toBeNull();
    expect(screen.getByText("borrado.ts:2")).toBeTruthy();
  });

  it("re-auditar reemplaza las observaciones", async () => {
    await terminada();
    await auditar();
    await recibir(informe("a-1"));
    act(() => term.insts[1].onExit?.(0));
    fx.auditStart.mockResolvedValue({ pty_id: "p10", task_id: "a-2" });
    fireEvent.click(boton("Auditar de nuevo"));
    await act(async () => {
      await Promise.all(term.launches);
    });
    expect(screen.queryByText("Falta validar la entrada")).toBeNull();
    expect(screen.getByText("Auditando…")).toBeTruthy();
    await recibir(informe("a-1")); // el id viejo ya no es de nadie
    expect(screen.queryByText("Falta validar la entrada")).toBeNull();
    await recibir(informe("a-2", { observaciones: [], descartadas: 0 }));
    expect(screen.getByText("Quien audita no encontró nada para marcar.")).toBeTruthy();
  });

  it("si Rust rechaza la auditoría, el panel muestra el mensaje fijo", async () => {
    await terminada();
    fx.auditStart.mockRejectedValueOnce({ kind: "member_busy", message: "C:/secreto" });
    await auditar();
    expect(screen.getByRole("alert").textContent).toContain("ya está auditando otra tarea");
    expect(document.body.textContent).not.toContain("secreto");
  });
});

const cerrables = () => screen.queryAllByRole("button", { name: /^Cerrar la pestaña/ });
const punto = () => document.querySelector(".tab .dot")?.className;

describe("cerrar la pestaña y el punto con el auditor", () => {
  it("con la auditoría corriendo no hay ✕ y la terminal sigue; al terminar aparece", async () => {
    await terminada();
    expect(cerrables()).toHaveLength(1);
    await auditar();
    expect(cerrables()).toHaveLength(0);
    expect(term.insts[1].desmontada).toBe(false);
    act(() => term.insts[1].onExit?.(0));
    expect(cerrables()).toHaveLength(1);
  });

  it("el guardia de cerrarPestana: con la auditoría corriendo la pestaña sigue aunque se pida cerrar", async () => {
    await terminada();
    await auditar();
    expect(pest.onCerrar).toBeDefined();
    const antes = screen.getAllByRole("tab").length;
    act(() => pest.onCerrar?.(1));
    expect(screen.getAllByRole("tab")).toHaveLength(antes);
    expect(term.insts[1].desmontada).toBe(false);
    act(() => term.insts[1].onExit?.(0));
    act(() => pest.onCerrar?.(1));
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
  });

  it("el punto de la pestaña refleja al auditor mientras audita", async () => {
    await terminada();
    expect(punto()).toBe("dot terminada");
    await auditar();
    expect(punto()).toBe("dot esperando"); // arrancando: ya no figura como terminada
    await act(async () => {
      ev.emitir({ task_id: "a-1", kind: "post_tool", tool: "Read", file: "a.ts" });
      await new Promise((r) => setTimeout(r, 150));
    });
    await waitFor(() => expect(punto()).toBe("dot trabajando"));
    act(() => term.insts[1].onExit?.(0));
    expect(punto()).toBe("dot terminada");
  });
});

describe("carreras de audit_start", () => {
  const diferida = () => {
    let ok!: (r: { pty_id: string; task_id: string }) => void;
    const p = new Promise<{ pty_id: string; task_id: string }>((r) => (ok = r));
    fx.auditStart.mockReturnValueOnce(p);
    return ok;
  };

  it("si responde después de cambiar de proyecto no revive nada y la PTY se cierra", async () => {
    await terminada();
    const responder = diferida();
    fireEvent.click(boton("Auditar"));
    api.projectPick.mockResolvedValue(B.path);
    api.projectOpen.mockImplementation((p: string) => Promise.resolve(p === B.path ? B : P));
    fireEvent.click(boton("demo"));
    fireEvent.click(boton("Abrir carpeta…"));
    await screen.findByRole("dialog");
    fireEvent.click(boton("Cerrar y cambiar"));
    await screen.findByRole("button", { name: "otro" });
    await waitFor(() => expect(term.insts.every((i) => i.desmontada)).toBe(true));
    await act(async () => {
      responder({ pty_id: "p-tarde", task_id: "a-7" });
      await Promise.all(term.launches);
    });
    expect(term.cierres).toEqual(["p-tarde"]);
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
    expect(screen.queryByText("Auditando…")).toBeNull();
  });

  it("cambiar de pestaña durante audit_start deja la auditoría en su tarea", async () => {
    await terminada();
    const responder = diferida();
    fireEvent.click(boton("Auditar"));
    fx.taskStart.mockResolvedValue({ pty_id: "p2", slug: "dos", task_id: "t2" });
    // `arrancar` espera a todos los launches, y el del auditor sigue pendiente: se hace a mano.
    fireEvent.click(nueva());
    fireEvent.change(screen.getByLabelText("Qué tiene que hacer"), { target: { value: "dos" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Arrancar" }));
    });
    expect(screen.getAllByRole("tab")).toHaveLength(2);
    await act(async () => {
      responder({ pty_id: "p9", task_id: "a-1" });
      await Promise.all(term.launches);
    });
    expect(term.cierres).toEqual([]);
    expect(term.insts.every((i) => !i.desmontada)).toBe(true);
    await recibir(informe("a-1"));
    expect(screen.queryByText("Falta validar la entrada")).toBeNull();
    fireEvent.click(screen.getAllByRole("tab")[0]);
    expect(screen.getByText("Falta validar la entrada")).toBeTruthy();
  });
});

describe("el salto se consume una vez", () => {
  it("al volver a elegir el archivo desde la lista no vuelve a saltar", async () => {
    await terminada();
    await auditar();
    await recibir(informe("a-1"));
    fireEvent.click(screen.getByRole("button", { name: /b.ts:7/ }));
    await waitFor(() => expect(screen.getByTestId("diff").getAttribute("data-linea")).toBe("7"));
    fireEvent.click(screen.getByRole("option", { name: /a.ts/ }));
    await waitFor(() => expect(screen.getByTestId("diff").getAttribute("data-path")).toBe("a.ts"));
    fireEvent.click(screen.getByRole("option", { name: /b.ts/ }));
    await waitFor(() => expect(screen.getByTestId("diff").getAttribute("data-path")).toBe("b.ts"));
    expect(screen.getByTestId("diff").getAttribute("data-linea")).toBe("");
  });
});

describe("Terminar auditoría en la app", () => {
  const cierres = () => core.invoke.mock.calls.filter((c) => c[0] === "pty_close");

  it("cierra la PTY del auditor (no la de desarrollo) y habilita aplicar y descartar", async () => {
    await terminada();
    await auditar();
    await recibir(informe("a-1"));
    fireEvent.click(boton("Terminar auditoría"));
    expect(cierres().map((c) => c[1])).toEqual([{ id: "p9" }]);
    await waitFor(() => expect(apagado("Aplicar a la rama actual")).toBe(false));
    expect(apagado("Descartar worktree")).toBe(false);
    expect(screen.getByText("Falta validar la entrada")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Terminar auditoría" })).toBeNull();
  });

  it("la terminal del auditor queda marcada como cerrada desde afuera", async () => {
    await terminada();
    await auditar();
    await recibir(informe("a-1"));
    expect(term.insts[1].cerrada).toBeFalsy();
    fireEvent.click(boton("Terminar auditoría"));
    await waitFor(() => expect(term.insts[1].cerrada).toBe(true));
    expect(term.insts[0].cerrada).toBeFalsy();
  });

  it("un informe inválido no cuenta como informe: Terminar confirma", async () => {
    await terminada();
    await auditar();
    await recibir(informe("a-1", { estado: "invalido", observaciones: [] }));
    fireEvent.click(boton("Terminar auditoría"));
    expect(screen.getByRole("dialog")).toBeTruthy();
    expect(cierres()).toHaveLength(0);
  });

  it("sin informe confirma antes y deja 'Ver en la terminal'", async () => {
    await terminada();
    await auditar();
    fireEvent.click(boton("Terminar auditoría"));
    expect(cierres()).toHaveLength(0);
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Terminar" }));
    expect(cierres().map((c) => c[1])).toEqual([{ id: "p9" }]);
    await waitFor(() => expect(apagado("Aplicar a la rama actual")).toBe(false));
    expect(screen.getByText("Ver en la terminal.")).toBeTruthy();
  });
});
