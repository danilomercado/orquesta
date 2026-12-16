import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const h = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => h.invoke(...a) }));

import { DecisionBar } from "./DecisionBar";

const TODOS = ["Rechazar archivo", "Descartar worktree", "Aplicar a la rama actual"];

function montar(archivo: string | null = "src/a.ts", slug: string | null = "tarea") {
  const onHecho = vi.fn();
  const r = render(<DecisionBar path="C:/p" slug={slug} archivo={archivo} onHecho={onHecho} />);
  return { onHecho, ...r };
}
const boton = (n: string) => screen.getByRole("button", { name: n });
const apagado = (n: string) => boton(n).hasAttribute("disabled");
const delDialogo = (n: string) =>
  [...screen.getByRole("dialog").querySelectorAll("button")].find((x) => x.textContent === n)!;
const confirmar = (n: string) => fireEvent.click(delDialogo(n));

/** Una promesa que se resuelve a mano: la acción queda "corriendo". */
function pendiente<T>() {
  let ok!: (v: T) => void;
  const p = new Promise<T>((a) => {
    ok = a;
  });
  return { p, ok };
}

beforeEach(() => h.invoke.mockReset());
afterEach(cleanup);

describe("DecisionBar", () => {
  it("sin tarea todo está deshabilitado", () => {
    montar("a.ts", null);
    for (const n of TODOS) expect(apagado(n), n).toBe(true);
  });

  it("sin archivo seleccionado no se puede rechazar", () => {
    montar(null);
    expect(apagado("Rechazar archivo")).toBe(true);
    expect(apagado("Aplicar a la rama actual")).toBe(false);
  });

  it("cada acción pide confirmación y Cancelar no llama a ningún comando", () => {
    montar();
    for (const n of TODOS) {
      fireEvent.click(boton(n));
      expect(screen.getByRole("dialog")).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: "Cancelar" }));
      expect(screen.queryByRole("dialog")).toBeNull();
    }
    expect(h.invoke).not.toHaveBeenCalled();
  });

  it("Escape también cancela", () => {
    montar();
    fireEvent.click(boton("Descartar worktree"));
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(h.invoke).not.toHaveBeenCalled();
  });

  it("los diálogos explican qué va a pasar", () => {
    montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    expect(screen.getByRole("dialog").textContent).toMatch(/merge.*borran el worktree y la rama/);
    fireEvent.click(screen.getByRole("button", { name: "Cancelar" }));
    fireEvent.click(boton("Descartar worktree"));
    expect(screen.getByRole("dialog").textContent).toMatch(/No hay vuelta atrás/);
    fireEvent.click(screen.getByRole("button", { name: "Cancelar" }));
    fireEvent.click(boton("Rechazar archivo"));
    expect(screen.getByRole("dialog").textContent).toContain("src/a.ts");
  });

  it("rechazar: manda el archivo tal cual, avisa y refresca", async () => {
    h.invoke.mockResolvedValueOnce(null);
    const { onHecho } = montar();
    fireEvent.click(boton("Rechazar archivo"));
    confirmar("Rechazar archivo");
    await screen.findByText("Archivo rechazado: src/a.ts.");
    expect(h.invoke).toHaveBeenCalledWith("changes_reject", {
      path: "C:/p",
      slug: "tarea",
      file: "src/a.ts",
    });
    expect(onHecho).toHaveBeenCalledTimes(1);
    expect(apagado("Aplicar a la rama actual")).toBe(false);
  });

  it("aplicar con limpieza: avisa y deja todo cerrado", async () => {
    h.invoke.mockResolvedValueOnce({ cleaned: true });
    const { onHecho } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    await screen.findByText(/Tarea aplicada a la rama actual/);
    expect(h.invoke).toHaveBeenCalledWith("changes_apply", { path: "C:/p", slug: "tarea" });
    expect(onHecho).toHaveBeenCalledTimes(1);
    for (const n of TODOS) expect(apagado(n), n).toBe(true);
  });

  it("cleaned:false avisa que el merge se hizo y deja solo Descartar", async () => {
    h.invoke.mockResolvedValueOnce({ cleaned: false });
    montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    const aviso = await screen.findByRole("status");
    expect(aviso.textContent).toMatch(/El merge se hizo.*descartarla después/);
    expect(apagado("Descartar worktree")).toBe(false);
    expect(apagado("Aplicar a la rama actual")).toBe(true);
    expect(apagado("Rechazar archivo")).toBe(true);
    h.invoke.mockResolvedValueOnce(null);
    fireEvent.click(boton("Descartar worktree"));
    confirmar("Descartar");
    await screen.findByText(/Tarea descartada/);
    expect(h.invoke).toHaveBeenLastCalledWith("changes_discard", { path: "C:/p", slug: "tarea" });
  });

  it("descartar: llama al comando y cierra la barra", async () => {
    h.invoke.mockResolvedValueOnce(null);
    montar();
    fireEvent.click(boton("Descartar worktree"));
    confirmar("Descartar");
    await screen.findByText(/Tarea descartada/);
    expect(apagado("Descartar worktree")).toBe(true);
  });

  it("respuesta mal formada de apply: error genérico, no se da por aplicada", async () => {
    h.invoke.mockResolvedValueOnce({ cleaned: "si" });
    const { onHecho } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    const alerta = await screen.findByRole("alert");
    expect(alerta.textContent).toBe("No se pudo aplicar la tarea.");
    expect(onHecho).toHaveBeenCalledTimes(1);
    expect(apagado("Aplicar a la rama actual")).toBe(false);
  });

  it("un error de Rust se muestra con su mensaje y la barra sigue usable", async () => {
    h.invoke.mockRejectedValueOnce({ kind: "git_programs", keys: ["filter.lfs.clean"] });
    const { onHecho } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    const alerta = await screen.findByRole("alert");
    expect(alerta.textContent).toContain("(filter.lfs.clean)");
    expect(onHecho).toHaveBeenCalledTimes(1);
    expect(apagado("Descartar worktree")).toBe(false);
  });

  it.each([
    ["busy", /sigue corriendo/],
    ["conflict", /como estaba/],
    ["root_dirty_after_error", /Revisala con git/],
  ])("error %s", async (kind, re) => {
    h.invoke.mockRejectedValueOnce({ kind });
    montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    expect((await screen.findByRole("alert")).textContent).toMatch(re);
  });

  it("mientras corre, todo queda deshabilitado y un doble clic lanza una sola acción", async () => {
    const d = pendiente<{ cleaned: boolean }>();
    h.invoke.mockReturnValueOnce(d.p);
    const { onHecho } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    const ok = delDialogo("Aplicar");
    fireEvent.click(ok);
    fireEvent.click(ok); // segundo clic antes de que React vuelva a renderizar
    expect(h.invoke).toHaveBeenCalledTimes(1);
    for (const n of TODOS) expect(apagado(n), n).toBe(true);
    expect(onHecho).not.toHaveBeenCalled();
    d.ok({ cleaned: true });
    await screen.findByText(/Tarea aplicada/);
    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(onHecho).toHaveBeenCalledTimes(1);
  });

  it("el archivo se fija al abrir el diálogo, aunque la selección cambie", async () => {
    h.invoke.mockResolvedValueOnce(null);
    const onHecho = vi.fn();
    const { rerender } = render(
      <DecisionBar path="C:/p" slug="t" archivo="uno.ts" onHecho={onHecho} />,
    );
    fireEvent.click(boton("Rechazar archivo"));
    rerender(<DecisionBar path="C:/p" slug="t" archivo="dos.ts" onHecho={onHecho} />);
    confirmar("Rechazar archivo");
    await waitFor(() => expect(h.invoke).toHaveBeenCalled());
    expect(h.invoke).toHaveBeenCalledWith("changes_reject", {
      path: "C:/p",
      slug: "t",
      file: "uno.ts",
    });
  });
});
