import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Decision } from "../changes/DecisionBar";

/** Tope de tareas vivas a la vez en la app. Lo aplica Rust; acá solo se muestra. */
export const MAX_VIVAS = 3;

/** Tarea de la sesión. `slug` y `taskId` llegan cuando `task_start` responde. */
export interface Task {
  key: number;
  prompt: string;
  devId: string;
  /** Color del agente al arrancar (para la pestaña). */
  color: string;
  slug: string | null;
  taskId: string | null;
  estado: "corriendo" | "error" | "terminada";
  /** Cómo se resolvió: con el worktree ya borrado, la lista de cambios no tiene qué mostrar. */
  decision: Decision | null;
  /** Se hizo el merge pero no se pudo limpiar: la barra de decisión solo deja Descartar. */
  sinLimpiar: boolean;
  /** Contador de "Actualizar" manuales de ESTA tarea (el bloqueo de raíz dudosa lo compara). */
  manual: number;
  /** Valor de `manual` al que la raíz quedó dudosa (`root_dirty_after_error`), si pasó. */
  raizEn: number | null;
}

/**
 * Lista de tareas de la sesión (no se persisten) y cuál se está viendo. Cada tarea se
 * identifica por su `key` local: los cambios de estado que llegan tarde se aplican solo si
 * la tarea sigue en la lista.
 */
export function useTasks() {
  const [tasks, setTasks] = useState<Task[]>([]);
  const [seleccionada, setSeleccionada] = useState<number | null>(null);
  const nextKey = useRef(1);

  // Una tarea que no pudo arrancar no tiene terminal ni worktree: la nueva la reemplaza.
  const arrancar = useCallback((prompt: string, devId: string, color: string) => {
    const key = nextKey.current++;
    const nueva: Task = {
      key,
      prompt,
      devId,
      color,
      slug: null,
      taskId: null,
      estado: "corriendo",
      decision: null,
      sinLimpiar: false,
      manual: 0,
      raizEn: null,
    };
    setTasks((ts) => [...ts.filter((t) => t.estado !== "error"), nueva]);
    setSeleccionada(key);
    return key;
  }, []);

  const cambiar = useCallback(
    (key: number, parche: Partial<Task>) =>
      setTasks((ts) =>
        ts.some((t) => t.key === key)
          ? ts.map((t) => (t.key === key ? { ...t, ...parche } : t))
          : ts,
      ),
    [],
  );

  // Quita una tarea de la lista y dice si estaba. Si era la seleccionada pasa a la vecina (la
  // siguiente, si no la anterior) o a ninguna; cerrar otra no cambia la selección. Lee la lista
  // por una ref porque `Terminal` llama a `launch` una sola vez, con el `cerrar` del render en
  // que nació la tarea: con la lista de ese momento no encontraría las que llegaron después.
  const ultimas = useRef<Task[]>(tasks);
  useEffect(() => {
    ultimas.current = tasks;
  });
  const cerrar = useCallback((key: number): boolean => {
    const ts = ultimas.current;
    const i = ts.findIndex((t) => t.key === key);
    if (i < 0) return false;
    const resto = ts.filter((t) => t.key !== key);
    ultimas.current = resto;
    setTasks((actuales) => actuales.filter((t) => t.key !== key));
    setSeleccionada((sel) => (sel === key ? ((resto[i] ?? resto[i - 1])?.key ?? null) : sel));
    return true;
  }, []);

  const cerrarTodas = useCallback(() => {
    ultimas.current = [];
    setTasks([]);
    setSeleccionada(null);
  }, []);

  const task = tasks.find((t) => t.key === seleccionada) ?? null;
  const algunaViva = tasks.some((t) => t.estado === "corriendo");
  const cantidadVivas = tasks.filter((t) => t.estado === "corriendo").length;
  // Agentes con una tarea corriendo: no se pueden volver a elegir hasta que termine.
  const ocupados = useMemo(
    () => new Set(tasks.filter((t) => t.estado === "corriendo").map((t) => t.devId)),
    [tasks],
  );

  return {
    tasks,
    task,
    seleccionar: setSeleccionada,
    arrancar,
    cambiar,
    cerrar,
    cerrarTodas,
    algunaViva,
    cantidadVivas,
    ocupados,
  };
}
