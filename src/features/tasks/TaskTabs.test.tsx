import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TaskTabs, tipoDePestana } from "./TaskTabs";
import type { Task } from "./useTasks";

const T = (key: number, parche: Partial<Task> = {}): Task => ({
  key,
  prompt: `tarea ${key}`,
  devId: "a",
  color: "#FF8A3D",
  slug: null,
  taskId: null,
  estado: "corriendo",
  decision: null,
  sinLimpiar: false,
  manual: 0,
  raizEn: null,
  ...parche,
});

afterEach(cleanup);

describe("TaskTabs", () => {
  it("sin tareas no dibuja nada", () => {
    const { container } = render(<TaskTabs tasks={[]} seleccionada={null} onElegir={() => {}} />);
    expect(container.firstChild).toBeNull();
  });

  it("una pestaña por tarea con la seleccionada marcada; clic elige", () => {
    const onElegir = vi.fn();
    render(<TaskTabs tasks={[T(1), T(2)]} seleccionada={2} onElegir={onElegir} />);
    const tabs = screen.getAllByRole("tab");
    expect(tabs.map((t) => t.getAttribute("aria-selected"))).toEqual(["false", "true"]);
    fireEvent.click(tabs[0]);
    expect(onElegir).toHaveBeenCalledWith(1);
  });

  it("con disabled las pestañas no eligen", () => {
    const onElegir = vi.fn();
    render(<TaskTabs tasks={[T(1), T(2)]} seleccionada={2} disabled onElegir={onElegir} />);
    for (const t of screen.getAllByRole("tab"))
      expect((t as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getAllByRole("tab")[0]);
    expect(onElegir).not.toHaveBeenCalled();
  });

  it("el ✕ solo sale en las no vivas, con onCerrar, y se apaga con disabled", () => {
    const onCerrar = vi.fn();
    const ts = [T(1), T(2, { estado: "terminada" }), T(3, { estado: "error" })];
    const { rerender } = render(
      <TaskTabs tasks={ts} seleccionada={1} onElegir={() => {}} onCerrar={onCerrar} />,
    );
    const cruces = screen.getAllByRole("button", { name: /Cerrar la pestaña/ });
    expect(cruces).toHaveLength(2);
    fireEvent.click(cruces[0]);
    expect(onCerrar).toHaveBeenCalledWith(2);
    rerender(<TaskTabs tasks={ts} seleccionada={1} onElegir={() => {}} />);
    expect(screen.queryAllByRole("button", { name: /Cerrar la pestaña/ })).toHaveLength(0);
    rerender(
      <TaskTabs tasks={ts} seleccionada={1} disabled onElegir={() => {}} onCerrar={onCerrar} />,
    );
    for (const x of screen.getAllByRole("button", { name: /Cerrar la pestaña/ })) {
      expect((x as HTMLButtonElement).disabled).toBe(true);
    }
  });

  it("el punto sale del estado en vivo o, si no hay, del de la tarea", () => {
    render(
      <TaskTabs
        tasks={[T(1), T(2), T(3, { estado: "terminada" }), T(4, { estado: "error" })]}
        seleccionada={1}
        estados={{ 1: "permiso" }}
        onElegir={() => {}}
      />,
    );
    const clases = screen
      .getAllByRole("tab")
      .map((t) => t.querySelector(".dot")?.className.replace("dot ", ""));
    expect(clases).toEqual(["permiso", "esperando", "terminada", "atencion"]);
    expect(tipoDePestana(T(5), "trabajando")).toBe("trabajando");
    expect(tipoDePestana(T(5, { estado: "terminada" }), "trabajando")).toBe("terminada");
  });

  it("pinta el color del agente solo si es un hex válido", () => {
    render(
      <TaskTabs
        tasks={[T(1), T(2, { color: "red; background: url(x)" })]}
        seleccionada={1}
        onElegir={() => {}}
      />,
    );
    const [a, b] = screen.getAllByRole("tab");
    expect(a.style.getPropertyValue("--c")).toBe("#FF8A3D");
    expect(b.style.getPropertyValue("--c")).toBe("");
  });
});

describe("TaskTabs: scroll a la vista", () => {
  it("lleva la pestaña seleccionada a la vista al cambiar la selección", () => {
    const spy = vi.fn();
    Element.prototype.scrollIntoView = spy;
    const tasks = [T(1), T(2)];
    const { rerender } = render(<TaskTabs tasks={tasks} seleccionada={1} onElegir={() => {}} />);
    rerender(<TaskTabs tasks={tasks} seleccionada={2} onElegir={() => {}} />);
    expect(spy).toHaveBeenLastCalledWith({ block: "nearest", inline: "nearest" });
    expect(spy.mock.contexts[spy.mock.contexts.length - 1]).toBe(screen.getAllByRole("tab")[1]);
    // @ts-expect-error restaurar el entorno sin la API (jsdom)
    delete Element.prototype.scrollIntoView;
  });

  it("sin scrollIntoView (jsdom) no falla", () => {
    expect(() =>
      render(<TaskTabs tasks={[T(1)]} seleccionada={1} onElegir={() => {}} />),
    ).not.toThrow();
  });
});
