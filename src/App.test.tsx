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

vi.mock("./features/terminal/Terminal", () => ({
  Terminal: ({ launch }: { launch: unknown }) => (
    <div data-testid={launch ? "terminal-activa" : "terminal-vacia"} />
  ),
}));

function ventana(ancho: number, alto: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: ancho });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: alto });
}

beforeEach(() => {
  vi.clearAllMocks();
  api.projectRecent.mockResolvedValue([]);
});
afterEach(cleanup);

describe("App (layout vacío)", () => {
  it("muestra la marca y las cuatro zonas", async () => {
    await renderConProyecto();
    expect(screen.getByText("Orquesta")).toBeTruthy();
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
    for (const name of ["Agregar agente", "Nueva tarea", "Descartar worktree", "Aplicar a main"]) {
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
