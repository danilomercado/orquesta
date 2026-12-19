import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Decision } from "../changes/DecisionBar";
import type { Hallazgos } from "../audit/auditApi";

/** Tope de tareas vivas a la vez en la app. Lo aplica Rust; acá solo se muestra. */
export const MAX_VIVAS = 3;

/** Auditoría de una tarea (no se persiste). Una nueva reemplaza a la anterior. */
export interface Auditoria {
  /** Cuenta las auditorías de la tarea: remonta la terminal del auditor con cada una. */
  n: number;
  auditId: string;
  /** Id en los eventos (`a-N`); llega cuando `audit_start` responde. */
  taskId: string | null;
  /** Id de la terminal del auditor (`pty_close` la cierra); llega con `audit_start`. */
  ptyId: string | null;
  /** `error`: Rust no la dejó arrancar (el mensaje fijo está en `error`). */
  estado: "corriendo" | "terminada" | "error";
  /** Observaciones del último `audit-findings`; `null` si no llegó ninguno. */
  hallazgos: Hallazgos | null;
  /** Aviso fijo cuando llegó una respuesta sin informe después de uno válido (se conserva el válido). */
  aviso: string | null;
  error: string | null;
  /** La terminal se cerró desde afuera ("Terminar auditoría"): la terminal no recibe `Exit`. */
  cerrada?: boolean;
}

export const AVISO_SIN_INFORME =
  "La última respuesta del auditor no trae un informe; ver en la terminal.";

function conservar(a: Auditoria, nuevo: Hallazgos): Pick<Auditoria, "hallazgos" | "aviso"> {
  if (a.hallazgos?.estado === "ok" && nuevo.estado === "invalido")
    return { hallazgos: a.hallazgos, aviso: AVISO_SIN_INFORME };
  return { hallazgos: nuevo, aviso: null };
}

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
  auditoria: Auditoria | null;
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
  // La selección vigente (síncrona) y la que había antes de arrancar cada tarea.
  const selRef = useRef<number | null>(null);
  const previas = useRef(new Map<number, number | null>());
  // La lista más reciente, leída sin depender del render (ver `cerrar`).
  const ultimas = useRef<Task[]>(tasks);
  useEffect(() => {
    ultimas.current = tasks;
  });
  const elegir = useCallback((key: number | null) => {
    selRef.current = key;
    setSeleccionada(key);
  }, []);

  // Una tarea que no pudo arrancar no tiene terminal ni worktree: la nueva la reemplaza.
  const arrancar = useCallback(
    (prompt: string, devId: string, color: string) => {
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
        auditoria: null,
      };
      // Las tareas en error se descartan: sus entradas de `previas` también.
      for (const t of ultimas.current) if (t.estado === "error") previas.current.delete(t.key);
      setTasks((ts) => [...ts.filter((t) => t.estado !== "error"), nueva]);
      previas.current.set(key, selRef.current);
      elegir(key);
      return key;
    },
    [elegir],
  );

  const cambiar = useCallback(
    (key: number, parche: Partial<Task>) =>
      setTasks((ts) =>
        ts.some((t) => t.key === key)
          ? ts.map((t) => (t.key === key ? { ...t, ...parche } : t))
          : ts,
      ),
    [],
  );

  // Arranca una auditoría de la tarea `key` (reemplaza la anterior). No hace nada si la tarea
  // no está o ya tiene una corriendo: Rust es la barrera real, esto evita el doble clic.
  const auditar = useCallback(
    (key: number, auditId: string) =>
      setTasks((ts) =>
        ts.map((t) =>
          t.key !== key || t.auditoria?.estado === "corriendo"
            ? t
            : {
                ...t,
                auditoria: {
                  n: (t.auditoria?.n ?? 0) + 1,
                  auditId,
                  taskId: null,
                  ptyId: null,
                  estado: "corriendo",
                  hallazgos: null,
                  aviso: null,
                  error: null,
                },
              },
        ),
      ),
    [],
  );

  // Cambia la auditoría `n` de la tarea `key`; lo que llegue de una auditoría anterior
  // (reemplazada) o de una tarea cerrada se descarta.
  const cambiarAuditoria = useCallback(
    (key: number, n: number, parche: Partial<Auditoria>) =>
      setTasks((ts) =>
        ts.map((t) =>
          t.key === key && t.auditoria?.n === n
            ? { ...t, auditoria: { ...t.auditoria, ...parche } }
            : t,
        ),
      ),
    [],
  );

  // Observaciones de la auditoría con ese `taskId`; si ninguna tarea abierta lo tiene, se ignoran.
  // Un informe `invalido` que llega cuando ya hay uno `ok` no lo pisa: se conserva y se avisa.
  // Un `ok` nuevo reemplaza al anterior y limpia el aviso.
  const recibirHallazgos = useCallback(
    (taskId: string, hallazgos: Hallazgos) =>
      setTasks((ts) =>
        ts.some((t) => t.auditoria?.taskId === taskId)
          ? ts.map((t) =>
              t.auditoria?.taskId === taskId
                ? { ...t, auditoria: { ...t.auditoria, ...conservar(t.auditoria, hallazgos) } }
                : t,
            )
          : ts,
      ),
    [],
  );

  // Quita una tarea de la lista y dice si estaba. Si era la seleccionada pasa a la vecina (la
  // siguiente, si no la anterior) o a ninguna; cerrar otra no cambia la selección. Lee la lista
  // por una ref porque `Terminal` llama a `launch` una sola vez, con el `cerrar` del render en
  // que nació la tarea: con la lista de ese momento no encontraría las que llegaron después.
  // Con `rechazo` (el arranque fue rechazado) vuelve a la que estaba elegida antes de arrancar,
  // si todavía existe; si no, la regla de la vecina.
  const cerrar = useCallback((key: number, rechazo = false): boolean => {
    const ts = ultimas.current;
    const i = ts.findIndex((t) => t.key === key);
    if (i < 0) return false;
    const resto = ts.filter((t) => t.key !== key);
    ultimas.current = resto;
    setTasks((actuales) => actuales.filter((t) => t.key !== key));
    const previa = previas.current.get(key);
    previas.current.delete(key);
    const vuelve = rechazo && previa != null && resto.some((t) => t.key === previa);
    const vecina = (resto[i] ?? resto[i - 1])?.key ?? null;
    const nueva = selRef.current === key ? (vuelve ? previa : vecina) : selRef.current;
    selRef.current = nueva;
    setSeleccionada(nueva);
    return true;
  }, []);

  const cerrarTodas = useCallback(() => {
    ultimas.current = [];
    setTasks([]);
    previas.current.clear();
    elegir(null);
  }, [elegir]);

  const task = tasks.find((t) => t.key === seleccionada) ?? null;
  // Una auditoría corriendo también es un proceso vivo: cambiar de proyecto lo cerraría.
  const algunaViva = tasks.some(
    (t) => t.estado === "corriendo" || t.auditoria?.estado === "corriendo",
  );
  const cantidadVivas = tasks.filter((t) => t.estado === "corriendo").length;
  // Agentes con una tarea corriendo: no se pueden volver a elegir hasta que termine.
  const ocupados = useMemo(
    () => new Set(tasks.filter((t) => t.estado === "corriendo").map((t) => t.devId)),
    [tasks],
  );

  return {
    tasks,
    task,
    seleccionar: elegir,
    arrancar,
    cambiar,
    auditar,
    cambiarAuditoria,
    recibirHallazgos,
    cerrar,
    cerrarTodas,
    algunaViva,
    cantidadVivas,
    ocupados,
  };
}
