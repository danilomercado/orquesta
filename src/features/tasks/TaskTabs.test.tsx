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
  auditoria: null,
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
  /** jsdom no mide: se simulan las medidas de la fila y de la pestaña (su .tab-wrap). */
  function medir(fila: HTMLElement, cajas: { left: number; width: number }[], vista: number) {
    Object.defineProperty(fila, "offsetLeft", { configurable: true, value: 0 });
    Object.defineProperty(fila, "clientWidth", { configurable: true, value: vista });
    screen.getAllByRole("tab").forEach((t, i) => {
      Object.defineProperty(t.parentElement, "offsetLeft", { value: cajas[i].left });
      Object.defineProperty(t.parentElement, "offsetWidth", { value: cajas[i].width });
    });
  }
  const cajas = [
    { left: 0, width: 100 },
    { left: 104, width: 100 },
    { left: 208, width: 100 },
  ];

  it("desplaza solo la fila para mostrar la pestaña que queda fuera, a la derecha", () => {
    const tasks = [T(1), T(2), T(3)];
    const { rerender } = render(<TaskTabs tasks={tasks} seleccionada={1} onElegir={() => {}} />);
    const fila = screen.getByRole("tablist");
    medir(fila, cajas, 150);
    rerender(<TaskTabs tasks={tasks} seleccionada={3} onElegir={() => {}} />);
    expect(fila.scrollLeft).toBe(308 - 150);
  });

  it("vuelve hacia la izquierda si la pestaña queda antes de lo visible", () => {
    const tasks = [T(1), T(2), T(3)];
    const { rerender } = render(<TaskTabs tasks={tasks} seleccionada={1} onElegir={() => {}} />);
    const fila = screen.getByRole("tablist");
    medir(fila, cajas, 150);
    fila.scrollLeft = 200;
    rerender(<TaskTabs tasks={tasks} seleccionada={2} onElegir={() => {}} />);
    expect(fila.scrollLeft).toBe(104);
  });

  it("si la pestaña ya se ve, no mueve nada y no usa scrollIntoView", () => {
    const original = Element.prototype.scrollIntoView;
    const spy = vi.fn();
    Element.prototype.scrollIntoView = spy;
    try {
      const tasks = [T(1), T(2)];
      const { rerender } = render(<TaskTabs tasks={tasks} seleccionada={1} onElegir={() => {}} />);
      const fila = screen.getByRole("tablist");
      medir(fila, cajas, 400);
      rerender(<TaskTabs tasks={tasks} seleccionada={2} onElegir={() => {}} />);
      expect(fila.scrollLeft).toBe(0);
      expect(spy).not.toHaveBeenCalled();
    } finally {
      if (original) Element.prototype.scrollIntoView = original;
      else delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
    }
  });

  it("sin medidas (jsdom) no falla", () => {
    expect(() =>
      render(<TaskTabs tasks={[T(1)]} seleccionada={1} onElegir={() => {}} />),
    ).not.toThrow();
  });
});
