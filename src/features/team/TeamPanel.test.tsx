import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { TeamPanel } from "./TeamPanel";
import type { MemberInput, TeamMember } from "./teamApi";

const api = vi.hoisted(() => ({
  teamGet: vi.fn<(p: string) => Promise<TeamMember[]>>(),
  teamSave: vi.fn<(p: string, m: MemberInput[]) => Promise<TeamMember[]>>(),
}));
vi.mock("./teamApi", async (orig) => ({
  ...(await orig<typeof import("./teamApi")>()),
  ...api,
}));

const PA = { path: String.raw`C:\proy\a`, name: "a" };
const PB = { path: String.raw`C:\proy\b`, name: "b" };

const COLORES = ["#FF8A3D", "#5B7CFF", "#F5C84B", "#FF6FB5", "#4CC9F0", "#B7E35A"];
const miembro = (n: number, extra: Partial<TeamMember> = {}): TeamMember => ({
  id: `a${n}`,
  name: `Agente${n}`,
  model: "sonnet",
  kind: "desarrolla",
  role: "",
  color: COLORES[n - 1],
  ...extra,
});
const DEFAULT = [miembro(1, { name: "Sonnet" }), miembro(2, { name: "Opus", kind: "audita" })];

beforeEach(() => {
  vi.clearAllMocks();
  api.teamGet.mockResolvedValue(DEFAULT);
});
afterEach(cleanup);

async function cargado(project = PA) {
  const r = render(<TeamPanel project={project} onArrancar={() => {}} />);
  await screen.findByText("Sonnet");
  return r;
}
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const dialogo = () => screen.getByRole("dialog");
const escribirNombre = (v: string) =>
  fireEvent.change(within(dialogo()).getByLabelText("Nombre"), { target: { value: v } });

describe("TeamPanel: rechazo de arranque", () => {
  const R = { prompt: "mi prompt", devId: "a1", texto: "Ese agente ya tiene una tarea corriendo." };
  const panel = (extra: Partial<Parameters<typeof TeamPanel>[0]> = {}) => (
    <TeamPanel project={PA} onArrancar={() => {}} {...extra} />
  );

  it("con una acción en curso el diálogo del rechazo no se abre; se abre al terminar", async () => {
    const r = render(panel({ rechazo: R, accionEnCurso: true }));
    await screen.findByText("Sonnet");
    expect(screen.queryByRole("dialog")).toBeNull();
    r.rerender(panel({ rechazo: R, accionEnCurso: false }));
    expect(dialogo()).toBeTruthy();
  });

  it("con EditMemberDialog abierto no se abre un segundo modal; se abre al cerrar la edición", async () => {
    const r = render(panel());
    await screen.findByText("Sonnet");
    click("Editar Sonnet");
    r.rerender(panel({ rechazo: R }));
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    expect(within(dialogo()).getByLabelText("Nombre")).toBeTruthy();
    click("Cancelar");
    expect(within(dialogo()).getByLabelText("Qué tiene que hacer")).toBeTruthy();
  });

  it("un rechazo que llega con «Nueva tarea» abierta trae el prompt rechazado", async () => {
    const r = render(panel());
    await screen.findByText("Sonnet");
    click("Nueva tarea");
    fireEvent.change(screen.getByLabelText("Qué tiene que hacer"), { target: { value: "otro" } });
    r.rerender(panel({ rechazo: R }));
    expect((screen.getByLabelText("Qué tiene que hacer") as HTMLTextAreaElement).value).toBe(
      "mi prompt",
    );
  });
});

describe("TeamPanel", () => {
  it("sin proyecto: riel vacío y botones deshabilitados", () => {
    render(<TeamPanel project={null} onArrancar={() => {}} />);
    expect(screen.getByText("Sin agentes.")).toBeTruthy();
    expect(
      (screen.getByRole("button", { name: "Agregar agente" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByRole("button", { name: "Nueva tarea" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(api.teamGet).not.toHaveBeenCalled();
  });

  it("carga y lista el equipo del proyecto", async () => {
    await cargado();
    expect(api.teamGet).toHaveBeenCalledWith(PA.path);
    expect(screen.getByText("Opus")).toBeTruthy();
    expect(screen.getByText("Audita")).toBeTruthy();
  });

  it("agrega: manda la lista completa con el nuevo sin id y muestra lo devuelto", async () => {
    await cargado();
    api.teamSave.mockResolvedValue([
      ...DEFAULT,
      miembro(3, { name: "Devuelto", color: COLORES[2] }),
    ]);
    click("Agregar agente");
    escribirNombre("Nuevo");
    fireEvent.change(within(dialogo()).getByLabelText("Rol (opcional)"), {
      target: { value: "escribe tests" },
    });
    fireEvent.click(within(dialogo()).getByRole("radio", { name: "Amarillo" }));
    click("Guardar");
    await screen.findByText("Devuelto");
    const [path, lista] = api.teamSave.mock.calls[0];
    expect(path).toBe(PA.path);
    expect(lista).toHaveLength(3);
    expect(lista[0].id).toBe("a1");
    expect(lista[1].id).toBe("a2");
    expect(lista[2]).toEqual({
      id: undefined,
      name: "Nuevo",
      model: "sonnet",
      kind: "desarrolla",
      role: "escribe tests",
      color: "#F5C84B",
    });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("edita un agente existente conservando su id", async () => {
    await cargado();
    api.teamSave.mockResolvedValue([miembro(1, { name: "Renombrado" }), DEFAULT[1]]);
    click("Editar Sonnet");
    escribirNombre("Renombrado");
    click("Guardar");
    await screen.findByText("Renombrado");
    const lista = api.teamSave.mock.calls[0][1];
    expect(lista[0]).toMatchObject({ id: "a1", name: "Renombrado" });
    expect(lista[1]).toMatchObject({ id: "a2", name: "Opus" });
  });

  it("cancelar no llama a team_save", async () => {
    await cargado();
    click("Editar Sonnet");
    escribirNombre("Otro");
    click("Cancelar");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(api.teamSave).not.toHaveBeenCalled();
    expect(screen.getByText("Sonnet")).toBeTruthy();
  });

  it("Escape cierra el diálogo y el foco vuelve al botón que lo abrió", async () => {
    await cargado();
    const editar = screen.getByRole("button", { name: "Editar Sonnet" });
    editar.focus();
    fireEvent.click(editar);
    expect(document.activeElement).toBe(within(dialogo()).getByLabelText("Nombre"));
    fireEvent.keyDown(dialogo(), { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(editar);
    expect(api.teamSave).not.toHaveBeenCalled();
  });

  it("al cerrar con Escape el foco nunca pasa por Agregar agente", async () => {
    await cargado();
    const agregar = screen.getByRole("button", { name: "Agregar agente" });
    const foco = vi.fn();
    agregar.addEventListener("focus", foco);
    const editar = screen.getByRole("button", { name: "Editar Sonnet" });
    editar.focus();
    fireEvent.click(editar);
    fireEvent.keyDown(dialogo(), { key: "Escape" });
    await waitFor(() => expect(document.activeElement).toBe(editar));
    expect(foco).not.toHaveBeenCalled();
  });

  it("quita un agente mandando la lista sin él", async () => {
    await cargado();
    api.teamSave.mockResolvedValue([DEFAULT[0]]);
    click("Editar Opus");
    click("Quitar del equipo");
    await waitFor(() => expect(screen.queryByText("Opus")).toBeNull());
    expect(api.teamSave.mock.calls[0][1].map((m) => m.id)).toEqual(["a1"]);
  });

  it("quitar el último agente está bloqueado", async () => {
    api.teamGet.mockResolvedValue([DEFAULT[0]]);
    await cargado();
    click("Editar Sonnet");
    const quitar = screen.getByRole("button", { name: "Quitar del equipo" }) as HTMLButtonElement;
    expect(quitar.disabled).toBe(true);
    fireEvent.click(quitar);
    expect(api.teamSave).not.toHaveBeenCalled();
  });

  it("con 6 agentes, Agregar agente queda deshabilitado", async () => {
    api.teamGet.mockResolvedValue([1, 2, 3, 4, 5, 6].map((n) => miembro(n)));
    render(<TeamPanel project={PA} onArrancar={() => {}} />);
    await screen.findByText("Agente6");
    expect(
      (screen.getByRole("button", { name: "Agregar agente" }) as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("no ofrece los colores de otros agentes, pero sí el propio", async () => {
    await cargado();
    click("Agregar agente");
    let radios = within(dialogo())
      .getAllByRole("radio")
      .map((r) => r.getAttribute("aria-label"));
    expect(radios).toEqual(["Amarillo", "Rosa", "Celeste", "Lima"]);
    click("Cancelar");
    click("Editar Sonnet");
    radios = within(dialogo())
      .getAllByRole("radio")
      .map((r) => r.getAttribute("aria-label"));
    expect(radios).toEqual(["Naranja", "Amarillo", "Rosa", "Celeste", "Lima"]);
  });

  it("Guardar deshabilitado con nombre vacío, largo o rol largo", async () => {
    await cargado();
    click("Agregar agente");
    const guardar = screen.getByRole("button", { name: "Guardar" }) as HTMLButtonElement;
    expect(guardar.disabled).toBe(true);
    escribirNombre("x".repeat(25));
    expect(guardar.disabled).toBe(true);
    escribirNombre("ok");
    expect(guardar.disabled).toBe(false);
    fireEvent.change(within(dialogo()).getByLabelText("Rol (opcional)"), {
      target: { value: "r".repeat(61) },
    });
    expect(guardar.disabled).toBe(true);
  });

  it("invalid_team muestra el mensaje fijo y no el texto crudo", async () => {
    await cargado();
    api.teamSave.mockRejectedValue({
      kind: "invalid_team",
      reason: "name_duplicate",
      message: "CRUDO",
    });
    click("Agregar agente");
    escribirNombre("Opus");
    click("Guardar");
    const alerta = await screen.findByRole("alert");
    expect(alerta.textContent).toBe("Ya hay un agente con ese nombre.");
    expect(screen.queryByText(/CRUDO/)).toBeNull();
    expect(screen.getByRole("dialog")).toBeTruthy();
  });

  it("io muestra un mensaje fijo sobre el archivo de equipos y no el message", async () => {
    await cargado();
    api.teamSave.mockRejectedValue({ kind: "io", message: "C:\\secreto\\teams.json denegado" });
    click("Agregar agente");
    escribirNombre("Nuevo");
    click("Guardar");
    const alerta = await screen.findByRole("alert");
    expect(alerta.textContent).toContain("No se pudo guardar el equipo");
    expect(alerta.textContent).toContain("archivo de equipos");
    expect(document.body.textContent).not.toContain("secreto");
  });

  it("un nombre con HTML se muestra como texto", async () => {
    api.teamGet.mockResolvedValue([miembro(1, { name: "<b>x</b>", role: "<i>y</i>" })]);
    const { container } = render(<TeamPanel project={PA} onArrancar={() => {}} />);
    await screen.findByText(/<b>x<\/b>/);
    expect(screen.getByText(/<i>y<\/i>/)).toBeTruthy();
    expect(container.querySelector(".agents b, .agents i:not(:only-child)")).toBeNull();
    expect(container.querySelector(".nm b")).toBeNull();
  });

  it("la respuesta tardía del proyecto anterior no pisa la del nuevo", async () => {
    let resolverA!: (l: TeamMember[]) => void;
    api.teamGet.mockImplementation((p) =>
      p === PA.path
        ? new Promise<TeamMember[]>((r) => (resolverA = r))
        : Promise.resolve([miembro(1, { name: "DeB" })]),
    );
    const { rerender } = render(<TeamPanel project={PA} onArrancar={() => {}} />);
    rerender(<TeamPanel project={PB} onArrancar={() => {}} />);
    await screen.findByText("DeB");
    resolverA([miembro(1, { name: "DeA" })]);
    await Promise.resolve();
    await Promise.resolve();
    expect(screen.queryByText("DeA")).toBeNull();
    expect(screen.getByText("DeB")).toBeTruthy();
  });

  it("error al leer el equipo muestra un mensaje fijo", async () => {
    api.teamGet.mockRejectedValue({ kind: "io", message: "SECRETO" });
    render(<TeamPanel project={PA} onArrancar={() => {}} />);
    await screen.findByText(/No se pudo leer el equipo/);
    expect(document.body.textContent).not.toContain("SECRETO");
  });

  it("con el GET pendiente no se puede agregar ni editar y team_save nunca se llama", async () => {
    let resolver!: (l: TeamMember[]) => void;
    api.teamGet.mockReturnValue(new Promise<TeamMember[]>((r) => (resolver = r)));
    render(<TeamPanel project={PA} onArrancar={() => {}} />);
    expect(screen.getByText("Cargando…")).toBeTruthy();
    const agregar = screen.getByRole("button", { name: "Agregar agente" }) as HTMLButtonElement;
    expect(agregar.disabled).toBe(true);
    fireEvent.click(agregar);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(api.teamSave).not.toHaveBeenCalled();
    resolver(DEFAULT);
    await screen.findByText("Sonnet");
    expect(agregar.disabled).toBe(false);
  });

  it("mientras team_save está en vuelo: botones deshabilitados y Escape ignorado", async () => {
    await cargado();
    let resolver!: (l: TeamMember[]) => void;
    api.teamSave.mockReturnValue(new Promise<TeamMember[]>((r) => (resolver = r)));
    click("Agregar agente");
    escribirNombre("Nuevo");
    click("Guardar");
    await waitFor(() =>
      expect((screen.getByRole("button", { name: "Cancelar" }) as HTMLButtonElement).disabled).toBe(
        true,
      ),
    );
    expect((screen.getByRole("button", { name: "Guardar" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(document.activeElement).toBe(dialogo());
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(screen.getByRole("dialog")).toBeTruthy();
    resolver([...DEFAULT, miembro(3)]);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("Escape cierra el diálogo aunque el foco esté en body", async () => {
    await cargado();
    click("Agregar agente");
    (document.activeElement as HTMLElement).blur();
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("Tab desde el último control vuelve al primero y Shift+Tab al revés", async () => {
    await cargado();
    click("Agregar agente");
    escribirNombre("ok");
    const nombre = within(dialogo()).getByLabelText("Nombre");
    const guardar = screen.getByRole("button", { name: "Guardar" });
    guardar.focus();
    fireEvent.keyDown(guardar, { key: "Tab" });
    expect(document.activeElement).toBe(nombre);
    fireEvent.keyDown(nombre, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(guardar);
    (document.activeElement as HTMLElement).blur();
    fireEvent.keyDown(document.body, { key: "Tab" });
    expect(document.activeElement).toBe(nombre);
  });

  it("cuenta caracteres como Rust: 24 más espacio final vale, 13 emoji valen", async () => {
    await cargado();
    click("Agregar agente");
    const guardar = screen.getByRole("button", { name: "Guardar" }) as HTMLButtonElement;
    escribirNombre("x".repeat(24) + " ");
    expect(guardar.disabled).toBe(false);
    escribirNombre("😀".repeat(13));
    expect(guardar.disabled).toBe(false);
    escribirNombre("x".repeat(25));
    expect(guardar.disabled).toBe(true);
    expect(screen.getByText(/El nombre admite hasta 24/)).toBeTruthy();
  });

  it("errores de proyecto o git no hablan de teams.json ni muestran el message", async () => {
    await cargado();
    for (const kind of ["not_root", "worktree", "git_missing", "no_commits", "git_error"]) {
      api.teamSave.mockRejectedValueOnce({ kind, message: "CRUDO" });
      click("Agregar agente");
      escribirNombre("Nuevo");
      click("Guardar");
      const alerta = await screen.findByRole("alert");
      expect(alerta.textContent).toContain("git no responde");
      expect(alerta.textContent).not.toContain("teams.json");
      expect(document.body.textContent).not.toContain("CRUDO");
      click("Cancelar");
    }
  });

  it("al quitar un agente el foco va a Agregar agente", async () => {
    await cargado();
    api.teamSave.mockResolvedValue([DEFAULT[0]]);
    click("Editar Opus");
    click("Quitar del equipo");
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Agregar agente" }));
    });
  });
});

describe("TeamPanel: fondo del diálogo", () => {
  it("el mousedown en el fondo no manda el foco al body: se queda en la caja", async () => {
    const { container } = await cargado();
    click("Editar Sonnet");
    const ev = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    container.querySelector(".dlg-back")!.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(dialogo());
  });
});

describe("TeamPanel: Nueva tarea", () => {
  const nueva = () => screen.getByRole("button", { name: "Nueva tarea" }) as HTMLButtonElement;

  it("se habilita con un agente que desarrolla y abre el diálogo con solo los que desarrollan", async () => {
    await cargado();
    expect(nueva().disabled).toBe(false);
    click("Nueva tarea");
    const d = within(dialogo());
    expect(d.getByRole("radio", { name: /Sonnet/ })).toBeTruthy();
    expect(d.queryByRole("radio", { name: /Opus/ })).toBeNull();
  });

  it("sin agentes que desarrollen queda deshabilitado", async () => {
    api.teamGet.mockResolvedValue([miembro(1, { name: "Solo", kind: "audita" })]);
    render(<TeamPanel project={PA} onArrancar={() => {}} />);
    await screen.findByText("Solo");
    expect(nueva().disabled).toBe(true);
  });

  it("con una tarea corriendo queda habilitado; con 3 o con todos ocupados, no", async () => {
    const { rerender } = render(
      <TeamPanel project={PA} vivas={1} ocupados={new Set(["otro"])} onArrancar={() => {}} />,
    );
    await screen.findByText("Sonnet");
    expect(nueva().disabled).toBe(false);
    rerender(<TeamPanel project={PA} vivas={1} ocupados={new Set(["a1"])} onArrancar={() => {}} />);
    expect(nueva().disabled).toBe(true);
    expect(nueva().title).toMatch(/ocupados/);
  });

  it("con 3 tareas corriendo queda deshabilitado", async () => {
    render(<TeamPanel project={PA} vivas={3} onArrancar={() => {}} />);
    await screen.findByText("Sonnet");
    expect(nueva().disabled).toBe(true);
  });

  it("Arrancar cierra el diálogo y avisa con el prompt y el agente", async () => {
    const onArrancar = vi.fn();
    render(<TeamPanel project={PA} onArrancar={onArrancar} />);
    await screen.findByText("Sonnet");
    click("Nueva tarea");
    fireEvent.change(screen.getByLabelText("Qué tiene que hacer"), { target: { value: "hacé X" } });
    fireEvent.click(screen.getByRole("button", { name: "Arrancar" }));
    expect(onArrancar).toHaveBeenCalledWith("hacé X", "a1", "#FF8A3D");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("Escape cierra el diálogo y el foco vuelve a 'Nueva tarea'", async () => {
    await cargado();
    nueva().focus();
    click("Nueva tarea");
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(nueva());
  });

  it("el error de nombre explica los caracteres invisibles", async () => {
    await cargado();
    api.teamSave.mockRejectedValue({ kind: "invalid_team", reason: "name" });
    click("Editar Sonnet");
    escribirNombre("Con ❤️");
    click("Guardar");
    const alerta = await screen.findByRole("alert");
    expect(alerta.textContent).toContain("invisibles");
    expect(alerta.textContent).toContain("emoji compuestos");
  });
});

describe("estado en vivo", () => {
  it("la tarjeta de quien desarrolla muestra estado y última acción; la otra no", async () => {
    render(
      <TeamPanel
        project={PA}
        vivos={{
          a1: { tipo: "permiso", accion: "Edit · src/login.ts", herramienta: null },
        }}
        onArrancar={() => {}}
      />,
    );
    await screen.findByText("Sonnet");
    expect(screen.getAllByRole("status")).toHaveLength(1);
    expect(screen.getByText("Pide permiso en la terminal")).toBeTruthy();
    expect(screen.getByText("Edit · src/login.ts")).toBeTruthy();
  });

  it("cada agente con tarea muestra su propio estado", async () => {
    api.teamGet.mockResolvedValue([miembro(1, { name: "Uno" }), miembro(2, { name: "Otro" })]);
    render(
      <TeamPanel
        project={PA}
        vivos={{
          [miembro(1).id]: { tipo: "trabajando", accion: "Read · a.ts", herramienta: null },
          [miembro(2).id]: { tipo: "permiso", accion: null, herramienta: null },
        }}
        onArrancar={() => {}}
      />,
    );
    await screen.findByText("Otro");
    expect(screen.getAllByRole("status").map((x) => x.textContent)).toEqual([
      "Trabajando",
      "Pide permiso en la terminal",
    ]);
  });

  it("el auditor trabajando dice Auditando…; los demás estados no cambian", async () => {
    api.teamGet.mockResolvedValue([
      miembro(1, { name: "Dev" }),
      miembro(2, { name: "Aud", kind: "audita" }),
      miembro(3, { name: "Aud2", kind: "audita" }),
    ]);
    render(
      <TeamPanel
        project={PA}
        vivos={{
          [miembro(1).id]: { tipo: "trabajando", accion: null, herramienta: null },
          [miembro(2).id]: { tipo: "trabajando", accion: null, herramienta: null },
          [miembro(3).id]: { tipo: "permiso", accion: null, herramienta: null },
        }}
        onArrancar={() => {}}
      />,
    );
    await screen.findByText("Aud2");
    expect(screen.getAllByRole("status").map((x) => x.textContent)).toEqual([
      "Trabajando",
      "Auditando…",
      "Pide permiso en la terminal",
    ]);
  });

  it("la última acción se muestra como texto, no como HTML", async () => {
    const { container } = render(
      <TeamPanel
        project={PA}
        vivos={{
          a1: { tipo: "trabajando", accion: "Edit · <b>x</b>.ts", herramienta: null },
        }}
        onArrancar={() => {}}
      />,
    );
    await screen.findByText("Sonnet");
    expect(screen.getByText("Edit · <b>x</b>.ts")).toBeTruthy();
    expect(container.querySelector(".lv-accion b")).toBeNull();
  });

  it("sin estado en vivo no hay línea de estado", async () => {
    await cargado();
    expect(screen.queryByRole("status")).toBeNull();
  });
});

describe("región de estado", () => {
  it("queda montada en la tarjeta de quien desarrolla aunque aún no haya estado", async () => {
    render(<TeamPanel project={PA} vivos={{ a1: null }} onArrancar={() => {}} />);
    await screen.findByText("Sonnet");
    expect(screen.getAllByRole("status")).toHaveLength(1);
    expect(screen.getByRole("status").textContent).toBe("");
  });

  it("solo anuncia el estado, no la acción", async () => {
    render(
      <TeamPanel
        project={PA}
        vivos={{
          a1: { tipo: "trabajando", accion: "Edit · a.ts", herramienta: null },
        }}
        onArrancar={() => {}}
      />,
    );
    await screen.findByText("Sonnet");
    expect(screen.getByRole("status").textContent).toBe("Trabajando");
  });
});

describe("TeamPanel: equipo hacia arriba", () => {
  it("avisa el equipo leído y no avisa nada si la lectura falla", async () => {
    const onEquipo = vi.fn();
    render(<TeamPanel project={PA} onArrancar={() => {}} onEquipo={onEquipo} />);
    await screen.findByText("Sonnet");
    expect(onEquipo).toHaveBeenLastCalledWith(DEFAULT);
    cleanup();
    onEquipo.mockClear();
    api.teamGet.mockRejectedValue({ kind: "io" });
    render(<TeamPanel project={PB} onArrancar={() => {}} onEquipo={onEquipo} />);
    await screen.findByRole("alert");
    expect(onEquipo).not.toHaveBeenCalled();
  });
});
