import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { ChangesList } from "./ChangesList";
import type { ChangedFile } from "./changesApi";

const f = (path: string, o: Partial<ChangedFile> = {}): ChangedFile => ({
  path,
  status: "modified",
  additions: 1,
  deletions: 2,
  binary: false,
  ...o,
});
const FILES = [
  f("src/a.ts"),
  f("b.md", { status: "added", additions: null }),
  f("c.png", { binary: true }),
];

type Props = Parameters<typeof ChangesList>[0];

function montar(sel: string | null = "src/a.ts", extra: Partial<Props> = {}) {
  const onElegir = vi.fn();
  const onRefrescar = vi.fn();
  render(
    <ChangesList
      files={FILES}
      seleccionado={sel}
      truncated={false}
      error={null}
      cargando={false}
      onElegir={onElegir}
      onRefrescar={onRefrescar}
      {...extra}
    />,
  );
  return { onElegir, onRefrescar };
}

afterEach(cleanup);

describe("ChangesList", () => {
  it("muestra estado, carpeta, nombre y conteos; el elegido va marcado", () => {
    montar();
    const op = screen.getAllByRole("option");
    expect(op).toHaveLength(3);
    expect(op[0].getAttribute("aria-selected")).toBe("true");
    expect(op[1].getAttribute("aria-selected")).toBe("false");
    expect(op[0].textContent).toContain("M");
    expect(op[0].textContent).toContain("src/");
    expect(op[0].textContent).toContain("+1");
    expect(op[0].textContent).toContain("−2");
    expect(op[1].textContent).not.toContain("+");
    expect(op[2].textContent).toContain("bin");
  });

  it("clic elige y Actualizar refresca", () => {
    const { onElegir, onRefrescar } = montar();
    fireEvent.click(screen.getAllByRole("option")[1]);
    expect(onElegir).toHaveBeenCalledWith("b.md");
    fireEvent.click(screen.getByRole("button", { name: "Actualizar" }));
    expect(onRefrescar).toHaveBeenCalled();
  });

  it("J baja y K sube, sin pasar de los extremos", () => {
    const { onElegir } = montar("b.md");
    fireEvent.keyDown(window, { key: "j" });
    expect(onElegir).toHaveBeenLastCalledWith("c.png");
    fireEvent.keyDown(window, { key: "K" });
    expect(onElegir).toHaveBeenLastCalledWith("src/a.ts");
    cleanup();
    const u = montar("src/a.ts");
    fireEvent.keyDown(window, { key: "k" });
    expect(u.onElegir).not.toHaveBeenCalled();
    cleanup();
    const d = montar("c.png");
    fireEvent.keyDown(window, { key: "j" });
    expect(d.onElegir).not.toHaveBeenCalled();
  });

  it("se ignoran en input, textarea y contenteditable, con Ctrl y con un diálogo abierto", () => {
    const { onElegir } = montar();
    const input = document.body.appendChild(document.createElement("input"));
    const area = document.body.appendChild(document.createElement("textarea"));
    const ed = document.body.appendChild(document.createElement("div"));
    ed.setAttribute("contenteditable", "true");
    for (const el of [input, area, ed]) fireEvent.keyDown(el, { key: "j" });
    fireEvent.keyDown(window, { key: "j", ctrlKey: true });
    fireEvent.keyDown(window, { key: "j", metaKey: true });
    const dlg = document.body.appendChild(document.createElement("div"));
    dlg.setAttribute("role", "dialog");
    fireEvent.keyDown(window, { key: "j" });
    expect(onElegir).not.toHaveBeenCalled();
    for (const el of [input, area, ed, dlg]) el.remove();
    fireEvent.keyDown(window, { key: "j" });
    expect(onElegir).toHaveBeenCalledTimes(1);
  });

  it("se ignoran dentro de Monaco (native-edit-context) y xterm", () => {
    const { onElegir } = montar();
    const monaco = document.body.appendChild(document.createElement("div"));
    monaco.className = "monaco-editor";
    const ctx = monaco.appendChild(document.createElement("div"));
    ctx.className = "native-edit-context";
    const xterm = document.body.appendChild(document.createElement("div"));
    xterm.className = "xterm";
    fireEvent.keyDown(ctx, { key: "j" });
    fireEvent.keyDown(xterm, { key: "j" });
    expect(onElegir).not.toHaveBeenCalled();
    monaco.remove();
    xterm.remove();
  });

  it("vacío, truncado, cargando y error", () => {
    montar(null, { files: [] });
    expect(screen.getByText("Sin cambios todavía.")).toBeTruthy();
    cleanup();
    montar(null, { truncated: true });
    expect(screen.getByText("Se muestran los primeros 2000 archivos.")).toBeTruthy();
    cleanup();
    montar(null, { files: null, cargando: true });
    expect(screen.getByText("Leyendo cambios…")).toBeTruthy();
    cleanup();
    montar(null, { files: null, error: "El worktree de la tarea todavía no existe o ya no está." });
    expect(screen.getByRole("alert").textContent).toMatch(/worktree/);
    expect(screen.queryByText("Sin cambios todavía.")).toBeNull();
  });
});

describe("ChangesList: marcas de decisión", () => {
  it("sin marcaDe no hay marcas", () => {
    montar();
    expect(screen.queryAllByRole("img")).toHaveLength(0);
  });

  it("cada archivo lleva su marca con texto para el lector de pantalla", () => {
    const marcas = { "src/a.ts": "aceptado", "b.md": "pendiente", "c.png": "sin_abrir" } as const;
    montar("src/a.ts", { marcaDe: (p) => marcas[p as keyof typeof marcas] });
    const de = (n: RegExp) => within(screen.getByRole("option", { name: n })).getByRole("img");
    expect(de(/a\.ts/).getAttribute("aria-label")).toBe("todo aceptado");
    expect(de(/a\.ts/).className).toContain("done");
    expect(de(/b\.md/).getAttribute("aria-label")).toBe("bloques por decidir");
    expect(de(/b\.md/).className).toContain("pend");
    expect(de(/c\.png/).getAttribute("aria-label")).toBe("sin abrir");
  });
});
