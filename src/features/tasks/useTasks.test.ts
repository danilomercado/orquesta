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

const H = { estado: "ok" as const, observaciones: [], descartadas: 0 };
const dos = () => {
  const r = renderHook(() => useTasks());
  let k1 = 0;
  let k2 = 0;
  act(() => {
    k1 = r.result.current.arrancar("uno", "a", "#FF8A3D");
    k2 = r.result.current.arrancar("dos", "b", "#FF8A3D");
  });
  return { ...r, k1, k2 };
};

describe("auditoría por tarea", () => {
  it("auditar crea la auditoría solo en su tarea y cuenta como viva", () => {
    const { result, k1 } = dos();
    act(() => result.current.cambiar(k1, { estado: "terminada" }));
    act(() => result.current.cambiar(result.current.tasks[1].key, { estado: "terminada" }));
    expect(result.current.algunaViva).toBe(false);
    act(() => result.current.auditar(k1, "x"));
    const [a, b] = result.current.tasks;
    expect(a.auditoria).toMatchObject({ n: 1, auditId: "x", estado: "corriendo", taskId: null });
    expect(b.auditoria).toBeNull();
    expect(result.current.algunaViva).toBe(true);
    expect(result.current.cantidadVivas).toBe(0);
  });

  it("no se vuelve a auditar con una corriendo; al terminar, la nueva reemplaza todo", () => {
    const { result, k1 } = dos();
    act(() => result.current.auditar(k1, "x"));
    act(() => result.current.cambiarAuditoria(k1, 1, { taskId: "a-1" }));
    act(() => result.current.recibirHallazgos("a-1", H));
    act(() => result.current.auditar(k1, "y"));
    expect(result.current.tasks[0].auditoria).toMatchObject({ n: 1, auditId: "x" });
    act(() => result.current.cambiarAuditoria(k1, 1, { estado: "terminada" }));
    act(() => result.current.auditar(k1, "y"));
    expect(result.current.tasks[0].auditoria).toEqual({
      n: 2,
      auditId: "y",
      taskId: null,
      ptyId: null,
      aviso: null,
      estado: "corriendo",
      hallazgos: null,
      error: null,
    });
  });

  it("lo que llega de una auditoría vieja o de otra tarea se descarta", () => {
    const { result, k1 } = dos();
    act(() => result.current.auditar(k1, "x"));
    act(() => result.current.cambiarAuditoria(k1, 1, { estado: "terminada" }));
    act(() => result.current.auditar(k1, "x"));
    const antes = result.current.tasks;
    act(() => result.current.cambiarAuditoria(k1, 1, { estado: "error" }));
    act(() => result.current.cambiarAuditoria(999, 2, { estado: "error" }));
    expect(result.current.tasks[0].auditoria?.estado).toBe("corriendo");
    expect(result.current.tasks).toEqual(antes);
  });

  it("recibirHallazgos solo toca la tarea con ese taskId; uno desconocido se ignora", () => {
    const { result, k1, k2 } = dos();
    act(() => result.current.auditar(k1, "x"));
    act(() => result.current.auditar(k2, "y"));
    act(() => result.current.cambiarAuditoria(k1, 1, { taskId: "a-1" }));
    act(() => result.current.cambiarAuditoria(k2, 1, { taskId: "a-2" }));
    const antes = result.current.tasks;
    act(() => result.current.recibirHallazgos("a-9", H));
    expect(result.current.tasks).toBe(antes);
    act(() => result.current.recibirHallazgos("a-2", H));
    expect(result.current.tasks.map((t) => t.auditoria?.hallazgos)).toEqual([null, H]);
  });
});

describe("un informe inválido no pisa uno válido", () => {
  const INV = { estado: "invalido" as const, observaciones: [], descartadas: 0 };
  const H2 = { ...H, descartadas: 3 };
  const lista = () => {
    const { result, k1 } = dos();
    act(() => result.current.auditar(k1, "x"));
    act(() => result.current.cambiarAuditoria(k1, 1, { taskId: "a-1" }));
    return result;
  };

  it("ok y después inválido: se conservan las observaciones y hay aviso", () => {
    const r = lista();
    act(() => r.current.recibirHallazgos("a-1", H));
    act(() => r.current.recibirHallazgos("a-1", INV));
    expect(r.current.tasks[0].auditoria?.hallazgos).toBe(H);
    expect(r.current.tasks[0].auditoria?.aviso).toBe(
      "La última respuesta del auditor no trae un informe; ver en la terminal.",
    );
  });

  it("un ok nuevo reemplaza al anterior y limpia el aviso", () => {
    const r = lista();
    act(() => r.current.recibirHallazgos("a-1", H));
    act(() => r.current.recibirHallazgos("a-1", INV));
    act(() => r.current.recibirHallazgos("a-1", H2));
    expect(r.current.tasks[0].auditoria?.hallazgos).toBe(H2);
    expect(r.current.tasks[0].auditoria?.aviso).toBeNull();
  });

  it("inválido sin ok previo se guarda sin aviso; re-auditar empieza de cero", () => {
    const r = lista();
    act(() => r.current.recibirHallazgos("a-1", INV));
    expect(r.current.tasks[0].auditoria).toMatchObject({ hallazgos: INV, aviso: null });
    act(() => r.current.recibirHallazgos("a-1", H));
    act(() => r.current.recibirHallazgos("a-1", INV));
    act(() => r.current.cambiarAuditoria(r.current.tasks[0].key, 1, { estado: "terminada" }));
    act(() => r.current.auditar(r.current.tasks[0].key, "x"));
    expect(r.current.tasks[0].auditoria).toMatchObject({ n: 2, hallazgos: null, aviso: null });
  });
});
