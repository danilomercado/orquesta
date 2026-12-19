import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const h = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => h.invoke(...a) }));

import { DecisionBar } from "./DecisionBar";
import { readFileSync } from "node:fs";

const TODOS = ["Rechazar archivo", "Descartar worktree", "Aplicar a la rama actual"];

type Props = Parameters<typeof DecisionBar>[0];
const props = (o: Partial<Props> = {}): Props => ({
  path: "C:/p",
  slug: "tarea",
  archivo: "src/a.ts",
  rama: "main",
  onHecho: vi.fn(),
  onEnCurso: vi.fn(),
  onFin: vi.fn(),
  ...o,
});

function montar(archivo: string | null = "src/a.ts", slug: string | null = "tarea") {
  const p = props({ archivo, slug });
  const r = render(<DecisionBar {...p} />);
  return {
    onHecho: p.onHecho as Mock,
    onEnCurso: p.onEnCurso as Mock,
    onFin: p.onFin as Mock,
    ...r,
  };
}
const boton = (n: string) => screen.getByRole("button", { name: n });
const apagado = (n: string) => boton(n).hasAttribute("disabled");
const delDialogo = (n: string) =>
  [...screen.getByRole("dialog").querySelectorAll("button")].find((x) => x.textContent === n)!;
const confirmar = (n: string) => fireEvent.click(delDialogo(n));
/** El aviso: región viva siempre montada. */
const aviso = () => screen.getByRole("status");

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

  describe("solicitudRechazo (la tarjeta de un archivo de un solo bloque)", () => {
    it("al subir la cuenta abre el diálogo de Rechazar archivo, y no al montarse", () => {
      const { rerender } = render(<DecisionBar {...props({ solicitudRechazo: 3 })} />);
      expect(screen.queryByRole("dialog")).toBeNull();
      rerender(<DecisionBar {...props({ solicitudRechazo: 4 })} />);
      expect(screen.getByRole("dialog").textContent).toMatch(/Rechazar archivo/);
      expect(h.invoke).not.toHaveBeenCalled();
      // Cancelar y volver a renderizar con la misma cuenta no lo reabre.
      fireEvent.click(screen.getByRole("button", { name: "Cancelar" }));
      rerender(<DecisionBar {...props({ solicitudRechazo: 4 })} />);
      expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("con la tarea viva, sin archivo o auditando no abre nada", () => {
      for (const o of [{ tareaViva: true }, { archivo: null }, { auditando: true }]) {
        const { rerender, unmount } = render(
          <DecisionBar {...props({ ...o, solicitudRechazo: 0 })} />,
        );
        rerender(<DecisionBar {...props({ ...o, solicitudRechazo: 1 })} />);
        expect(screen.queryByRole("dialog")).toBeNull();
        unmount();
      }
    });
  });

  describe("puedeAplicar y otraAccion", () => {
    it("sin todo decidido (puedeAplicar false) solo Aplicar espera", () => {
      render(<DecisionBar {...props({ puedeAplicar: false })} />);
      expect(apagado("Aplicar a la rama actual")).toBe(true);
      expect(apagado("Descartar worktree")).toBe(false);
      expect(apagado("Rechazar archivo")).toBe(false);
    });

    it("con otra acción de la pantalla corriendo, las tres esperan", () => {
      render(<DecisionBar {...props({ otraAccion: true })} />);
      for (const n of TODOS) expect(apagado(n), n).toBe(true);
    });
  });

  it("sin archivo seleccionado no se puede rechazar", () => {
    montar(null);
    expect(apagado("Rechazar archivo")).toBe(true);
    expect(apagado("Aplicar a la rama actual")).toBe(false);
  });

  it("la región viva está siempre montada, aunque vacía", () => {
    montar();
    expect(aviso().textContent).toBe("");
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

  it("aplicar con limpieza: avisa, deja todo cerrado y lo informa con onFin", async () => {
    h.invoke.mockResolvedValueOnce({ cleaned: true });
    const { onHecho, onFin } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    await screen.findByText(/Tarea aplicada a la rama actual/);
    expect(h.invoke).toHaveBeenCalledWith("changes_apply", {
      path: "C:/p",
      slug: "tarea",
      branch: "main",
    });
    expect(onHecho).toHaveBeenCalledTimes(1);
    expect(onFin).toHaveBeenCalledWith("aplicada");
    for (const n of TODOS) expect(apagado(n), n).toBe(true);
  });

  it("cleaned:false avisa que el merge se hizo, no da la tarea por terminada y deja solo Descartar", async () => {
    h.invoke.mockResolvedValueOnce({ cleaned: false });
    const { onFin } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    await waitFor(() => expect(aviso().textContent).toMatch(/El merge se hizo/));
    expect(aviso().textContent).toMatch(/descartarla después/);
    expect(onFin).not.toHaveBeenCalled();
    expect(apagado("Descartar worktree")).toBe(false);
    expect(apagado("Aplicar a la rama actual")).toBe(true);
    expect(apagado("Rechazar archivo")).toBe(true);
    h.invoke.mockResolvedValueOnce(null);
    fireEvent.click(boton("Descartar worktree"));
    confirmar("Descartar");
    await screen.findByText(/Tarea aplicada. Se borraron el worktree y la rama que habían quedado/);
    expect(onFin).toHaveBeenCalledWith("aplicada");
    expect(h.invoke).toHaveBeenLastCalledWith("changes_discard", { path: "C:/p", slug: "tarea" });
  });

  it("al volver con el merge hecho y sin limpiar, una nota fija explica por qué solo queda Descartar", () => {
    const p = props({ inicial: { sinLimpiar: true } as Props["inicial"] });
    render(<DecisionBar {...p} />);
    expect(screen.getByText(/El merge se hizo; falta limpiar/)).toBeTruthy();
    expect(apagado("Descartar worktree")).toBe(false);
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
    const { onHecho, onFin } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    await waitFor(() => expect(aviso().textContent).toBe("No se pudo aplicar la tarea."));
    expect(onHecho).toHaveBeenCalledTimes(1);
    expect(onFin).not.toHaveBeenCalled();
    expect(apagado("Aplicar a la rama actual")).toBe(false);
  });

  it("un error de Rust se muestra con su mensaje y la barra sigue usable", async () => {
    h.invoke.mockRejectedValueOnce({ kind: "git_programs", keys: ["filter.lfs.clean"] });
    const { onHecho } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    await waitFor(() => expect(aviso().textContent).toContain("(filter.lfs.clean)"));
    expect(aviso().getAttribute("aria-live")).toBe("assertive");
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
    await waitFor(() => expect(aviso().textContent).toMatch(re));
  });

  it("mientras corre, todo queda deshabilitado y dos confirmaciones juntas lanzan una sola acción", async () => {
    const d = pendiente<{ cleaned: boolean }>();
    h.invoke.mockReturnValueOnce(d.p);
    const { onHecho, onEnCurso } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    const ok = delDialogo("Aplicar");
    // Los dos clics en el mismo `act`: React no vuelve a renderizar entre medio, así que
    // solo la ref `corriendo` (no el estado `ocupado`) puede frenar la segunda.
    act(() => {
      fireEvent.click(ok);
      fireEvent.click(ok);
    });
    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(onEnCurso).toHaveBeenCalledTimes(1);
    expect(onEnCurso).toHaveBeenCalledWith(true);
    for (const n of TODOS) expect(apagado(n), n).toBe(true);
    expect(onHecho).not.toHaveBeenCalled();
    d.ok({ cleaned: true });
    await screen.findByText(/Tarea aplicada/);
    expect(h.invoke).toHaveBeenCalledTimes(1);
    expect(onHecho).toHaveBeenCalledTimes(1);
    expect(onEnCurso).toHaveBeenLastCalledWith(false);
  });

  it("el archivo se fija al abrir el diálogo, aunque la selección cambie", async () => {
    h.invoke.mockResolvedValueOnce(null);
    const base = props({ slug: "t", archivo: "uno.ts" });
    const { rerender } = render(<DecisionBar {...base} />);
    fireEvent.click(boton("Rechazar archivo"));
    rerender(<DecisionBar {...base} archivo="dos.ts" />);
    confirmar("Rechazar archivo");
    await waitFor(() => expect(h.invoke).toHaveBeenCalled());
    expect(h.invoke).toHaveBeenCalledWith("changes_reject", {
      path: "C:/p",
      slug: "t",
      file: "uno.ts",
    });
  });

  it("con la tarea viva los tres botones están apagados y se ve el motivo", () => {
    render(<DecisionBar {...props({ tareaViva: true })} />);
    for (const n of TODOS) expect(apagado(n), n).toBe(true);
    expect(screen.getByText(/La tarea sigue corriendo/)).toBeTruthy();
  });

  it("root_dirty_after_error: aviso fuerte y solo queda Descartar hasta un Actualizar manual", async () => {
    h.invoke.mockRejectedValueOnce({ kind: "root_dirty_after_error" });
    const p = props();
    const { rerender } = render(<DecisionBar {...p} refrescoManual={3} />);
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    await waitFor(() => expect(aviso().className).toMatch(/fuerte/));
    expect(apagado("Aplicar a la rama actual")).toBe(true);
    expect(apagado("Rechazar archivo")).toBe(true);
    expect(apagado("Descartar worktree")).toBe(false);
    rerender(<DecisionBar {...p} refrescoManual={4} />);
    expect(apagado("Aplicar a la rama actual")).toBe(false);
    expect(apagado("Rechazar archivo")).toBe(false);
  });

  it("un error común no usa el estilo fuerte ni bloquea Aplicar", async () => {
    h.invoke.mockRejectedValueOnce({ kind: "conflict" });
    montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    await waitFor(() => expect(aviso().className).toMatch(/error/));
    expect(aviso().className).not.toMatch(/fuerte/);
    expect(apagado("Aplicar a la rama actual")).toBe(false);
  });
});

describe("DecisionBar: foco", () => {
  it.each(TODOS)("al abrir el diálogo de %s el foco está en Cancelar", (n) => {
    montar();
    fireEvent.click(boton(n));
    // jsdom no convierte Enter en clic: lo que protege es que el foco empiece en Cancelar.
    expect(document.activeElement).toBe(delDialogo("Cancelar"));
    expect(h.invoke).not.toHaveBeenCalled();
  });

  it("Tab queda dentro del diálogo y al cancelar el foco vuelve al botón que lo abrió", () => {
    montar();
    const abre = boton("Descartar worktree");
    abre.focus();
    fireEvent.click(abre);
    delDialogo("Descartar").focus(); // el último botón del diálogo
    fireEvent.keyDown(document.activeElement!, { key: "Tab" });
    expect(document.activeElement).toBe(delDialogo("Cancelar"));
    fireEvent.keyDown(document.activeElement!, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(delDialogo("Descartar"));
    fireEvent.click(delDialogo("Cancelar"));
    expect(document.activeElement).toBe(abre);
  });

  it("tras confirmar el foco queda en la zona de la barra, no en un botón deshabilitado", async () => {
    const d = pendiente<{ cleaned: boolean }>();
    h.invoke.mockReturnValueOnce(d.p);
    const { container } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    expect(document.activeElement).toBe(container.querySelector(".decide"));
    d.ok({ cleaned: true });
    await screen.findByText(/Tarea aplicada/);
    expect(document.activeElement).toBe(container.querySelector(".decide"));
  });
});

describe("DecisionBar: cambio de tarea con una acción pendiente", () => {
  it("avisa que terminó aunque la barra ya no esté montada, sin romper", async () => {
    const d = pendiente<{ cleaned: boolean }>();
    h.invoke.mockReturnValueOnce(d.p);
    const { onEnCurso, onHecho, unmount } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    expect(onEnCurso).toHaveBeenLastCalledWith(true);
    unmount(); // por ejemplo, un cambio de `key`
    await act(async () => d.ok({ cleaned: true }));
    expect(onEnCurso).toHaveBeenLastCalledWith(false);
    expect(onHecho).toHaveBeenCalledTimes(1);
  });
});

describe("DecisionBar: rama destino", () => {
  it("el diálogo dice a qué rama se aplica y manda la rama tal cual, no la limpiada", async () => {
    const cruda = "feat/a\u202eb"; // el diálogo la muestra limpia (con ?), Rust la recibe cruda
    h.invoke.mockResolvedValueOnce({ cleaned: true });
    render(<DecisionBar {...props({ rama: cruda })} />);
    fireEvent.click(boton("Aplicar a la rama actual"));
    const titulo = screen.getByRole("dialog").querySelector("h3")!.textContent;
    expect(titulo).toBe("¿Aplicar la tarea a feat/a?b?");
    confirmar("Aplicar");
    await screen.findByText(/Tarea aplicada/);
    expect(h.invoke).toHaveBeenCalledWith("changes_apply", {
      path: "C:/p",
      slug: "tarea",
      branch: cruda,
    });
  });

  it("la rama se fija al abrir el diálogo, aunque la lista cambie", async () => {
    h.invoke.mockResolvedValueOnce({ cleaned: true });
    const base = props({ rama: "uno" });
    const { rerender } = render(<DecisionBar {...base} />);
    fireEvent.click(boton("Aplicar a la rama actual"));
    rerender(<DecisionBar {...base} rama="dos" />);
    confirmar("Aplicar");
    await waitFor(() => expect(h.invoke).toHaveBeenCalled());
    expect(h.invoke.mock.calls[0][1]).toMatchObject({ branch: "uno" });
  });

  it("con HEAD suelto (null) Aplicar está apagado y se ve el motivo", () => {
    render(<DecisionBar {...props({ rama: null })} />);
    expect(apagado("Aplicar a la rama actual")).toBe(true);
    expect(screen.getByText(/no está en una rama/)).toBeTruthy();
    expect(apagado("Descartar worktree")).toBe(false);
  });

  it("sin leer todavía (undefined) Aplicar está apagado, sin el motivo de HEAD suelto", () => {
    render(<DecisionBar {...props({ rama: undefined, cargando: true })} />);
    expect(apagado("Aplicar a la rama actual")).toBe(true);
    expect(screen.queryByText(/no está en una rama/)).toBeNull();
    expect(screen.queryByText(/Se habilita cuando se pueda leer/)).toBeNull();
  });

  it("sin rama y con la carga terminada (sin lista) explica cuándo se habilita", () => {
    render(<DecisionBar {...props({ rama: undefined, cargando: false })} />);
    expect(apagado("Aplicar a la rama actual")).toBe(true);
    expect(screen.getByText("Se habilita cuando se pueda leer la lista de cambios.")).toBeTruthy();
  });

  it("una rama de más de 255 bytes apaga Aplicar con el motivo; 255 bytes pasan", () => {
    const { unmount } = render(<DecisionBar {...props({ rama: "ñ".repeat(128) })} />); // 256 bytes
    expect(apagado("Aplicar a la rama actual")).toBe(true);
    expect(screen.getByText(/demasiado largo para aplicar desde Orquesta/)).toBeTruthy();
    unmount();
    render(<DecisionBar {...props({ rama: "a".repeat(255) })} />);
    expect(apagado("Aplicar a la rama actual")).toBe(false);
    expect(screen.queryByText(/demasiado largo/)).toBeNull();
  });

  it("branch_changed se explica, vuelve a refrescar y deja volver a confirmar", async () => {
    h.invoke.mockRejectedValueOnce({ kind: "branch_changed" });
    const { onHecho } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    await waitFor(() => expect(aviso().textContent).toMatch(/La rama de la raíz cambió/));
    expect(onHecho).toHaveBeenCalledTimes(1);
    expect(apagado("Aplicar a la rama actual")).toBe(false);
  });
});

describe("DecisionBar: aplicada y descartada después", () => {
  it("descartar tras un apply con cleaned:false deja la tarea APLICADA, no descartada", async () => {
    h.invoke.mockResolvedValueOnce({ cleaned: false });
    const { onFin } = montar();
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    await waitFor(() => expect(aviso().textContent).toMatch(/El merge se hizo/));
    h.invoke.mockResolvedValueOnce(null);
    fireEvent.click(boton("Descartar worktree"));
    confirmar("Descartar");
    await waitFor(() => expect(onFin).toHaveBeenCalledWith("aplicada"));
    expect(onFin).not.toHaveBeenCalledWith("descartada");
    expect(aviso().textContent).toMatch(/Tarea aplicada/);
  });
});

describe("DecisionBar: bloqueo de raíz dudosa y Actualizar a mitad de la acción", () => {
  it("un Actualizar manual DURANTE la acción no levanta el bloqueo de root_dirty_after_error", async () => {
    let fallar!: (e: unknown) => void;
    h.invoke.mockReturnValueOnce(
      new Promise((_ok, mal) => {
        fallar = mal;
      }),
    );
    const p = props();
    const { rerender } = render(<DecisionBar {...p} refrescoManual={3} />);
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    rerender(<DecisionBar {...p} refrescoManual={4} />); // Danilo aprieta Actualizar
    await act(async () => fallar({ kind: "root_dirty_after_error" }));
    expect(aviso().className).toMatch(/fuerte/);
    expect(apagado("Aplicar a la rama actual")).toBe(true);
    expect(apagado("Rechazar archivo")).toBe(true);
    // Un Actualizar posterior sí lo levanta.
    rerender(<DecisionBar {...p} refrescoManual={5} />);
    expect(apagado("Aplicar a la rama actual")).toBe(false);
  });
});

describe("DecisionBar: lo que se recuerda por tarea", () => {
  it("con la tarea ya decidida los tres botones están apagados al montarse", () => {
    render(<DecisionBar {...props({ decision: "aplicada" })} />);
    for (const n of TODOS) expect(apagado(n), n).toBe(true);
  });

  it("arranca con sin_limpiar: solo queda Descartar", () => {
    render(<DecisionBar {...props({ inicial: { sinLimpiar: true, raizEn: null } })} />);
    expect(apagado("Aplicar a la rama actual")).toBe(true);
    expect(apagado("Rechazar archivo")).toBe(true);
    expect(apagado("Descartar worktree")).toBe(false);
  });

  it("arranca con la raíz dudosa mientras el contador no avance, y lo explica", () => {
    const p = props({ inicial: { sinLimpiar: false, raizEn: 2 }, refrescoManual: 2 });
    const { rerender } = render(<DecisionBar {...p} />);
    expect(apagado("Aplicar a la rama actual")).toBe(true);
    expect(screen.getByText(/puede haber quedado a medias/)).toBeTruthy();
    rerender(<DecisionBar {...p} refrescoManual={3} />);
    expect(apagado("Aplicar a la rama actual")).toBe(false);
  });

  it("avisa con onRecordar la raíz dudosa y el merge sin limpiar", async () => {
    const onRecordar = vi.fn();
    h.invoke.mockRejectedValueOnce({ kind: "root_dirty_after_error" });
    render(<DecisionBar {...props({ onRecordar, refrescoManual: 5 })} />);
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    await waitFor(() => expect(onRecordar).toHaveBeenCalledWith({ raizEn: 5 }));
    cleanup();
    h.invoke.mockResolvedValueOnce({ cleaned: false });
    render(<DecisionBar {...props({ onRecordar })} />);
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    await waitFor(() => expect(onRecordar).toHaveBeenCalledWith({ sinLimpiar: true }));
  });

  it("un error común no se recuerda", async () => {
    const onRecordar = vi.fn();
    h.invoke.mockRejectedValueOnce({ kind: "conflict" });
    render(<DecisionBar {...props({ onRecordar })} />);
    fireEvent.click(boton("Aplicar a la rama actual"));
    confirmar("Aplicar");
    await waitFor(() => expect(aviso().className).toMatch(/error/));
    expect(onRecordar).not.toHaveBeenCalled();
  });
});

describe("DecisionBar: layout", () => {
  // jsdom no calcula el layout: no se puede medir el desborde a 390 px. Este test solo cuida
  // que la regla que lo evita (la fila de botones hace wrap y los botones pueden encogerse)
  // no se borre sin querer.
  it("la fila de botones hace wrap y los botones tienen min-width: 0", () => {
    const css = readFileSync("src/App.css", "utf8");
    const fila = /\.decide \.row \{[^}]*\}/.exec(css)?.[0] ?? "";
    expect(fila).toMatch(/flex-wrap:\s*wrap/);
    const btn = /\.decide \.row \.btn \{[^}]*\}/.exec(css)?.[0] ?? "";
    expect(btn).toMatch(/min-width:\s*0/);
  });
});
