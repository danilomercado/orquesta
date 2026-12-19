import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import App from "./App";

// Decisiones por bloque dentro de la app: aceptar, rechazar, "todo decidido" y archivos sin abrir.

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

const term = vi.hoisted(() => ({
  launches: [] as Promise<unknown>[],
  onExit: undefined as ((c: number) => void) | undefined,
}));
vi.mock("./features/terminal/Terminal", async () => {
  const { useEffect } = await import("react");
  type P = { launch: ((r: number, c: number, ch: unknown) => Promise<string>) | null };
  return {
    Terminal: ({ launch, onExit }: P & { onExit?: (c: number) => void }) => {
      useEffect(() => {
        if (!launch) return;
        term.onExit = onExit;
        term.launches.push(launch(24, 80, "canal").catch(() => "error"));
        // eslint-disable-next-line react-hooks/exhaustive-deps
      }, []);
      return <div data-testid={launch ? "terminal-activa" : "terminal-vacia"} />;
    },
  };
});

const fx = vi.hoisted(() => ({ taskStart: vi.fn() }));
vi.mock("./features/tasks/tasksApi", async (orig) => ({
  ...(await orig<typeof import("./features/tasks/tasksApi")>()),
  taskStart: fx.taskStart,
}));

const core = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: core.invoke,
  Channel: class {
    onmessage: (m: unknown) => void = () => {};
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: () => Promise.resolve(() => {}),
}));

const cambios = vi.hoisted(() => ({
  list: vi.fn(),
  file: vi.fn(),
  hunks: vi.fn(),
  rechazar: vi.fn(),
  apply: vi.fn(),
}));
vi.mock("./features/changes/changesApi", async (orig) => ({
  ...(await orig<typeof import("./features/changes/changesApi")>()),
  changesList: cambios.list,
  changesFile: cambios.file,
  changesHunks: cambios.hunks,
  changesRejectHunk: cambios.rechazar,
  changesApply: cambios.apply,
}));
const diff = vi.hoisted(() => ({ marcas: [] as unknown[], irA: [] as unknown[] }));
vi.mock("./features/diff/DiffView", () => ({
  DiffView: (p: { path: string; marcas?: unknown; irA?: unknown }) => {
    diff.marcas.push(p.marcas);
    diff.irA.push(p.irA);
    return <div data-testid="diff" data-path={p.path} />;
  },
}));

const P = { path: String.raw`C:\proy\demo`, name: "demo" };
const DEV = {
  id: "d1",
  name: "Sonnet",
  model: "sonnet",
  kind: "desarrolla",
  role: "",
  color: "#FF8A3D",
};
const archivo = (path: string) => ({
  path,
  status: "modified",
  additions: 1,
  deletions: 0,
  binary: false,
});
const LISTA = {
  base: "b",
  truncated: false,
  root_branch: "main",
  files: [archivo("a.ts"), archivo("b.ts")],
};
const hk = (id: string, start: number) => ({
  id,
  old_start: start,
  old_lines: 3,
  new_start: start,
  new_lines: 4,
  fn: null,
});
/** Cada lectura devuelve un objeto nuevo, como el `invoke` real (el hook relee por identidad). */
const listaDe = (l: object) =>
  cambios.list.mockImplementation(() => Promise.resolve(structuredClone(l)));
const TRES = { whole: false, hunks: [hk("x-0", 3), hk("y-0", 30), hk("z-0", 60)] };
const ENTERO = { whole: true, hunks: [] };

async function montarConTareaTerminada(terminar = true) {
  const teamApi = await import("./features/team/teamApi");
  vi.mocked(teamApi.teamGet).mockResolvedValue([DEV] as never);
  api.projectRecent.mockResolvedValue([P]);
  api.projectOpen.mockResolvedValue(P);
  render(<App />);
  await screen.findByRole("button", { name: "demo" });
  await screen.findByText("Sonnet");
  await arrancarTarea();
  if (terminar) act(() => term.onExit?.(0));
}
async function arrancarTarea(texto = "algo") {
  const nueva = screen.getByRole("button", { name: "Nueva tarea" }) as HTMLButtonElement;
  await waitFor(() => expect(nueva.disabled).toBe(false));
  fireEvent.click(nueva);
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
const archivos = () => screen.getByRole("listbox", { name: "Archivos cambiados" });
const opcion = (n: RegExp) => within(archivos()).getByRole("option", { name: n });
const resumen = () => document.querySelector(".resumen")?.textContent ?? "";
const APLICAR = "Aplicar a la rama actual";

beforeEach(() => {
  vi.clearAllMocks();
  core.invoke.mockResolvedValue(null);
  term.launches.length = 0;
  diff.marcas.length = 0;
  diff.irA.length = 0;
  api.projectRecent.mockResolvedValue([]);
  listaDe(LISTA);
  cambios.file.mockResolvedValue({
    base: { kind: "missing" },
    current: { kind: "text", text: "" },
  });
  cambios.hunks.mockImplementation((_p: string, _s: string, f: string) =>
    Promise.resolve(f === "a.ts" ? TRES : ENTERO),
  );
  cambios.rechazar.mockResolvedValue(undefined);
  cambios.apply.mockResolvedValue({ cleaned: true });
  fx.taskStart.mockResolvedValue({ pty_id: "p1", slug: "uno", task_id: "t1" });
});
afterEach(cleanup);

describe("decisiones por bloque en la app", () => {
  it("Aplicar espera: bloques pendientes y un archivo que no se abrió cuentan como por decidir", async () => {
    await montarConTareaTerminada();
    await screen.findByRole("button", { name: "Aceptar el bloque 1" });
    // 3 bloques de a.ts + b.ts sin abrir.
    await waitFor(() => expect(resumen()).toMatch(/4 por decidir/));
    expect(resumen()).toMatch(/1 archivo sin abrir/);
    expect(apagado(APLICAR)).toBe(true);

    for (const n of [1, 2, 3]) fireEvent.click(boton(`Aceptar el bloque ${n}`));
    await waitFor(() => expect(resumen()).toMatch(/1 por decidir/));
    expect(apagado(APLICAR)).toBe(true); // b.ts todavía sin abrir

    fireEvent.click(opcion(/b\.ts/));
    fireEvent.click(await screen.findByRole("button", { name: "Aceptar el archivo" }));
    await waitFor(() => expect(resumen()).toMatch(/Todo decidido/));
    expect(resumen()).toMatch(/4 bloques aceptados/);
    expect(apagado(APLICAR)).toBe(false);
  });

  it("Aceptar todo el archivo, y desaceptar un bloque vuelve a apagar Aplicar", async () => {
    listaDe({ ...LISTA, files: [archivo("a.ts")] });
    await montarConTareaTerminada();
    fireEvent.click(await screen.findByRole("button", { name: "Aceptar todo el archivo" }));
    await waitFor(() => expect(apagado(APLICAR)).toBe(false));
    expect(resumen()).toMatch(/Todo decidido/);
    fireEvent.click(boton("Aceptar el bloque 2")); // alterna: vuelve a sin decidir
    await waitFor(() => expect(apagado(APLICAR)).toBe(true));
    expect(resumen()).toMatch(/1 por decidir/);
  });

  it("marcas por archivo: sin abrir, con bloques por decidir y todo aceptado", async () => {
    await montarConTareaTerminada();
    await screen.findByRole("button", { name: "Aceptar el bloque 1" });
    const marca = (n: RegExp) => within(opcion(n)).getByRole("img").getAttribute("aria-label");
    await waitFor(() => expect(marca(/a\.ts/)).toBe("bloques por decidir"));
    expect(marca(/b\.ts/)).toBe("sin abrir");
    fireEvent.click(boton("Aceptar todo el archivo"));
    await waitFor(() => expect(marca(/a\.ts/)).toBe("todo aceptado"));
  });

  it("rechazar un bloque: sin diálogo, avisa, relee lista y bloques; el aceptado que ya no está vuelve a sin decidir", async () => {
    listaDe({ ...LISTA, files: [archivo("a.ts")] });
    await montarConTareaTerminada();
    fireEvent.click(await screen.findByRole("button", { name: "Aceptar todo el archivo" }));
    await waitFor(() => expect(apagado(APLICAR)).toBe(false));
    // Tras rechazar el 2.º, Rust devuelve dos bloques; el 3.º cambia de id (el diff cambió).
    cambios.hunks.mockResolvedValue({ whole: false, hunks: [hk("x-0", 3), hk("nuevo-0", 58)] });
    const listas = cambios.list.mock.calls.length;
    fireEvent.click(boton("Rechazar el bloque 2"));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(cambios.rechazar).toHaveBeenCalledWith(P.path, "uno", "a.ts", "y-0");
    await waitFor(() => expect(cambios.list.mock.calls.length).toBeGreaterThan(listas));
    await waitFor(() => expect(screen.getByText(/Bloque 2 rechazado/)).toBeTruthy());
    await waitFor(() =>
      expect(boton("Aceptar el bloque 2").getAttribute("aria-pressed")).toBe("false"),
    );
    // x-0 sigue aceptado; el id nuevo vuelve a sin decidir.
    expect(boton("Aceptar el bloque 1").getAttribute("aria-pressed")).toBe("true");
    expect(resumen()).toMatch(/1 por decidir/);
    expect(apagado(APLICAR)).toBe(true);
  });

  it("el doble clic en Rechazar manda un solo pedido", async () => {
    listaDe({ ...LISTA, files: [archivo("a.ts")] });
    let soltar!: () => void;
    cambios.rechazar.mockReturnValue(new Promise<void>((r) => (soltar = r)));
    await montarConTareaTerminada();
    const b = await screen.findByRole("button", { name: "Rechazar el bloque 1" });
    fireEvent.click(b);
    fireEvent.click(b);
    expect(cambios.rechazar).toHaveBeenCalledTimes(1);
    expect(apagado("Descartar worktree")).toBe(true); // hay una acción en curso
    await act(async () => soltar());
    await waitFor(() => expect((b as HTMLButtonElement).disabled).toBe(false));
  });

  it("un archivo entero: Rechazar abre el diálogo de Rechazar archivo y usa changes_reject", async () => {
    listaDe({ ...LISTA, files: [archivo("b.ts")] });
    await montarConTareaTerminada();
    fireEvent.click(await screen.findByRole("button", { name: "Rechazar el archivo" }));
    const dlg = await screen.findByRole("dialog");
    expect(dlg.textContent).toMatch(/Rechazar b\.ts/);
    expect(cambios.rechazar).not.toHaveBeenCalled();
    await act(async () => {
      fireEvent.click(within(dlg).getByRole("button", { name: "Rechazar archivo" }));
    });
    await waitFor(() =>
      expect(core.invoke).toHaveBeenCalledWith("changes_reject", {
        path: P.path,
        slug: "uno",
        file: "b.ts",
      }),
    );
    expect(cambios.rechazar).not.toHaveBeenCalled();
  });

  it("con la tarea viva los botones de bloque están apagados", async () => {
    listaDe({ ...LISTA, files: [archivo("a.ts")] });
    await montarConTareaTerminada(false);
    await screen.findByRole("button", { name: "Aceptar el bloque 1" });
    for (const n of ["Aceptar", "Rechazar"]) expect(apagado(`${n} el bloque 1`)).toBe(true);
    expect(apagado("Aceptar todo el archivo")).toBe(true);
    act(() => term.onExit?.(0));
    await waitFor(() => expect(apagado("Rechazar el bloque 1")).toBe(false));
  });

  it("Ir al bloque lleva el diff a la línea del bloque y pasa las marcas al diff", async () => {
    listaDe({ ...LISTA, files: [archivo("a.ts")] });
    await montarConTareaTerminada();
    fireEvent.click(await screen.findByRole("button", { name: "Ir al bloque 2" }));
    await waitFor(() => expect(diff.irA[diff.irA.length - 1]).toEqual({ linea: 30 }));
    fireEvent.click(boton("Aceptar el bloque 2"));
    await waitFor(() =>
      expect(diff.marcas[diff.marcas.length - 1]).toEqual([
        { desde: 3, hasta: 6, aceptado: false },
        { desde: 30, hasta: 33, aceptado: true },
        { desde: 60, hasta: 63, aceptado: false },
      ]),
    );
  });

  it("la lista truncada nunca queda toda decidida", async () => {
    listaDe({ ...LISTA, files: [archivo("b.ts")], truncated: true });
    await montarConTareaTerminada();
    fireEvent.click(await screen.findByRole("button", { name: "Aceptar el archivo" }));
    await waitFor(() => expect(resumen()).toMatch(/1 por decidir/));
    expect(apagado(APLICAR)).toBe(true);
  });

  describe("después de un Aplicar a medias las tarjetas esperan (como la barra)", () => {
    const aplicar = async () => {
      listaDe({ ...LISTA, files: [archivo("a.ts")] });
      await montarConTareaTerminada();
      fireEvent.click(await screen.findByRole("button", { name: "Aceptar todo el archivo" }));
      await waitFor(() => expect(apagado(APLICAR)).toBe(false));
      fireEvent.click(boton(APLICAR));
      const dlg = await screen.findByRole("dialog");
      await act(async () => {
        fireEvent.click(within(dlg).getByRole("button", { name: "Aplicar" }));
      });
    };
    const tarjetas = ["Aceptar el bloque 1", "Rechazar el bloque 1"];

    it("merge hecho sin limpiar (cleaned: false)", async () => {
      cambios.apply.mockResolvedValue({ cleaned: false });
      await aplicar();
      await waitFor(() =>
        expect(screen.getAllByText(/El merge se hizo/).length).toBeGreaterThan(0),
      );
      for (const n of tarjetas) await waitFor(() => expect(apagado(n), n).toBe(true));
      fireEvent.click(boton("Rechazar el bloque 1"));
      expect(cambios.rechazar).not.toHaveBeenCalled();
    });

    it("raíz dudosa tras un error: esperan hasta el próximo Actualizar manual", async () => {
      cambios.apply.mockRejectedValue({ kind: "root_dirty_after_error" });
      await aplicar();
      for (const n of tarjetas) await waitFor(() => expect(apagado(n), n).toBe(true));
      fireEvent.click(boton("Actualizar"));
      for (const n of tarjetas) await waitFor(() => expect(apagado(n), n).toBe(false));
    });
  });

  it("un archivo aceptado y sin abrir vuelve a sin abrir si la lista lo trae distinto", async () => {
    await montarConTareaTerminada();
    fireEvent.click(await screen.findByRole("button", { name: "Aceptar todo el archivo" }));
    fireEvent.click(opcion(/b\.ts/));
    fireEvent.click(await screen.findByRole("button", { name: "Aceptar el archivo" }));
    await waitFor(() => expect(apagado(APLICAR)).toBe(false));
    // El agente (o Danilo) cambió a.ts: la lista lo trae con otros números.
    listaDe({ ...LISTA, files: [{ ...archivo("a.ts"), additions: 9 }, archivo("b.ts")] });
    fireEvent.click(boton("Actualizar"));
    await waitFor(() => expect(resumen()).toMatch(/1 por decidir/));
    expect(resumen()).toMatch(/1 archivo sin abrir/);
    expect(apagado(APLICAR)).toBe(true);
    const marca = within(opcion(/a\.ts/)).getByRole("img").getAttribute("aria-label");
    expect(marca).toBe("sin abrir");
  });

  it("el aviso de un rechazo no se ve en otra tarea", async () => {
    fx.taskStart
      .mockResolvedValueOnce({ pty_id: "p1", slug: "uno", task_id: "t1" })
      .mockResolvedValueOnce({ pty_id: "p2", slug: "dos", task_id: "t2" });
    listaDe({ ...LISTA, files: [archivo("a.ts")] });
    await montarConTareaTerminada();
    fireEvent.click(await screen.findByRole("button", { name: "Rechazar el bloque 1" }));
    await waitFor(() => expect(screen.getByText(/Bloque 1 rechazado/)).toBeTruthy());
    await arrancarTarea("segunda");
    await screen.findByRole("button", { name: "Aceptar el bloque 1" });
    expect(screen.queryByText(/Bloque 1 rechazado/)).toBeNull();
    // Y las decisiones de la segunda tarea empiezan vacías.
    expect(boton("Aceptar el bloque 1").getAttribute("aria-pressed")).toBe("false");
  });
});
