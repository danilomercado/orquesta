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

describe("NewTaskDialog: agentes ocupados", () => {
  const conOcupados = (ocupados: string[], inicial?: { prompt: string; devId: string }) =>
    render(
      <NewTaskDialog
        path="C:/proy"
        devs={DEVS}
        ocupados={new Set(ocupados)}
        inicial={inicial}
        onArrancar={onArrancar}
        onCancelar={onCancelar}
      />,
    );

  it("el ocupado queda deshabilitado y se elige el primero libre", () => {
    conOcupados(["a1"]);
    expect((screen.getByRole("radio", { name: /Sonnet/ }) as HTMLInputElement).disabled).toBe(true);
    expect((screen.getByRole("radio", { name: /Opus dev/ }) as HTMLInputElement).checked).toBe(
      true,
    );
    escribir("hacé algo");
    fireEvent.click(arrancar());
    expect(onArrancar).toHaveBeenCalledWith("hacé algo", "a3");
  });

  it("la etiqueta ocupado va antes del modelo, que queda último a la derecha", () => {
    conOcupados(["a1"]);
    const fila = screen.getByRole("radio", { name: /Sonnet/ }).closest("label")!;
    const spans = Array.from(fila.querySelectorAll("span")).map((e) => e.className);
    expect(spans.slice(-2)).toEqual(["busy", "mdl"]);
  });

  it("si el agente del borrador está ocupado no se usa", () => {
    conOcupados(["a1"], { prompt: "x", devId: "a1" });
    expect((screen.getByRole("radio", { name: /Opus dev/ }) as HTMLInputElement).checked).toBe(
      true,
    );
  });

  it("con todos ocupados no se puede arrancar", () => {
    conOcupados(["a1", "a3"]);
    escribir("hacé algo");
    expect(arrancar().disabled).toBe(true);
  });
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

  it("A → B → A: la primera respuesta de A, tardía, no pisa a la segunda", async () => {
    const pend: { texto: string; res: (r: { slug: string }) => void }[] = [];
    api.taskPreview.mockImplementation(
      (_p, t) => new Promise((res) => pend.push({ texto: t, res })),
    );
    montar();
    escribir("aaa");
    await pasar(300);
    escribir("bbb");
    await pasar(300);
    escribir("aaa");
    await pasar(300);
    expect(pend.map((p) => p.texto)).toEqual(["aaa", "bbb", "aaa"]);
    await act(async () => pend[2].res({ slug: "segunda-a" }));
    await act(async () => pend[0].res({ slug: "primera-a" }));
    expect(screen.getByText(".claude/worktrees/segunda-a")).toBeTruthy();
    expect(screen.queryByText(".claude/worktrees/primera-a")).toBeNull();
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

describe("NewTaskDialog: lo que Rust rechazaría", () => {
  it("un prompt que es solo U+0085 (espacio para Rust, no para JS) no se puede arrancar", () => {
    montar();
    escribir("\u0085");
    expect(arrancar().disabled).toBe(true);
    escribir("\u0085 hola \u0085");
    expect(arrancar().disabled).toBe(false);
    fireEvent.click(arrancar());
    expect(onArrancar).toHaveBeenCalledWith("hola", "a1");
  });

  it("con NUL avisa con el mensaje fijo y deshabilita Arrancar", () => {
    montar();
    escribir("hola\0chau");
    expect(arrancar().disabled).toBe(true);
    expect(screen.getByRole("alert").textContent).toBe(
      "El prompt no puede tener caracteres nulos.",
    );
  });

  it("con caracteres de etiqueta U+E0000..E007F avisa y deshabilita; el ZWJ de un emoji pasa", () => {
    montar();
    escribir("hola\u{E0041}");
    expect(arrancar().disabled).toBe(true);
    expect(screen.getByRole("alert").textContent).toContain("invisibles");
    escribir("👨\u200D👩");
    expect(arrancar().disabled).toBe(false);
  });

  it("si la vista previa devuelve kind prompt, explica el motivo con texto fijo", async () => {
    api.taskPreview.mockRejectedValue({ kind: "prompt", reason: "hidden", message: "crudo" });
    montar();
    escribir("algo");
    await pasar(300);
    expect(screen.getByRole("alert").textContent).toContain("invisibles");
    expect(screen.queryByText("crudo")).toBeNull();
  });

  it("precarga el prompt y el agente de una tarea que no pudo arrancar", () => {
    render(
      <NewTaskDialog
        path="C:/proy"
        devs={DEVS}
        inicial={{ prompt: "lo de antes", devId: "a3" }}
        onArrancar={onArrancar}
        onCancelar={onCancelar}
      />,
    );
    expect(prompt().value).toBe("lo de antes");
    expect((screen.getByRole("radio", { name: /Opus dev/ }) as HTMLInputElement).checked).toBe(
      true,
    );
  });

  it("un agente inicial que ya no existe cae al primero", () => {
    render(
      <NewTaskDialog
        path="C:/proy"
        devs={DEVS}
        inicial={{ prompt: "x", devId: "fantasma" }}
        onArrancar={onArrancar}
        onCancelar={onCancelar}
      />,
    );
    expect((screen.getByRole("radio", { name: /Sonnet/ }) as HTMLInputElement).checked).toBe(true);
  });

  it("el mousedown en el fondo no deja que el foco se vaya al body", () => {
    const { container } = montar();
    const ev = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    container.querySelector(".dlg-back")!.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(screen.getByRole("dialog"));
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
