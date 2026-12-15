import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { ConfirmSwitchDialog, NewTaskDialog } from "./NewTaskDialog";
import type { TeamMember } from "../team/teamApi";

const api = vi.hoisted(() => ({
  taskPreview: vi.fn<(p: string, t: string) => Promise<{ slug: string }>>(),
}));
vi.mock("./tasksApi", async (orig) => ({
  ...(await orig<typeof import("./tasksApi")>()),
  ...api,
}));

const dev = (id: string, name: string, extra: Partial<TeamMember> = {}): TeamMember => ({
  id,
  name,
  model: "sonnet",
  kind: "desarrolla",
  role: "",
  color: "#FF8A3D",
  ...extra,
});
const DEVS = [dev("a1", "Sonnet"), dev("a3", "Opus dev", { model: "opus", color: "#5B7CFF" })];

const onArrancar = vi.fn();
const onCancelar = vi.fn();

function montar(devs = DEVS) {
  return render(
    <NewTaskDialog path="C:/proy" devs={devs} onArrancar={onArrancar} onCancelar={onCancelar} />,
  );
}
const prompt = () => screen.getByLabelText("Qué tiene que hacer") as HTMLTextAreaElement;
const escribir = (v: string) => fireEvent.change(prompt(), { target: { value: v } });
const arrancar = () => screen.getByRole("button", { name: "Arrancar" }) as HTMLButtonElement;
const pasar = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

beforeEach(() => {
  vi.useFakeTimers();
  vi.clearAllMocks();
  api.taskPreview.mockResolvedValue({ slug: "arreglar-login" });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("NewTaskDialog: Arrancar", () => {
  it("está deshabilitado sin prompt o con solo espacios", () => {
    montar();
    expect(arrancar().disabled).toBe(true);
    escribir("   \n ");
    expect(arrancar().disabled).toBe(true);
  });

  it("se habilita con prompt y el primero de los que desarrollan viene elegido", () => {
    montar();
    escribir("hacé algo");
    expect(arrancar().disabled).toBe(false);
    expect((screen.getByRole("radio", { name: /Sonnet/ }) as HTMLInputElement).checked).toBe(true);
  });

  it("con 8001 caracteres se deshabilita y avisa el largo", () => {
    montar();
    escribir("x".repeat(8001));
    expect(arrancar().disabled).toBe(true);
    expect(screen.getByRole("alert").textContent).toContain("8000");
    expect(screen.getByRole("alert").textContent).toContain("8001");
  });

  it("8000 caracteres Unicode con emoji son válidos (se cuenta como Rust)", () => {
    montar();
    escribir("😀".repeat(8000));
    expect(arrancar().disabled).toBe(false);
    escribir("😀".repeat(8001));
    expect(arrancar().disabled).toBe(true);
  });

  it("sin desarrollador elegido (lista vacía) no arranca", () => {
    montar([]);
    escribir("algo");
    expect(arrancar().disabled).toBe(true);
    fireEvent.keyDown(prompt(), { key: "Enter", ctrlKey: true });
    expect(onArrancar).not.toHaveBeenCalled();
  });

  it("manda el prompt recortado y el desarrollador elegido", () => {
    montar();
    escribir("  arreglá el login \n");
    fireEvent.click(screen.getByRole("radio", { name: /Opus dev/ }));
    fireEvent.click(arrancar());
    expect(onArrancar).toHaveBeenCalledWith("arreglá el login", "a3");
  });

  it("Ctrl+Enter arranca; Enter solo no", () => {
    montar();
    escribir("hacé algo");
    fireEvent.keyDown(prompt(), { key: "Enter" });
    expect(onArrancar).not.toHaveBeenCalled();
    fireEvent.keyDown(prompt(), { key: "Enter", ctrlKey: true });
    expect(onArrancar).toHaveBeenCalledWith("hacé algo", "a1");
  });

  it("Ctrl+Enter con prompt vacío no arranca", () => {
    montar();
    fireEvent.keyDown(prompt(), { key: "Enter", ctrlKey: true });
    expect(onArrancar).not.toHaveBeenCalled();
  });
});

describe("NewTaskDialog: vista previa", () => {
  it("espera 300 ms sin teclear y muestra el worktree", async () => {
    montar();
    escribir("arreglar login");
    await pasar(299);
    expect(api.taskPreview).not.toHaveBeenCalled();
    await pasar(1);
    expect(api.taskPreview).toHaveBeenCalledWith("C:/proy", "arreglar login");
    expect(screen.getByText(".claude/worktrees/arreglar-login")).toBeTruthy();
  });

  it("cada tecla reinicia la espera: una sola llamada con el último texto", async () => {
    montar();
    escribir("a");
    await pasar(200);
    escribir("ab");
    await pasar(200);
    expect(api.taskPreview).not.toHaveBeenCalled();
    await pasar(100);
    expect(api.taskPreview).toHaveBeenCalledTimes(1);
    expect(api.taskPreview).toHaveBeenCalledWith("C:/proy", "ab");
  });

  it("descarta la respuesta vieja que llega después de la nueva", async () => {
    const resolvers: Record<string, (r: { slug: string }) => void> = {};
    api.taskPreview.mockImplementation((_p, t) => new Promise((res) => (resolvers[t] = res)));
    montar();
    escribir("uno");
    await pasar(300);
    escribir("dos");
    await pasar(300);
    await act(async () => resolvers["dos"]({ slug: "slug-dos" }));
    await act(async () => resolvers["uno"]({ slug: "slug-uno" }));
    expect(screen.getByText(".claude/worktrees/slug-dos")).toBeTruthy();
    expect(screen.queryByText(".claude/worktrees/slug-uno")).toBeNull();
  });

  it("no muestra una vista previa que ya no corresponde al texto", async () => {
    montar();
    escribir("uno");
    await pasar(300);
    expect(screen.getByText(".claude/worktrees/arreglar-login")).toBeTruthy();
    escribir("uno dos");
    expect(screen.queryByText(/\.claude\/worktrees/)).toBeNull();
  });

  it("prompt vacío o demasiado largo: no se llama", async () => {
    montar();
    escribir("   ");
    await pasar(500);
    escribir("x".repeat(8001));
    await pasar(500);
    expect(api.taskPreview).not.toHaveBeenCalled();
  });

  it("si la vista previa falla no se muestra nada y Arrancar sigue habilitado", async () => {
    api.taskPreview.mockRejectedValue({ kind: "slug" });
    montar();
    escribir("algo");
    await pasar(300);
    expect(screen.queryByText(/\.claude\/worktrees/)).toBeNull();
    expect(arrancar().disabled).toBe(false);
  });
});

describe("NewTaskDialog: teclado y foco", () => {
  it("el foco empieza en el prompt, Escape cancela y el foco vuelve a quien abrió", () => {
    const boton = document.createElement("button");
    document.body.append(boton);
    boton.focus();
    const { unmount } = montar();
    expect(document.activeElement).toBe(prompt());
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onCancelar).toHaveBeenCalled();
    unmount();
    expect(document.activeElement).toBe(boton);
    boton.remove();
  });

  it("Tab desde el último botón vuelve al prompt y Shift+Tab desde el prompt va al último", () => {
    montar();
    escribir("algo");
    arrancar().focus();
    fireEvent.keyDown(document, { key: "Tab" });
    expect(document.activeElement).toBe(prompt());
    fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(arrancar());
  });
});

describe("ConfirmSwitchDialog", () => {
  it("muestra el aviso, enfoca Cancelar y los botones llaman a lo suyo", () => {
    const confirmar = vi.fn();
    render(<ConfirmSwitchDialog onCancelar={onCancelar} onConfirmar={confirmar} />);
    expect(
      screen.getByText("Hay una tarea corriendo. Cambiar de proyecto la cierra."),
    ).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Cancelar" }));
    fireEvent.click(screen.getByRole("button", { name: "Cerrar y cambiar" }));
    expect(confirmar).toHaveBeenCalled();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onCancelar).toHaveBeenCalled();
  });
});
