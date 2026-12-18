import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useTasks } from "./useTasks";

describe("useTasks", () => {
  it("arrancar agrega, selecciona y marca agente ocupado", () => {
    const { result } = renderHook(() => useTasks());
    expect(result.current.task).toBeNull();
    expect(result.current.algunaViva).toBe(false);
    act(() => {
      result.current.arrancar("uno", "a", "#FF8A3D");
    });
    act(() => {
      result.current.arrancar("dos", "b", "#FF8A3D");
    });
    expect(result.current.tasks).toHaveLength(2);
    expect(result.current.task?.prompt).toBe("dos");
    expect(result.current.cantidadVivas).toBe(2);
    expect([...result.current.ocupados].sort()).toEqual(["a", "b"]);
  });

  it("cambiar actúa solo sobre su key; una key desconocida no hace nada", () => {
    const { result } = renderHook(() => useTasks());
    let k1 = 0;
    act(() => {
      k1 = result.current.arrancar("uno", "a", "#FF8A3D");
      result.current.arrancar("dos", "b", "#FF8A3D");
    });
    const antes = result.current.tasks;
    act(() => result.current.cambiar(999, { estado: "terminada" }));
    expect(result.current.tasks).toBe(antes);
    act(() => result.current.cambiar(k1, { estado: "terminada" }));
    expect(result.current.tasks.map((t) => t.estado)).toEqual(["terminada", "corriendo"]);
    expect([...result.current.ocupados]).toEqual(["b"]);
    act(() => result.current.seleccionar(k1));
    expect(result.current.task?.prompt).toBe("uno");
  });

  it("una tarea con error se reemplaza al arrancar otra", () => {
    const { result } = renderHook(() => useTasks());
    let k = 0;
    act(() => {
      k = result.current.arrancar("falla", "a", "#FF8A3D");
    });
    act(() => result.current.cambiar(k, { estado: "error" }));
    expect(result.current.algunaViva).toBe(false);
    act(() => {
      result.current.arrancar("nueva", "a", "#FF8A3D");
    });
    expect(result.current.tasks.map((t) => t.prompt)).toEqual(["nueva"]);
  });

  it("cerrarTodas vacía la lista y la selección", () => {
    const { result } = renderHook(() => useTasks());
    act(() => {
      result.current.arrancar("uno", "a", "#FF8A3D");
      result.current.arrancar("dos", "b", "#FF8A3D");
    });
    act(() => result.current.cerrarTodas());
    expect(result.current.tasks).toEqual([]);
    expect(result.current.task).toBeNull();
    expect(result.current.algunaViva).toBe(false);
  });
});

describe("useTasks: cerrarTodas y cierre tardío", () => {
  it("después de cerrarTodas, un cerrar tardío no encuentra la tarea", () => {
    const { result } = renderHook(() => useTasks());
    let k = 0;
    act(() => {
      k = result.current.arrancar("uno", "a", "#FF8A3D");
    });
    let encontro = true;
    act(() => {
      result.current.cerrarTodas();
      encontro = result.current.cerrar(k);
    });
    expect(encontro).toBe(false);
  });
});

describe("useTasks: cerrar", () => {
  function tres() {
    const r = renderHook(() => useTasks());
    const k: number[] = [];
    act(() => {
      k.push(r.result.current.arrancar("uno", "a", "#FF8A3D"));
      k.push(r.result.current.arrancar("dos", "b", "#FF8A3D"));
      k.push(r.result.current.arrancar("tres", "c", "#FF8A3D"));
    });
    return { r, k };
  }

  it("cerrar la seleccionada pasa a la siguiente; si era la última, a la anterior", () => {
    const { r, k } = tres();
    act(() => r.result.current.seleccionar(k[1]));
    let ok = false;
    act(() => {
      ok = r.result.current.cerrar(k[1]);
    });
    expect(ok).toBe(true);
    expect(r.result.current.tasks.map((t) => t.prompt)).toEqual(["uno", "tres"]);
    expect(r.result.current.task?.prompt).toBe("tres");
    act(() => {
      r.result.current.cerrar(k[2]);
    });
    expect(r.result.current.task?.prompt).toBe("uno");
    act(() => {
      r.result.current.cerrar(k[0]);
    });
    expect(r.result.current.task).toBeNull();
  });

  it("cerrar otra no cambia la selección y una key desconocida no hace nada", () => {
    const { r, k } = tres();
    let ok = true;
    act(() => {
      r.result.current.cerrar(k[0]);
      ok = r.result.current.cerrar(999);
    });
    expect(ok).toBe(false);
    expect(r.result.current.task?.prompt).toBe("tres");
    expect(r.result.current.tasks).toHaveLength(2);
  });
});

describe("useTasks: rechazo de arranque", () => {
  it("al quitar la rechazada vuelve a la que estaba elegida antes de arrancar", () => {
    const r = renderHook(() => useTasks());
    const k: number[] = [];
    act(() => {
      k.push(r.result.current.arrancar("A", "a", "#FF8A3D"));
      k.push(r.result.current.arrancar("B", "b", "#FF8A3D"));
      r.result.current.seleccionar(k[0]);
      k.push(r.result.current.arrancar("C", "c", "#FF8A3D"));
    });
    act(() => {
      r.result.current.cerrar(k[2], true);
    });
    expect(r.result.current.task?.prompt).toBe("A");
  });

  it("si la previa ya no existe, usa una vecina existente", () => {
    const r = renderHook(() => useTasks());
    const k: number[] = [];
    act(() => {
      k.push(r.result.current.arrancar("A", "a", "#FF8A3D"));
      k.push(r.result.current.arrancar("B", "b", "#FF8A3D"));
      k.push(r.result.current.arrancar("C", "c", "#FF8A3D"));
      r.result.current.seleccionar(k[0]);
      k.push(r.result.current.arrancar("D", "d", "#FF8A3D"));
    });
    act(() => {
      r.result.current.cerrar(k[0]);
    });
    act(() => {
      r.result.current.cerrar(k[3], true);
    });
    expect(r.result.current.task?.prompt).toBe("C");
  });

  it("cerrar con la X (sin rechazo) sigue con la vecina", () => {
    const r = renderHook(() => useTasks());
    const k: number[] = [];
    act(() => {
      k.push(r.result.current.arrancar("A", "a", "#FF8A3D"));
      k.push(r.result.current.arrancar("B", "b", "#FF8A3D"));
      r.result.current.seleccionar(k[0]);
      k.push(r.result.current.arrancar("C", "c", "#FF8A3D"));
    });
    act(() => {
      r.result.current.cerrar(k[2]);
    });
    expect(r.result.current.task?.prompt).toBe("B");
  });
});
