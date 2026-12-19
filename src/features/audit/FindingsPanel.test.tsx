import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { FindingsPanel } from "./FindingsPanel";
import type { Hallazgos, Observacion } from "./auditApi";
import type { Auditoria } from "../tasks/useTasks";

afterEach(cleanup);

const ob = (o: Partial<Observacion> = {}): Observacion => ({
  archivo: "src/a.ts",
  linea: 4,
  severidad: "media",
  texto: "Algo",
  ...o,
});
const aud = (p: Partial<Auditoria> = {}): Auditoria => ({
  n: 1,
  auditId: "u1",
  ptyId: null,
  taskId: "a-1",
  estado: "terminada",
  hallazgos: null,
  aviso: null,
  error: null,
  ...p,
});
const ok = (observaciones: Observacion[], descartadas = 0): Hallazgos => ({
  estado: "ok",
  observaciones,
  descartadas,
});
function montar(a: Auditoria | null, archivos: string[] | null = ["src/a.ts"]) {
  const onIr = vi.fn();
  render(<FindingsPanel auditoria={a} archivos={archivos} onIr={onIr} />);
  return onIr;
}

describe("FindingsPanel", () => {
  it("sin auditoría: Sin observaciones", () => {
    montar(null);
    expect(screen.getByText("Sin observaciones.")).toBeTruthy();
  });

  it("corriendo y sin informe: Auditando…", () => {
    montar(aud({ estado: "corriendo" }));
    expect(screen.getByText("Auditando…")).toBeTruthy();
  });

  it("terminada sin evento: Ver en la terminal", () => {
    montar(aud());
    expect(screen.getByText("Ver en la terminal.")).toBeTruthy();
  });

  it("estado inválido: Ver en la terminal", () => {
    montar(aud({ hallazgos: { estado: "invalido", observaciones: [], descartadas: 0 } }));
    expect(screen.getByText("Ver en la terminal.")).toBeTruthy();
  });

  it("ok y vacío: Sin observaciones", () => {
    montar(aud({ hallazgos: ok([]) }));
    expect(screen.getByText("Sin observaciones.")).toBeTruthy();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("error de arranque: mensaje fijo como alerta", () => {
    montar(aud({ estado: "error", error: "Ese agente ya está auditando otra tarea." }));
    expect(screen.getByRole("alert").textContent).toContain("ya está auditando otra tarea");
  });

  it("agrupa por severidad (alta, media, baja) con archivo, línea y texto", () => {
    montar(
      aud({
        hallazgos: ok([
          ob({ severidad: "baja", texto: "b1" }),
          ob({ severidad: "alta", texto: "a1", linea: 9 }),
          ob({ severidad: "media", texto: "m1", linea: null }),
          ob({ severidad: "alta", texto: "a2" }),
        ]),
      }),
    );
    const grupos = screen.getAllByRole("region").map((r) => r.getAttribute("aria-label"));
    expect(grupos).toEqual(["Severidad Alta", "Severidad Media", "Severidad Baja"]);
    const alta = within(screen.getByRole("region", { name: "Severidad Alta" }));
    expect(alta.getAllByRole("listitem").map((x) => x.textContent)).toEqual([
      "src/a.ts:9a1",
      "src/a.ts:4a2",
    ]);
    const media = within(screen.getByRole("region", { name: "Severidad Media" }));
    expect(media.getByText("src/a.ts")).toBeTruthy(); // sin línea: sin ":"
  });

  it("sin observaciones de una severidad no muestra su grupo", () => {
    montar(aud({ hallazgos: ok([ob({ severidad: "baja" })]) }));
    expect(screen.getAllByRole("region")).toHaveLength(1);
  });

  it("clic en una observación con archivo conocido llama a onIr con ella", () => {
    const o = ob({ linea: 12, texto: "Ir" });
    const onIr = montar(aud({ hallazgos: ok([o]) }));
    fireEvent.click(screen.getByRole("button", { name: /src\/a\.ts:12/ }));
    expect(onIr).toHaveBeenCalledWith(o);
  });

  it("archivo que no está en la lista de cambios: se muestra sin enlace", () => {
    const onIr = montar(aud({ hallazgos: ok([ob({ archivo: "otro.ts" })]) }));
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.getByText("otro.ts:4")).toBeTruthy();
    expect(onIr).not.toHaveBeenCalled();
  });

  it("sin lista de cambios todavía, nada se enlaza", () => {
    montar(aud({ hallazgos: ok([ob()]) }), null);
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("la clave es exacta: mayúsculas o ./ delante no enlazan", () => {
    montar(aud({ hallazgos: ok([ob({ archivo: "SRC/a.ts" }), ob({ archivo: "./src/a.ts" })]) }));
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("descartadas: aviso con el conteo, junto a las válidas", () => {
    montar(aud({ hallazgos: ok([ob()], 3) }));
    expect(screen.getByRole("status").textContent).toBe(
      "3 observaciones descartadas, ver en la terminal.",
    );
    expect(screen.getAllByRole("listitem")).toHaveLength(1);
  });

  it("descartadas en singular y sin válidas: solo el aviso", () => {
    montar(aud({ hallazgos: ok([], 1) }));
    expect(screen.getByRole("status").textContent).toBe(
      "1 observación descartada, ver en la terminal.",
    );
    expect(screen.queryByText("Sin observaciones.")).toBeNull();
  });

  it("limpia caracteres de control y de dirección del texto y la ruta", () => {
    montar(
      aud({
        hallazgos: ok([ob({ archivo: "a‮b.ts", texto: "x‮y\u0007z\nlinea" })]),
      }),
      [],
    );
    expect(document.body.textContent).not.toContain("‮");
    expect(document.body.textContent).not.toContain("\u0007");
    expect(screen.getByText(/x\?y\?z/).textContent).toContain("\nlinea");
  });

  it("el texto con HTML se muestra como texto, no se interpreta", () => {
    montar(aud({ hallazgos: ok([ob({ texto: "<img src=x onerror=alert(1)>" })]) }));
    expect(document.querySelector("img")).toBeNull();
    expect(screen.getByText("<img src=x onerror=alert(1)>")).toBeTruthy();
  });
});

describe("aviso de respuesta sin informe", () => {
  it("se muestra junto a las observaciones conservadas", () => {
    render(
      <FindingsPanel
        auditoria={aud({
          hallazgos: { estado: "ok", observaciones: [ob()], descartadas: 0 },
          aviso: "La última respuesta del auditor no trae un informe; ver en la terminal.",
        })}
        archivos={[]}
        onIr={() => {}}
      />,
    );
    expect(screen.getByText("Algo")).toBeTruthy();
    expect(screen.getByText(/La última respuesta del auditor no trae un informe/)).toBeTruthy();
  });
});
