import { describe, expect, it } from "vitest";
import { act, renderHook } from "@testing-library/react";
import type { FileHunks } from "./changesApi";
import {
  aceptarTodo,
  alternar,
  conciliar,
  ENTERO,
  idsDe,
  marcaArchivo,
  marcasDe,
  podar,
  resumen,
  useDecisiones,
  type DecTarea,
} from "./decisiones";

const hk = (id: string, new_start = 1, new_lines = 4) => ({
  id,
  old_start: new_start,
  old_lines: 3,
  new_start,
  new_lines,
  fn: null,
});
const bloques = (...ids: string[]): FileHunks => ({ whole: false, hunks: ids.map((i) => hk(i)) });
const ENTEROS: FileHunks = { whole: true, hunks: [] };

describe("funciones puras", () => {
  it("idsDe: los bloques, o el archivo entero", () => {
    expect(idsDe(bloques("a-0", "b-0"))).toEqual(["a-0", "b-0"]);
    expect(idsDe(ENTEROS)).toEqual([ENTERO]);
  });

  it("conciliar conserva solo los aceptados cuyo id sigue; el resto vuelve a sin decidir", () => {
    let d: DecTarea = conciliar({}, "a.ts", ["x", "y", "z"]);
    d = aceptarTodo(d, "a.ts");
    const d2 = conciliar(d, "a.ts", ["y", "w"]);
    expect(d2["a.ts"]).toEqual({ ids: ["y", "w"], aceptados: ["y"] });
    // Si el diff no cambió, es el mismo objeto (no dispara renders de más).
    expect(conciliar(d2, "a.ts", ["y", "w"])).toBe(d2);
  });

  it("alternar acepta y desacepta, y un id desconocido o un archivo sin abrir no hacen nada", () => {
    const d = conciliar({}, "a.ts", ["x", "y"]);
    const a = alternar(d, "a.ts", "y");
    expect(a["a.ts"].aceptados).toEqual(["y"]);
    expect(alternar(a, "a.ts", "y")["a.ts"].aceptados).toEqual([]);
    expect(alternar(d, "a.ts", "nada")).toBe(d);
    expect(alternar(d, "otro.ts", "x")).toBe(d);
  });

  it("aceptarTodo acepta todos los bloques; si ya estaban, no cambia nada", () => {
    const d = conciliar({}, "a.ts", ["x", "y"]);
    const t = aceptarTodo(d, "a.ts");
    expect(t["a.ts"].aceptados).toEqual(["x", "y"]);
    expect(aceptarTodo(t, "a.ts")).toBe(t);
    expect(aceptarTodo(d, "otro.ts")).toBe(d);
  });

  it("podar quita los archivos que ya no están en la lista", () => {
    const d = conciliar(conciliar({}, "a.ts", ["x"]), "b.ts", ["y"]);
    expect(Object.keys(podar(d, ["b.ts"]))).toEqual(["b.ts"]);
    expect(podar(d, ["a.ts", "b.ts", "c.ts"])).toBe(d);
  });

  it("resumen: un archivo sin abrir cuenta como un bloque por decidir", () => {
    let d: DecTarea = conciliar({}, "a.ts", ["x", "y"]);
    d = alternar(d, "a.ts", "x");
    expect(resumen(d, ["a.ts", "b.ts", "c.ts"])).toEqual({
      pendientes: 3, // y (de a.ts) + b.ts + c.ts
      aceptados: 1,
      sinAbrir: 2,
    });
    expect(resumen(d, ["a.ts"]).pendientes).toBe(1);
    // Lista truncada: siempre queda algo por decidir.
    expect(resumen(aceptarTodo(d, "a.ts"), ["a.ts"], true).pendientes).toBe(1);
    expect(resumen(aceptarTodo(d, "a.ts"), ["a.ts"])).toEqual({
      pendientes: 0,
      aceptados: 2,
      sinAbrir: 0,
    });
  });

  it("marcaArchivo", () => {
    let d: DecTarea = conciliar({}, "a.ts", ["x", "y"]);
    expect(marcaArchivo(d, "nada.ts")).toBe("sin_abrir");
    expect(marcaArchivo(d, "a.ts")).toBe("pendiente");
    d = alternar(d, "a.ts", "x");
    expect(marcaArchivo(d, "a.ts")).toBe("pendiente");
    expect(marcaArchivo(aceptarTodo(d, "a.ts"), "a.ts")).toBe("aceptado");
  });

  it("marcasDe: líneas del lado modificado de cada bloque", () => {
    const h: FileHunks = {
      whole: false,
      hunks: [hk("a", 10, 5), hk("b", 40, 0)],
    };
    expect(marcasDe(h, ["b"])).toEqual([
      { desde: 10, hasta: 14, aceptado: false },
      { desde: 40, hasta: 40, aceptado: true },
    ]);
    expect(marcasDe(ENTEROS, [])).toBeUndefined();
    expect(marcasDe(null, [])).toBeUndefined();
  });
});

describe("useDecisiones", () => {
  type P = {
    clave: string | null;
    archivos: string[] | null;
    sel: string | null;
    hunks: FileHunks | null;
  };
  const montar = (inicial: P) =>
    renderHook((p: P) => useDecisiones(p.clave, p.archivos, p.sel, p.hunks, false), {
      initialProps: inicial,
    });
  const base: P = { clave: "1", archivos: ["a.ts", "b.ts"], sel: "a.ts", hunks: bloques("x", "y") };

  it("concilia con los bloques que llegan y cuenta lo que falta", () => {
    const { result } = montar(base);
    expect(result.current.dec["a.ts"].ids).toEqual(["x", "y"]);
    // a.ts: 2 por decidir; b.ts sin abrir: 1.
    expect(result.current.resumen).toEqual({ pendientes: 3, aceptados: 0, sinAbrir: 1 });
    act(() => result.current.alternar("x"));
    expect(result.current.dec["a.ts"].aceptados).toEqual(["x"]);
    act(() => result.current.aceptarTodo());
    expect(result.current.resumen).toEqual({ pendientes: 1, aceptados: 2, sinAbrir: 1 });
  });

  it("un id que desaparece vuelve a sin decidir; el que sigue se conserva", () => {
    const { result, rerender } = montar(base);
    act(() => result.current.aceptarTodo());
    rerender({ ...base, hunks: bloques("y", "nuevo") });
    expect(result.current.dec["a.ts"]).toEqual({ ids: ["y", "nuevo"], aceptados: ["y"] });
  });

  it("las decisiones son por tarea: otra clave empieza vacía y la primera se conserva", () => {
    const { result, rerender } = montar(base);
    act(() => result.current.aceptarTodo());
    rerender({ ...base, clave: "2", hunks: bloques("x", "y") });
    expect(result.current.dec["a.ts"].aceptados).toEqual([]);
    rerender(base);
    expect(result.current.dec["a.ts"].aceptados).toEqual(["x", "y"]);
  });

  it("sin clave no guarda nada, y un archivo que sale de la lista se poda", () => {
    const sin = montar({ ...base, clave: null });
    act(() => sin.result.current.alternar("x"));
    expect(sin.result.current.dec).toEqual({});
    const { result, rerender } = montar(base);
    rerender({ ...base, archivos: ["b.ts"], sel: "b.ts", hunks: bloques("z") });
    expect(Object.keys(result.current.dec)).toEqual(["b.ts"]);
  });

  it("un archivo entero se decide con el id ENTERO", () => {
    const { result } = montar({ ...base, hunks: ENTEROS });
    act(() => result.current.alternar(ENTERO));
    expect(result.current.dec["a.ts"].aceptados).toEqual([ENTERO]);
    expect(marcaArchivo(result.current.dec, "a.ts")).toBe("aceptado");
  });
});
