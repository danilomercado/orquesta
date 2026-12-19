import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import App, { esVertical } from "./App";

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
  teamGet: vi.fn().mockResolvedValue([]),
}));

const P = { path: String.raw`C:\proy\demo`, name: "demo" };

/** App con proyecto reabierto al iniciar (es lo que muestra las cuatro zonas). */
async function renderConProyecto() {
  api.projectRecent.mockResolvedValue([P]);
  api.projectOpen.mockResolvedValue(P);
  const r = render(<App />);
  await screen.findByRole("button", { name: "demo" });
  return r;
}

const term = vi.hoisted(() => ({
  launches: [] as Promise<unknown>[],
  onExit: undefined as ((code: number) => void) | undefined,
  montadas: 0,
  desmontadas: 0,
}));
vi.mock("./features/terminal/Terminal", async () => {
  const { useEffect } = await import("react");
  type P = {
    launch: ((r: number, c: number, ch: unknown) => Promise<string>) | null;
    onExit?: (code: number) => void;
  };
  return {
    // Como la real: llama a `launch` una vez al montarse y avisa al desmontarse.
    Terminal: ({ launch, onExit }: P) => {
      if (launch) term.onExit = onExit;
      useEffect(() => {
        if (!launch) return;
        term.montadas++;
        term.launches.push(launch(24, 80, "canal").catch(() => "error"));
        return () => {
          term.desmontadas++;
        };
        // eslint-disable-next-line react-hooks/exhaustive-deps
      }, []);
      return <div data-testid={launch ? "terminal-activa" : "terminal-vacia"} />;
    },
  };
});

const tasks = vi.hoisted(() => ({ taskStart: vi.fn() }));
vi.mock("./features/tasks/tasksApi", async (orig) => ({
  ...(await orig<typeof import("./features/tasks/tasksApi")>()),
  ...tasks,
}));

// Varios hooks escuchan `hook-event` (estado en vivo, cambios): el emisor avisa a todos.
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

const cambios = vi.hoisted(() => ({
  list: vi.fn(),
  file: vi.fn(),
  hunks: vi.fn(),
  apply: vi.fn(),
  montajes: 0,
}));
vi.mock("./features/changes/changesApi", async (orig) => ({
  ...(await orig<typeof import("./features/changes/changesApi")>()),
  changesList: cambios.list,
  changesFile: cambios.file,
  changesHunks: cambios.hunks,
  changesApply: cambios.apply,
}));
vi.mock("./features/diff/DiffView", async () => {
  const { useEffect } = await import("react");
  return {
    // Cuenta los montajes: un refresco con el diff sano no debe volver a montarlo.
    DiffView: (p: { path: string; base: unknown; current: { text?: string } }) => {
      useEffect(() => {
        cambios.montajes++;
      }, []);
      if (p.path === "roto.ts" || p.current.text === "malo") throw new Error("Monaco falló");
      return (
        <div data-testid="diff">
          {p.path}={p.current.text}
        </div>
      );
    },
  };
});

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

function ventana(ancho: number, alto: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: ancho });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: alto });
}

beforeEach(() => {
  vi.clearAllMocks();
  term.launches.length = 0;
  term.onExit = undefined;
  term.montadas = 0;
  term.desmontadas = 0;
  ev.hs.length = 0;
  api.projectRecent.mockResolvedValue([]);
  cambios.montajes = 0;
  cambios.list.mockRejectedValue({ kind: "no_worktree" });
  cambios.file.mockRejectedValue({ kind: "file" });
  cambios.hunks.mockResolvedValue({ whole: true, hunks: [] });
});
afterEach(cleanup);

describe("App (layout vacío)", () => {
  it("muestra la marca y las cuatro zonas", async () => {
    await renderConProyecto();
    expect(screen.getByRole("img", { name: "Orquesta" })).toBeTruthy();
    expect(screen.getByRole("complementary", { name: "Equipo" })).toBeTruthy();
    expect(screen.getByRole("main")).toBeTruthy();
    expect(screen.getByRole("complementary", { name: "Auditoría" })).toBeTruthy();
    expect(screen.getByRole("region", { name: "Terminales" })).toBeTruthy();
  });

  it("muestra los tres tramos del progreso", async () => {
    await renderConProyecto();
    const steps = within(screen.getByLabelText("Progreso"));
    for (const step of ["Desarrollo", "Auditoría", "Tu revisión"]) {
      expect(steps.getByText(step)).toBeTruthy();
    }
  });

  it("sin proyecto, solo se puede abrir uno: el resto está deshabilitado", async () => {
    render(<App />);
    expect(screen.getByText("Sin proyecto")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Abrir carpeta…" })).toBeTruthy();
    expect(screen.queryByRole("region", { name: "Terminales" })).toBeNull();
    for (const name of [
      "Agregar agente",
      "Nueva tarea",
      "Descartar worktree",
      "Aplicar a la rama actual",
    ]) {
      expect(screen.getByRole("button", { name }).hasAttribute("disabled"), name).toBe(true);
    }
  });

  it("no muestra datos sintéticos del prototipo", async () => {
    await renderConProyecto();
    expect(screen.queryByText(/JWT|gigot/i)).toBeNull();
  });
});

describe("reapertura al iniciar", () => {
  it("reabre el último reciente y muestra su nombre y las dos terminales sin tarea", async () => {
    await renderConProyecto();
    expect(api.projectOpen).toHaveBeenCalledWith(P.path);
    expect(screen.getAllByTestId("terminal-vacia")).toHaveLength(2);
    expect(screen.queryByTestId("terminal-activa")).toBeNull();
  });

  it("si project_open falla, queda sin proyecto y sin error", async () => {
    api.projectRecent.mockResolvedValue([P]);
    api.projectOpen.mockRejectedValue({ kind: "not_found" });
    render(<App />);
    await waitFor(() => expect(api.projectOpen).toHaveBeenCalled());
    expect(screen.getByText("Sin proyecto")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("button", { name: "Abrir carpeta…" })).toBeTruthy();
  });

  it("si project_recent falla, arranca sin proyecto", async () => {
    api.projectRecent.mockRejectedValue({ kind: "io" });
    render(<App />);
    await waitFor(() => expect(api.projectRecent).toHaveBeenCalled());
    expect(screen.getByText("Sin proyecto")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("reapertura vs elección del usuario", () => {
  it("si el usuario abre B mientras project_open(A) está pendiente, queda B", async () => {
    const B = { path: String.raw`C:\proy\otro`, name: "otro" };
    let resolverA!: (p: typeof P) => void;
    api.projectRecent.mockResolvedValue([P]);
    api.projectOpen.mockImplementation((path: string) =>
      path === P.path ? new Promise((r) => (resolverA = r)) : Promise.resolve(B),
    );
    api.projectPick.mockResolvedValue(B.path);
    render(<App />);
    await waitFor(() => expect(api.projectOpen).toHaveBeenCalledWith(P.path));
    fireEvent.click(screen.getByRole("button", { name: "Abrir carpeta…" }));
    await screen.findByRole("button", { name: "otro" });
    await act(async () => resolverA(P));
    expect(screen.getByRole("button", { name: "otro" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "demo" })).toBeNull();
  });
});

const DEV = {
  id: "a1",
  name: "Sonnet",
  model: "sonnet",
  kind: "desarrolla",
  role: "",
  color: "#FF8A3D",
};
const B = { path: String.raw`C:\proy\otro`, name: "otro" };

async function conEquipo(equipo: unknown[] = [DEV]) {
  const teamApi = await import("./features/team/teamApi");
  vi.mocked(teamApi.teamGet).mockResolvedValue(equipo as never);
  await renderConProyecto();
  await screen.findByText("Sonnet").catch(() => {});
}
const nueva = () => screen.getByRole("button", { name: "Nueva tarea" }) as HTMLButtonElement;
async function arrancarTarea(texto = "arreglar el login") {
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

describe("nueva tarea", () => {
  it("sin proyecto, sin desarrolla o con tarea corriendo el botón está deshabilitado", async () => {
    const r = render(<App />);
    expect(nueva().disabled).toBe(true);
    r.unmount();
    await conEquipo([{ ...DEV, kind: "audita" }]);
    expect(nueva().disabled).toBe(true);
    cleanup();
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "arreglar-el-login" });
    await conEquipo();
    await arrancarTarea();
    expect(nueva().disabled).toBe(true);
  });

  it("arrancar llama a task_start con el prompt, el agente y el tamaño; la cabecera muestra el slug", async () => {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "arreglar-el-login" });
    await conEquipo();
    await arrancarTarea();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(tasks.taskStart).toHaveBeenCalledWith(
      P.path,
      "arreglar el login",
      "a1",
      24,
      80,
      "canal",
    );
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("arreglar el login");
    expect(screen.getByText(".claude/worktrees/arreglar-el-login")).toBeTruthy();
    expect(screen.getByText("Desarrollo").parentElement?.classList.contains("on")).toBe(true);
    expect(screen.getAllByTestId("terminal-vacia")).toHaveLength(1);
    expect(screen.getByTestId("terminal-activa")).toBeTruthy();
  });

  it("si task_start falla: mensaje fijo, vuelve a 'Sin tarea' y se puede reintentar", async () => {
    tasks.taskStart.mockRejectedValue({ kind: "claude_missing", message: "C:/secreto" });
    await conEquipo();
    await arrancarTarea();
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Sin tarea");
    expect(screen.getByText(/La tarea no pudo arrancar/)).toBeTruthy();
    expect(document.body.textContent).not.toContain("secreto");
    expect(nueva().disabled).toBe(false);
  });

  it("si claude termina (exit), la tarea queda terminada y se puede arrancar otra", async () => {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    await conEquipo();
    await arrancarTarea();
    act(() => term.onExit?.(0));
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("La tarea terminó");
    expect(nueva().disabled).toBe(false);
  });

  it("una tarea nueva no desmonta la terminal de la anterior: queda oculta, no cerrada", async () => {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    await conEquipo();
    await arrancarTarea();
    act(() => term.onExit?.(0));
    await arrancarTarea("otra cosa");
    expect(term.montadas).toBe(2);
    expect(term.desmontadas).toBe(0);
    const activas = screen.getAllByTestId("terminal-activa");
    expect(activas).toHaveLength(2);
    expect(activas.map((t) => t.parentElement?.hidden)).toEqual([true, false]);
  });

  it("con una tarea corriendo se puede arrancar otra con otro agente; el ocupado queda deshabilitado", async () => {
    const OTRO = { ...DEV, id: "a2", name: "Opus dev", color: "#5B7CFF" };
    tasks.taskStart
      .mockResolvedValueOnce({ pty_id: "p1", slug: "uno" })
      .mockResolvedValueOnce({ pty_id: "p2", slug: "dos" });
    await conEquipo([DEV, OTRO]);
    await arrancarTarea("primera");
    expect(nueva().disabled).toBe(false);
    fireEvent.click(nueva());
    expect((screen.getByRole("radio", { name: /Sonnet/ }) as HTMLInputElement).disabled).toBe(true);
    expect((screen.getByRole("radio", { name: /Opus dev/ }) as HTMLInputElement).checked).toBe(
      true,
    );
    fireEvent.change(screen.getByLabelText("Qué tiene que hacer"), {
      target: { value: "segunda" },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Arrancar" }));
    });
    await act(async () => {
      await Promise.all(term.launches);
    });
    expect(screen.getAllByRole("tab")).toHaveLength(2);
    expect(tasks.taskStart).toHaveBeenLastCalledWith(P.path, "segunda", "a2", 24, 80, "canal");
  });

  it.each([
    ["member_busy", /Ese agente ya tiene una tarea corriendo/],
    ["too_many_tasks", /Ya hay 3 tareas corriendo/],
  ])("si Rust dice %s: sin pestaña y el error queda en el diálogo abierto", async (kind, re) => {
    tasks.taskStart.mockRejectedValue({ kind });
    await conEquipo();
    await arrancarTarea("mi prompt");
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
    const dlg = screen.getByRole("dialog");
    expect(within(dlg).getByRole("alert").textContent).toMatch(re);
    expect((screen.getByLabelText("Qué tiene que hacer") as HTMLTextAreaElement).value).toBe(
      "mi prompt",
    );
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Sin tarea");
    fireEvent.click(screen.getByRole("button", { name: "Cancelar" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
  });

  it("un rechazo que llega después de cambiar de proyecto no reabre el diálogo en el nuevo", async () => {
    let rechazar!: (e: unknown) => void;
    tasks.taskStart.mockReturnValueOnce(
      new Promise((_ok, no) => {
        rechazar = no;
      }),
    );
    await conEquipo();
    await waitFor(() => expect(nueva().disabled).toBe(false));
    fireEvent.click(nueva());
    fireEvent.change(screen.getByLabelText("Qué tiene que hacer"), {
      target: { value: "mi prompt" },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Arrancar" }));
    });
    await pedirOtroProyecto();
    fireEvent.click(screen.getByRole("button", { name: "Cerrar y cambiar" }));
    await screen.findByRole("button", { name: "otro" });
    await act(async () => {
      rechazar({ kind: "member_busy" });
      await Promise.all(term.launches);
    });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("otro agente tras un member_busy: el diálogo arranca la tarea y el error desaparece", async () => {
    const OTRO = { ...DEV, id: "a2", name: "Opus dev", color: "#5B7CFF" };
    tasks.taskStart
      .mockRejectedValueOnce({ kind: "member_busy" })
      .mockResolvedValueOnce({ pty_id: "p2", slug: "dos", task_id: "t2" });
    await conEquipo([DEV, OTRO]);
    await arrancarTarea("mi prompt");
    fireEvent.click(screen.getByRole("radio", { name: /Opus dev/ }));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Arrancar" }));
    });
    await act(async () => {
      await Promise.all(term.launches);
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getAllByRole("tab")).toHaveLength(1);
    expect(tasks.taskStart).toHaveBeenLastCalledWith(P.path, "mi prompt", "a2", 24, 80, "canal");
  });

  it("cambiar de proyecto con varias tareas vivas pide confirmación y las cierra todas", async () => {
    const OTRO = { ...DEV, id: "a2", name: "Opus dev", color: "#5B7CFF" };
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    await conEquipo([DEV, OTRO]);
    await arrancarTarea("primera");
    fireEvent.click(nueva());
    fireEvent.change(screen.getByLabelText("Qué tiene que hacer"), {
      target: { value: "segunda" },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Arrancar" }));
    });
    await act(async () => {
      await Promise.all(term.launches);
    });
    expect(term.montadas).toBe(2);
    await pedirOtroProyecto();
    fireEvent.click(screen.getByRole("button", { name: "Cerrar y cambiar" }));
    await screen.findByRole("button", { name: "otro" });
    await waitFor(() => expect(term.desmontadas).toBe(2));
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
  });

  it("cambiar de pestaña muestra otra tarea sin desmontar ninguna terminal", async () => {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    await conEquipo();
    await arrancarTarea("primera");
    act(() => term.onExit?.(0));
    await arrancarTarea("segunda");
    const tabs = screen.getAllByRole("tab");
    expect(tabs).toHaveLength(2);
    fireEvent.click(tabs[0]);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("La tarea terminó");
    expect(screen.getAllByTestId("terminal-activa").map((t) => t.parentElement?.hidden)).toEqual([
      false,
      true,
    ]);
    expect(term.desmontadas).toBe(0);
  });

  async function pedirOtroProyecto() {
    api.projectPick.mockResolvedValue(B.path);
    api.projectOpen.mockImplementation((path: string) => Promise.resolve(path === B.path ? B : P));
    fireEvent.click(screen.getByRole("button", { name: "demo" }));
    fireEvent.click(screen.getByRole("button", { name: "Abrir carpeta…" }));
    await screen.findByRole("dialog");
  }

  it("cambiar de proyecto con tarea corriendo pide confirmación; Cancelar no cambia nada", async () => {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    await conEquipo();
    await arrancarTarea();
    await pedirOtroProyecto();
    expect(
      screen.getByText("Hay una tarea corriendo. Cambiar de proyecto la cierra."),
    ).toBeTruthy();
    // Todavía no se tocó nada: ni project_open del nuevo.
    expect(api.projectOpen).not.toHaveBeenCalledWith(B.path);
    fireEvent.click(screen.getByRole("button", { name: "Cancelar" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(api.projectOpen).not.toHaveBeenCalledWith(B.path);
    expect(screen.getByRole("button", { name: "demo" })).toBeTruthy();
    expect(screen.getByTestId("terminal-activa")).toBeTruthy();
    expect(term.desmontadas).toBe(0);
  });

  it("'Cerrar y cambiar' abre el otro proyecto y cierra la terminal de la tarea", async () => {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    await conEquipo();
    await arrancarTarea();
    await pedirOtroProyecto();
    fireEvent.click(screen.getByRole("button", { name: "Cerrar y cambiar" }));
    await screen.findByRole("button", { name: "otro" });
    expect(screen.queryByRole("dialog")).toBeNull();
    await waitFor(() => expect(term.desmontadas).toBe(1));
    await waitFor(() => expect(screen.queryByTestId("terminal-activa")).toBeNull());
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Sin tarea");
  });

  it("Cancelar la confirmación con una carpeta sin repo no abre ni inicializa nada", async () => {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    await conEquipo();
    await arrancarTarea();
    api.projectPick.mockResolvedValue(String.raw`C:\proy\plano`);
    fireEvent.click(screen.getByRole("button", { name: "demo" }));
    fireEvent.click(screen.getByRole("button", { name: "Abrir carpeta…" }));
    await screen.findByRole("dialog");
    fireEvent.click(screen.getByRole("button", { name: "Cancelar" }));
    await act(async () => {});
    expect(api.projectOpen).not.toHaveBeenCalledWith(String.raw`C:\proy\plano`);
    expect(api.projectInit).not.toHaveBeenCalled();
    expect(screen.getByTestId("terminal-activa")).toBeTruthy();
  });

  it("'Crear' repo con el banner pendiente y una tarea nueva: pide confirmar antes del init", async () => {
    const PLANO = { path: String.raw`C:\proy\plano`, name: "plano" };
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    await conEquipo();
    api.projectPick.mockResolvedValue(PLANO.path);
    api.projectOpen.mockImplementation((path: string) =>
      path === PLANO.path ? Promise.reject({ kind: "no_repo" }) : Promise.resolve(P),
    );
    api.projectInit.mockResolvedValue(PLANO);
    // Sin tarea todavía: no se pregunta y aparece el banner de crear.
    fireEvent.click(screen.getByRole("button", { name: "demo" }));
    fireEvent.click(screen.getByRole("button", { name: "Abrir carpeta…" }));
    await screen.findByRole("group", { name: "Crear repositorio" });
    await arrancarTarea();
    fireEvent.click(screen.getByRole("button", { name: "Crear" }));
    await screen.findByRole("dialog");
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancelar" }));
    await act(async () => {});
    expect(api.projectInit).not.toHaveBeenCalled();
    expect(screen.getByTestId("terminal-activa")).toBeTruthy();
    expect(screen.getByRole("button", { name: "demo" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Crear" }));
    await screen.findByRole("dialog");
    fireEvent.click(screen.getByRole("button", { name: "Cerrar y cambiar" }));
    await screen.findByRole("button", { name: "plano" });
    expect(api.projectInit).toHaveBeenCalledWith(PLANO.path);
    expect(screen.queryByTestId("terminal-activa")).toBeNull();
  });

  it("reabrir el mismo proyecto con otra caja o barra final no pide confirmación", async () => {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    await conEquipo();
    await arrancarTarea();
    api.projectPick.mockResolvedValue(P.path.toUpperCase() + "\\");
    fireEvent.click(screen.getByRole("button", { name: "demo" }));
    fireEvent.click(screen.getByRole("button", { name: "Abrir carpeta…" }));
    await act(async () => {});
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByTestId("terminal-activa")).toBeTruthy();
    expect(term.desmontadas).toBe(0);
  });

  it("tras un fallo de task_start, Nueva tarea se reabre con el prompt y el agente", async () => {
    tasks.taskStart.mockRejectedValue({ kind: "claude_missing" });
    await conEquipo();
    await arrancarTarea("mi prompt largo");
    fireEvent.click(nueva());
    expect((screen.getByLabelText("Qué tiene que hacer") as HTMLTextAreaElement).value).toBe(
      "mi prompt largo",
    );
    expect((screen.getByRole("radio", { name: /Sonnet/ }) as HTMLInputElement).checked).toBe(true);
  });

  it("sin tarea corriendo, cambiar de proyecto no pide confirmación", async () => {
    await conEquipo();
    api.projectPick.mockResolvedValue(B.path);
    api.projectOpen.mockResolvedValue(B);
    fireEvent.click(screen.getByRole("button", { name: "demo" }));
    fireEvent.click(screen.getByRole("button", { name: "Abrir carpeta…" }));
    await screen.findByRole("button", { name: "otro" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("orientación", () => {
  it("es vertical solo si el alto supera al ancho", () => {
    expect(esVertical(1080, 1920)).toBe(true);
    expect(esVertical(1920, 1080)).toBe(false);
    expect(esVertical(1000, 1000)).toBe(false);
  });

  it("en 1920×1080 usa el layout horizontal", () => {
    ventana(1920, 1080);
    render(<App />);
    expect(screen.getByTestId("app").classList.contains("portrait")).toBe(false);
  });

  it("en 1080×1920 usa el layout vertical", () => {
    ventana(1080, 1920);
    render(<App />);
    expect(screen.getByTestId("app").classList.contains("portrait")).toBe(true);
  });

  it("cambia de layout al redimensionar la ventana", () => {
    ventana(1920, 1080);
    render(<App />);
    act(() => {
      ventana(1080, 1920);
      window.dispatchEvent(new Event("resize"));
    });
    expect(screen.getByTestId("app").classList.contains("portrait")).toBe(true);
    act(() => {
      ventana(1920, 1080);
      window.dispatchEvent(new Event("resize"));
    });
    expect(screen.getByTestId("app").classList.contains("portrait")).toBe(false);
  });
});

describe("cambios de la tarea", () => {
  it("sin tarea no hay lista ni diff; con tarea se montan la lista y el diff y J/K cambian de archivo", async () => {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "arreglar-el-login" });
    cambios.list.mockResolvedValue({
      base: "b",
      truncated: false,
      files: ["a.ts", "b.ts"].map((path) => ({
        path,
        status: "modified",
        additions: 1,
        deletions: 0,
        binary: false,
      })),
    });
    cambios.file.mockImplementation((_p: string, _s: string, file: string) =>
      Promise.resolve({ base: { kind: "missing" }, current: { kind: "text", text: file } }),
    );
    await conEquipo();
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(screen.queryByTestId("diff")).toBeNull();
    await arrancarTarea();
    expect(await screen.findByTestId("diff")).toBeTruthy();
    expect(cambios.list).toHaveBeenCalledWith(P.path, "arreglar-el-login");
    expect(screen.getAllByRole("option")).toHaveLength(2);
    expect((await screen.findByTestId("diff")).textContent).toBe("a.ts=a.ts");
    fireEvent.keyDown(window, { key: "j" });
    await waitFor(() => expect(screen.getByTestId("diff").textContent).toBe("b.ts=b.ts"));
  });

  it("si el worktree no existe todavía muestra el texto fijo y ningún diff", async () => {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    await conEquipo();
    await arrancarTarea();
    expect((await screen.findByRole("alert")).textContent).toBe(
      "El worktree de la tarea todavía no existe o ya no está.",
    );
    expect(screen.queryByTestId("diff")).toBeNull();
  });
});

describe("el diff", () => {
  const lista = (...paths: string[]) => ({
    base: "b",
    truncated: false,
    files: paths.map((path) => ({
      path,
      status: "modified",
      additions: 1,
      deletions: 0,
      binary: false,
    })),
  });

  it("mientras llegan las versiones muestra Cargando diff…", async () => {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    cambios.list.mockResolvedValue(lista("a.ts"));
    cambios.file.mockReturnValue(new Promise(() => {}));
    await conEquipo();
    await arrancarTarea();
    expect(await screen.findByText("Cargando diff…")).toBeTruthy();
    expect(screen.queryByTestId("diff")).toBeNull();
  });

  it("si el diff tira, cae solo el panel: las terminales siguen y otro archivo se ve bien", async () => {
    const err = vi.spyOn(console, "error").mockImplementation(() => {});
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    cambios.list.mockResolvedValue(lista("a.ts", "roto.ts"));
    cambios.file.mockImplementation((_p: string, _s: string, file: string) =>
      Promise.resolve({ base: { kind: "missing" }, current: { kind: "text", text: file } }),
    );
    await conEquipo();
    await arrancarTarea();
    await screen.findByTestId("diff");
    const desmontadas = term.desmontadas;
    fireEvent.keyDown(window, { key: "j" });
    expect(await screen.findByText("No se pudo mostrar el diff.")).toBeTruthy();
    expect(screen.getByTestId("terminal-activa")).toBeTruthy();
    expect(term.desmontadas).toBe(desmontadas);
    fireEvent.keyDown(window, { key: "k" });
    await waitFor(() => expect(screen.getByTestId("diff").textContent).toBe("a.ts=a.ts"));
    expect(screen.queryByText("No se pudo mostrar el diff.")).toBeNull();
    err.mockRestore();
  });

  it("si un archivo falla y llegan versiones nuevas del mismo archivo, el diff se recupera", async () => {
    const err = vi.spyOn(console, "error").mockImplementation(() => {});
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    // Una lectura nueva devuelve un objeto nuevo, como Rust.
    cambios.list.mockImplementation(() => Promise.resolve(lista("a.ts")));
    let texto = "malo";
    cambios.file.mockImplementation(() =>
      Promise.resolve({ base: { kind: "missing" }, current: { kind: "text", text: texto } }),
    );
    await conEquipo();
    await arrancarTarea();
    expect(await screen.findByText("No se pudo mostrar el diff.")).toBeTruthy();
    texto = "bueno";
    fireEvent.click(screen.getByRole("button", { name: "Actualizar" }));
    await waitFor(() => expect(screen.getByTestId("diff").textContent).toBe("a.ts=bueno"));
    expect(screen.queryByText("No se pudo mostrar el diff.")).toBeNull();
    err.mockRestore();
  });

  it("un refresco con el diff sano no vuelve a montar el DiffView", async () => {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x" });
    cambios.list.mockImplementation(() => Promise.resolve(lista("a.ts")));
    let texto = "uno";
    cambios.file.mockImplementation(() =>
      Promise.resolve({ base: { kind: "missing" }, current: { kind: "text", text: texto } }),
    );
    await conEquipo();
    await arrancarTarea();
    await waitFor(() => expect(screen.getByTestId("diff").textContent).toBe("a.ts=uno"));
    expect(cambios.montajes).toBe(1);
    texto = "dos";
    fireEvent.click(screen.getByRole("button", { name: "Actualizar" }));
    await waitFor(() => expect(screen.getByTestId("diff").textContent).toBe("a.ts=dos"));
    expect(cambios.montajes).toBe(1);
  });
});

describe("barra de decisión en la app", () => {
  const unaLista = {
    base: "b",
    truncated: false,
    root_branch: "main",
    files: [{ path: "a.ts", status: "modified", additions: 1, deletions: 0, binary: false }],
  };
  const decidir = (n: string) => screen.getByRole("button", { name: n });

  /** Arranca una tarea, la deja terminar (la terminal sale) y abre el diálogo de Aplicar. */
  async function listaParaAplicar() {
    tasks.taskStart.mockResolvedValue({ pty_id: "p1", slug: "x", task_id: "t1" });
    cambios.list.mockResolvedValue(unaLista);
    cambios.file.mockResolvedValue({
      base: { kind: "missing" },
      current: { kind: "text", text: "" },
    });
    await conEquipo();
    await arrancarTarea();
    expect(decidir("Aplicar a la rama actual").hasAttribute("disabled")).toBe(true); // viva
    act(() => term.onExit?.(0));
    // Terminada la tarea, "Aplicar" sigue apagado hasta aceptar lo que falta decidir.
    expect(decidir("Aplicar a la rama actual").hasAttribute("disabled")).toBe(true);
    await aceptarArchivo();
    await waitFor(() =>
      expect(decidir("Aplicar a la rama actual").hasAttribute("disabled")).toBe(false),
    );
    fireEvent.click(decidir("Aplicar a la rama actual"));
  }
  const botonDelDialogo = (n: string) =>
    [...screen.getByRole("dialog").querySelectorAll("button")].find((b) => b.textContent === n)!;

  it("tras aplicar bien, muestra Tarea aplicada y no el error de la lista", async () => {
    await listaParaAplicar();
    expect(await screen.findByTestId("diff")).toBeTruthy(); // antes de aplicar hay diff
    cambios.apply.mockResolvedValue({ cleaned: true });
    fireEvent.click(botonDelDialogo("Aplicar"));
    expect((await screen.findAllByText("Tarea aplicada")).length).toBeGreaterThan(0);
    // El worktree ya no existe: tampoco se muestra el diff del último archivo.
    expect(screen.queryByTestId("diff")).toBeNull();
    expect(screen.getByText("Sin cambios para mostrar.")).toBeTruthy();
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(screen.queryByText(/todavía no existe/)).toBeNull();
  });

  it("con una acción en curso no se cambia de proyecto ni se arranca otra tarea, y el resultado se ve", async () => {
    await listaParaAplicar();
    let terminar!: (v: { cleaned: boolean }) => void;
    cambios.apply.mockReturnValue(new Promise((ok) => (terminar = ok)));
    fireEvent.click(botonDelDialogo("Aplicar"));
    await waitFor(() => expect(cambios.apply).toHaveBeenCalled());
    // Cambiar de proyecto: no pasa nada (ni siquiera se llega a project_open).
    api.projectPick.mockResolvedValue(String.raw`C:\proy\otro`);
    api.projectOpen.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "demo" }));
    fireEvent.click(screen.getByRole("button", { name: "Abrir carpeta…" }));
    await act(async () => {});
    expect(api.projectOpen).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "demo" })).toBeTruthy();
    // Otra tarea: el botón sigue apagado.
    expect(nueva().disabled).toBe(true);
    expect(nueva().title).toBe("Hay una acción en curso");
    expect(screen.getByRole("button", { name: "Actualizar" }).hasAttribute("disabled")).toBe(true);
    expect(screen.getByText(/Hay una acción en curso. Esperá a que termine/)).toBeTruthy();
    await act(async () => terminar({ cleaned: false }));
    expect((await screen.findAllByText(/El merge se hizo/)).length).toBeGreaterThan(0);
    expect(nueva().disabled).toBe(false);
    expect(screen.queryByText(/Hay una acción en curso. Esperá a que termine/)).toBeNull();
  });
});

describe("varias tareas: pestañas y barra de decisión", () => {
  const OTRO = { ...DEV, id: "a2", name: "Opus dev", color: "#5B7CFF" };
  const lista = {
    base: "b",
    truncated: false,
    root_branch: "main",
    files: [{ path: "a.ts", status: "modified", additions: 1, deletions: 0, binary: false }],
  };
  const tab = (i: number) => screen.getAllByRole("tab")[i] as HTMLButtonElement;
  const boton = (n: string) => screen.getByRole("button", { name: n }) as HTMLButtonElement;
  const apagado = (n: string) => boton(n).disabled;
  const delDialogo = (n: string) =>
    [...screen.getByRole("dialog").querySelectorAll("button")].find((b) => b.textContent === n)!;
  const punto = (i: number) => tab(i).querySelector(".dot")?.className.replace("dot ", "");

  /** Dos tareas (uno y dos) con el mismo agente; la primera ya terminó. Queda elegida la segunda. */
  async function dosTareas(terminarSegunda: boolean) {
    tasks.taskStart
      .mockResolvedValueOnce({ pty_id: "p1", slug: "uno", task_id: "t1" })
      .mockResolvedValueOnce({ pty_id: "p2", slug: "dos", task_id: "t2" });
    cambios.list.mockResolvedValue(lista);
    cambios.file.mockResolvedValue({
      base: { kind: "missing" },
      current: { kind: "text", text: "" },
    });
    await conEquipo([DEV, OTRO]);
    await arrancarTarea("primera");
    act(() => term.onExit?.(0));
    await arrancarTarea("segunda");
    if (terminarSegunda) act(() => term.onExit?.(0));
  }
  const aplicarEnLaElegida = async () => {
    await aceptarArchivo();
    await waitFor(() => expect(apagado("Aplicar a la rama actual")).toBe(false));
    fireEvent.click(boton("Aplicar a la rama actual"));
    await act(async () => {
      fireEvent.click(delDialogo("Aplicar"));
    });
  };

  it("la pestaña muestra el estado en vivo de SU tarea (permiso) y la otra no", async () => {
    await dosTareas(false);
    expect(punto(0)).toBe("terminada");
    await act(async () => {
      ev.emitir({ task_id: "t2", kind: "permission", tool: "Bash", file: null });
    });
    await waitFor(() => expect(punto(1)).toBe("permiso"));
    expect(punto(0)).toBe("terminada");
  });

  it("el estado en vivo no se mezcla entre pestañas vivas", async () => {
    tasks.taskStart
      .mockResolvedValueOnce({ pty_id: "p1", slug: "uno", task_id: "t1" })
      .mockResolvedValueOnce({ pty_id: "p2", slug: "dos", task_id: "t2" });
    await conEquipo([DEV, OTRO]);
    await arrancarTarea("primera");
    await arrancarTarea("segunda");
    await act(async () => {
      ev.emitir({ task_id: "t1", kind: "permission", tool: "Bash", file: null });
    });
    await waitFor(() => expect(punto(0)).toBe("permiso"));
    expect(punto(1)).toBe("esperando");
  });

  it("con una acción en curso no se cambia de pestaña, y después sí", async () => {
    await dosTareas(true);
    fireEvent.click(tab(0));
    let terminar!: (v: { cleaned: boolean }) => void;
    cambios.apply.mockReturnValue(new Promise((ok) => (terminar = ok)));
    await aplicarEnLaElegida();
    await waitFor(() => expect(cambios.apply).toHaveBeenCalled());
    expect(tab(1).disabled).toBe(true);
    fireEvent.click(tab(1));
    expect(tab(0).getAttribute("aria-selected")).toBe("true");
    await act(async () => terminar({ cleaned: true }));
    await waitFor(() => expect(tab(1).disabled).toBe(false));
    fireEvent.click(tab(1));
    expect(tab(1).getAttribute("aria-selected")).toBe("true");
  });

  it("raíz dudosa en A sobrevive al cambio de pestaña; Actualizar en B no la libera, en A sí", async () => {
    await dosTareas(true);
    fireEvent.click(tab(0));
    cambios.apply.mockRejectedValue({ kind: "root_dirty_after_error" });
    await aplicarEnLaElegida();
    await waitFor(() => expect(apagado("Aplicar a la rama actual")).toBe(true));
    await waitFor(() => expect(tab(1).disabled).toBe(false));
    fireEvent.click(tab(1));
    await aceptarArchivo();
    await waitFor(() => expect(apagado("Aplicar a la rama actual")).toBe(false));
    fireEvent.click(boton("Actualizar")); // Actualizar en B
    fireEvent.click(tab(0));
    expect(apagado("Aplicar a la rama actual")).toBe(true);
    expect(apagado("Rechazar archivo")).toBe(true);
    expect(apagado("Descartar worktree")).toBe(false);
    await waitFor(() => expect(boton("Actualizar").disabled).toBe(false));
    fireEvent.click(boton("Actualizar")); // Actualizar en A
    await waitFor(() => expect(apagado("Aplicar a la rama actual")).toBe(false));
  });

  it("una tarea ya aplicada sigue bloqueada al volver a su pestaña", async () => {
    await dosTareas(true);
    fireEvent.click(tab(0));
    cambios.apply.mockResolvedValue({ cleaned: true });
    await aplicarEnLaElegida();
    await screen.findByText("Tarea aplicada");
    fireEvent.click(tab(1));
    await waitFor(() => expect(apagado("Descartar worktree")).toBe(false));
    fireEvent.click(tab(0));
    for (const n of ["Descartar worktree", "Aplicar a la rama actual", "Rechazar archivo"]) {
      expect(apagado(n), n).toBe(true);
    }
  });

  it("merge hecho sin limpiar: al volver a la pestaña solo queda Descartar", async () => {
    await dosTareas(true);
    fireEvent.click(tab(0));
    cambios.apply.mockResolvedValue({ cleaned: false });
    await aplicarEnLaElegida();
    await screen.findAllByText(/El merge se hizo/);
    await waitFor(() => expect(tab(1).disabled).toBe(false));
    fireEvent.click(tab(1));
    await aceptarArchivo();
    await waitFor(() => expect(apagado("Aplicar a la rama actual")).toBe(false));
    fireEvent.click(tab(0));
    expect(apagado("Aplicar a la rama actual")).toBe(true);
    expect(apagado("Descartar worktree")).toBe(false);
  });

  const cruz = () => screen.queryAllByRole("button", { name: /Cerrar la pestaña/ });

  it("el ✕ solo sale en tareas no vivas y cierra la pestaña y su terminal", async () => {
    await dosTareas(false);
    expect(cruz()).toHaveLength(1); // solo la primera (terminada); la segunda corre
    expect(tab(0).parentElement?.querySelector(".tab-x")).toBeTruthy();
    expect(tab(1).parentElement?.querySelector(".tab-x")).toBeNull();
    fireEvent.click(cruz()[0]);
    expect(screen.getAllByRole("tab")).toHaveLength(1);
    expect(tab(0).getAttribute("aria-selected")).toBe("true"); // sigue la que corre
    await waitFor(() => expect(term.desmontadas).toBe(1));
    expect(cruz()).toHaveLength(0);
  });

  it("cerrar la seleccionada elige la vecina; cerrar la última deja 'Sin tarea'", async () => {
    await dosTareas(true);
    expect(tab(1).getAttribute("aria-selected")).toBe("true");
    fireEvent.click(cruz()[1]); // cierra la seleccionada (la segunda)
    expect(tab(0).getAttribute("aria-selected")).toBe("true");
    fireEvent.click(cruz()[0]);
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Sin tarea");
    await waitFor(() => expect(term.desmontadas).toBe(2));
  });

  it("un arranque rechazado vuelve a la pestaña elegida antes, no a la vecina", async () => {
    await dosTareas(true);
    fireEvent.click(tab(0));
    tasks.taskStart.mockRejectedValueOnce({ kind: "member_busy" });
    await arrancarTarea("tercera");
    expect(screen.getAllByRole("tab")).toHaveLength(2);
    expect(tab(0).getAttribute("aria-selected")).toBe("true");
    expect(tab(1).getAttribute("aria-selected")).toBe("false");
  });

  it("con una acción en curso el ✕ no cierra nada", async () => {
    await dosTareas(true);
    fireEvent.click(tab(0));
    cambios.apply.mockReturnValue(new Promise(() => {}));
    await aplicarEnLaElegida();
    await waitFor(() => expect(cambios.apply).toHaveBeenCalled());
    for (const x of cruz()) expect((x as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(cruz()[1]);
    expect(screen.getAllByRole("tab")).toHaveLength(2);
  });
});
