import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { OpenProject, OpenStatus, ProjectMenu, useOpenFlow } from "./OpenProject";
import type { Project } from "./projectsApi";

const api = vi.hoisted(() => ({
  projectPick: vi.fn<() => Promise<string | null>>(),
  projectOpen: vi.fn<(p: string) => Promise<Project>>(),
  projectInit: vi.fn<(p: string) => Promise<Project>>(),
}));

vi.mock("./projectsApi", async (orig) => ({
  ...(await orig<typeof import("./projectsApi")>()),
  ...api,
}));

const A: Project = { path: "C:\\proy\\a", name: "a" };
const B: Project = { path: "C:\\proy\\b", name: "b" };

/** Mismo cableado que App: el estado del proyecto vive arriba. */
function Harness({ recientes = [A, B] }: { recientes?: Project[] }) {
  const [project, setProject] = useState<Project | null>(null);
  const flow = useOpenFlow(setProject);
  return (
    <div>
      <ProjectMenu project={project} flow={flow} recientes={recientes} />
      {project === null ? (
        <OpenProject flow={flow} recientes={recientes} />
      ) : (
        <OpenStatus flow={flow} />
      )}
    </div>
  );
}

beforeEach(() => vi.clearAllMocks());
afterEach(cleanup);

const abrirCarpeta = () => fireEvent.click(screen.getByRole("button", { name: "Abrir carpeta…" }));

describe("abrir carpeta", () => {
  it("elige, abre y muestra el nombre en la barra", async () => {
    api.projectPick.mockResolvedValue(A.path);
    api.projectOpen.mockResolvedValue(A);
    render(<Harness />);
    abrirCarpeta();
    await screen.findByRole("button", { name: "a" });
    expect(api.projectOpen).toHaveBeenCalledWith(A.path);
  });

  it("cancelar el diálogo no hace nada", async () => {
    api.projectPick.mockResolvedValue(null);
    render(<Harness />);
    abrirCarpeta();
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Abrir carpeta…" })).toBeTruthy(),
    );
    expect(api.projectOpen).not.toHaveBeenCalled();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText("Sin proyecto")).toBeTruthy();
  });

  it("un doble clic con project_pick pendiente no lanza un segundo pick", async () => {
    let resolver!: (v: string | null) => void;
    api.projectPick.mockReturnValue(new Promise((r) => (resolver = r)));
    render(<Harness />);
    const boton = screen.getByRole("button", { name: "Abrir carpeta…" });
    fireEvent.click(boton);
    fireEvent.click(boton);
    expect(api.projectPick).toHaveBeenCalledTimes(1);
    expect(boton.hasAttribute("disabled")).toBe(true);
    resolver(null);
    await waitFor(() => expect(boton.hasAttribute("disabled")).toBe(false));
  });

  it("un reciente se abre con su ruta", async () => {
    api.projectOpen.mockResolvedValue(B);
    render(<Harness />);
    expect(screen.getByText(B.path)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /b\s*C:\\proy\\b/ }));
    await screen.findByRole("button", { name: "b" });
    expect(api.projectOpen).toHaveBeenCalledWith(B.path);
  });
});

describe("errores", () => {
  it("muestra el mensaje por kind como texto", async () => {
    api.projectPick.mockResolvedValue("C:\\x");
    api.projectOpen.mockRejectedValue({ kind: "not_root" });
    render(<Harness />);
    abrirCarpeta();
    expect((await screen.findByRole("alert")).textContent).toBe(
      "Elegí la carpeta raíz del repositorio.",
    );
  });

  it("un git_error con HTML en el mensaje no se renderiza (mensaje fijo)", async () => {
    api.projectPick.mockResolvedValue("C:\\x");
    api.projectOpen.mockRejectedValue({
      kind: "git_error",
      message: "<img src=x onerror=alert(1)>",
    });
    const { container } = render(<Harness />);
    abrirCarpeta();
    await screen.findByRole("alert");
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).not.toContain("onerror");
  });

  it("un rechazo sin forma de error cae en un mensaje genérico", async () => {
    api.projectPick.mockRejectedValue("boom");
    render(<Harness />);
    abrirCarpeta();
    await screen.findByRole("alert");
  });

  it("git_identity da la instrucción", async () => {
    api.projectPick.mockResolvedValue("C:\\x");
    api.projectOpen.mockRejectedValue({ kind: "no_repo" });
    api.projectInit.mockRejectedValue({ kind: "git_identity" });
    render(<Harness />);
    abrirCarpeta();
    fireEvent.click(await screen.findByRole("button", { name: "Crear" }));
    expect((await screen.findByRole("alert")).textContent).toContain("user.name y user.email");
  });
});

describe("confirmación de git init", () => {
  beforeEach(() => {
    api.projectPick.mockResolvedValue("C:\\nueva");
    api.projectOpen.mockRejectedValue({ kind: "no_commits" });
  });

  it("Cancelar no llama a project_init", async () => {
    render(<Harness />);
    abrirCarpeta();
    await screen.findByRole("group", { name: "Crear repositorio" });
    expect(screen.getByText(/¿Crear un repositorio con un commit inicial vacío\?/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Cancelar" }));
    expect(screen.queryByRole("group", { name: "Crear repositorio" })).toBeNull();
    expect(api.projectInit).not.toHaveBeenCalled();
  });

  it("Crear llama a project_init con la ruta y abre", async () => {
    const nueva: Project = { path: "C:\\nueva", name: "nueva" };
    api.projectInit.mockResolvedValue(nueva);
    render(<Harness />);
    abrirCarpeta();
    fireEvent.click(await screen.findByRole("button", { name: "Crear" }));
    await screen.findByRole("button", { name: "nueva" });
    expect(api.projectInit).toHaveBeenCalledWith("C:\\nueva");
  });

  it("already_initialized abre directamente", async () => {
    const nueva: Project = { path: "C:\\nueva", name: "nueva" };
    api.projectInit.mockRejectedValue({ kind: "already_initialized" });
    api.projectOpen.mockRejectedValueOnce({ kind: "no_commits" });
    api.projectOpen.mockResolvedValueOnce(nueva);
    render(<Harness />);
    abrirCarpeta();
    fireEvent.click(await screen.findByRole("button", { name: "Crear" }));
    await screen.findByRole("button", { name: "nueva" });
    expect(api.projectOpen).toHaveBeenCalledTimes(2);
  });
});

describe("menú de la barra", () => {
  it("cambia de proyecto desde un reciente", async () => {
    api.projectOpen.mockResolvedValueOnce(A).mockResolvedValueOnce(B);
    render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: /a\s*C:\\proy\\a/ }));
    fireEvent.click(await screen.findByRole("button", { name: "a" }));
    fireEvent.click(screen.getByRole("button", { name: /b\s*C:\\proy\\b/ }));
    await screen.findByRole("button", { name: "b" });
    expect(api.projectOpen).toHaveBeenLastCalledWith(B.path);
    expect(screen.queryByRole("button", { name: "Abrir carpeta…" })).toBeNull();
  });

  it("'Abrir carpeta…' del menú usa el selector", async () => {
    api.projectOpen.mockResolvedValueOnce(A).mockResolvedValueOnce(B);
    api.projectPick.mockResolvedValue(B.path);
    render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: /a\s*C:\\proy\\a/ }));
    fireEvent.click(await screen.findByRole("button", { name: "a" }));
    fireEvent.click(screen.getByRole("button", { name: "Abrir carpeta…" }));
    await screen.findByRole("button", { name: "b" });
    expect(api.projectPick).toHaveBeenCalledTimes(1);
  });

  async function conMenuAbierto() {
    api.projectOpen.mockResolvedValueOnce(A);
    render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: /a\s*C:\\proy\\a/ }));
    const trigger = await screen.findByRole("button", { name: "a" });
    fireEvent.click(trigger);
    expect(screen.getByRole("button", { name: "Abrir carpeta…" })).toBeTruthy();
    return trigger;
  }

  it("Escape cierra el menú y devuelve el foco al botón", async () => {
    const trigger = await conMenuAbierto();
    fireEvent.keyDown(screen.getByRole("button", { name: "Abrir carpeta…" }), { key: "Escape" });
    expect(screen.queryByRole("button", { name: "Abrir carpeta…" })).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it("un clic afuera cierra el menú; uno adentro no", async () => {
    await conMenuAbierto();
    fireEvent.mouseDown(screen.getByRole("button", { name: "Abrir carpeta…" }));
    expect(screen.getByRole("button", { name: "Abrir carpeta…" })).toBeTruthy();
    fireEvent.mouseDown(document.body);
    expect(screen.queryByRole("button", { name: "Abrir carpeta…" })).toBeNull();
  });
});

describe("mismaRuta", () => {
  it("ignora mayúsculas, barra final, / y el prefijo extendido", async () => {
    const { mismaRuta } = await import("./projectsApi");
    expect(mismaRuta("C:\\Proy\\Demo\\", "c:/proy/demo")).toBe(true);
    expect(mismaRuta("\\\\?\\C:\\proy\\demo", "C:\\proy\\demo")).toBe(true);
    expect(mismaRuta(String.raw`C:\proy\demo`, String.raw`C:\proy\otro`)).toBe(false);
  });
});
