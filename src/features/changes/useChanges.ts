import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { validarEvento } from "../team/useAgentEvents";
import {
  changesErrorMessage,
  changesFile,
  changesHunks,
  changesList,
  type Changes,
  type FileHunks,
  type FileVersions,
} from "./changesApi";

/** Espera tras un `post_tool`/`stop` antes de releer: una ráfaga de ediciones es una sola lectura. */
export const DEBOUNCE_MS = 500;
/** Tope: si los eventos no paran, se relee igual a los 3 s del primero de la ráfaga. */
export const MAX_ESPERA_MS = 3000;

interface ListaGuardada {
  key: string;
  list: Changes | null;
  error: string | null;
}
interface VersionGuardada {
  key: string;
  file: string;
  v: FileVersions | null;
  error: string | null;
  /** Cuántas lecturas de versiones llegaron en total (sube con cada una). */
  n: number;
}

interface HunksGuardados {
  key: string;
  file: string;
  h: FileHunks | null;
  error: string | null;
  n: number;
}

/**
 * Cambios de la tarea (`path` + `slug`) y las dos versiones del archivo elegido.
 * Cada resultado lleva la `key` de lo que se pidió y solo vale si coincide con la actual:
 * una respuesta que llega tarde (otro proyecto, otra tarea, otro archivo) se descarta.
 * La lista se vuelve a leer al montar, al cambiar de tarea, con un `post_tool` o `stop`
 * de `taskId` (con debounce), cuando la tarea termina y con `refrescar`.
 */
export function useChanges(
  path: string | null,
  slug: string | null,
  taskId: string | null,
  terminada = false,
) {
  const key = path !== null && slug !== null ? `${path}\n${slug}` : null;
  const [lista, setLista] = useState<ListaGuardada | null>(null);
  const [version, setVersion] = useState<VersionGuardada | null>(null);
  const [hunks, setHunks] = useState<HunksGuardados | null>(null);
  const [elegido, setElegido] = useState<{ key: string; file: string } | null>(null);
  const [pedido, setPedido] = useState(0);
  const refrescar = useCallback(() => setPedido((n) => n + 1), []);

  // Lista de archivos.
  useEffect(() => {
    if (key === null || path === null || slug === null) return;
    let vivo = true;
    changesList(path, slug).then(
      (list) => {
        if (vivo) setLista({ key, list, error: null });
      },
      (e) => {
        if (!vivo) return;
        const error = changesErrorMessage(e);
        setLista((g) => ({ key, list: g !== null && g.key === key ? g.list : null, error }));
      },
    );
    return () => {
      vivo = false;
    };
  }, [key, path, slug, pedido, terminada]);

  const actual = lista !== null && lista.key === key ? lista : null;
  const files = actual?.list?.files ?? null;
  // El archivo elegido se mantiene mientras siga en la lista; si no, pasa al primero.
  const quedo = files?.find(
    (f) => elegido !== null && elegido.key === key && f.path === elegido.file,
  );
  const seleccionado = quedo?.path ?? files?.[0]?.path ?? null;

  // Versiones del archivo seleccionado. Depende de `lecturaDeLista` (objeto nuevo en cada
  // lectura exitosa): se vuelven a leer siempre que se refresca la lista, sin comparar nada.
  const lecturaDeLista = actual?.list ?? null;
  useEffect(() => {
    if (key === null || path === null || slug === null || seleccionado === null) return;
    if (lecturaDeLista === null) return;
    let vivo = true;
    changesFile(path, slug, seleccionado).then(
      (v) => {
        if (vivo)
          setVersion((g) => ({ key, file: seleccionado, v, error: null, n: (g?.n ?? 0) + 1 }));
      },
      (e) => {
        if (vivo) {
          const error = changesErrorMessage(e);
          setVersion((g) => ({ key, file: seleccionado, v: null, error, n: (g?.n ?? 0) + 1 }));
        }
      },
    );
    return () => {
      vivo = false;
    };
  }, [key, path, slug, seleccionado, lecturaDeLista]);

  // Bloques del archivo seleccionado: se releen junto con las versiones y con la misma regla
  // de descarte. Un diff demasiado grande (`too_large`) se decide entero, como un `whole`.
  useEffect(() => {
    if (key === null || path === null || slug === null || seleccionado === null) return;
    if (lecturaDeLista === null) return;
    let vivo = true;
    changesHunks(path, slug, seleccionado).then(
      (h) => {
        if (vivo)
          setHunks((g) => ({ key, file: seleccionado, h, error: null, n: (g?.n ?? 0) + 1 }));
      },
      (e) => {
        if (!vivo) return;
        const grande = (e as { kind?: unknown } | null)?.kind === "too_large";
        const h: FileHunks | null = grande ? { whole: true, hunks: [] } : null;
        const error = grande ? null : changesErrorMessage(e);
        setHunks((g) => ({ key, file: seleccionado, h, error, n: (g?.n ?? 0) + 1 }));
      },
    );
    return () => {
      vivo = false;
    };
  }, [key, path, slug, seleccionado, lecturaDeLista]);

  // Eventos en vivo de la tarea.
  useEffect(() => {
    if (key === null || !taskId || terminada) return;
    let vivo = true;
    let unlisten: (() => void) | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let tope: ReturnType<typeof setTimeout> | null = null;
    const soltar = () => {
      if (timer !== null) clearTimeout(timer);
      if (tope !== null) clearTimeout(tope);
      timer = tope = null;
    };
    const disparar = () => {
      soltar();
      if (vivo) refrescar();
    };
    listen<unknown>("hook-event", (ev) => {
      const e = validarEvento(ev.payload);
      if (e === null || e.task_id !== taskId) return;
      if (e.kind !== "post_tool" && e.kind !== "stop") return;
      if (timer !== null) clearTimeout(timer);
      timer = setTimeout(disparar, DEBOUNCE_MS);
      tope ??= setTimeout(disparar, MAX_ESPERA_MS);
    }).then(
      (u) => {
        if (vivo) unlisten = u;
        else u(); // se desmontó antes de que `listen` resolviera
      },
      () => {},
    );
    return () => {
      vivo = false;
      soltar();
      unlisten?.();
    };
  }, [key, taskId, terminada, refrescar]);

  const v =
    version !== null && version.key === key && version.file === seleccionado ? version : null;
  const hs = hunks !== null && hunks.key === key && hunks.file === seleccionado ? hunks : null;
  return {
    files,
    truncated: actual?.list?.truncated ?? false,
    /** `undefined` = todavía no se leyó la lista; `null` = la raíz tiene HEAD suelto. */
    rootBranch: actual?.list ? actual.list.root_branch : undefined,
    error: actual?.error ?? null,
    cargando: key !== null && actual === null,
    seleccionado,
    elegir: (file: string) => {
      if (key !== null) setElegido({ key, file });
    },
    versiones: v?.v ?? null,
    /** Cambia con cada lectura nueva de versiones: sirve para resetear el boundary del diff. */
    lecturas: v?.n ?? 0,
    errorVersion: v?.error ?? null,
    /** Bloques del archivo seleccionado; `null` mientras se leen o si falló. */
    hunks: hs?.h ?? null,
    errorHunks: hs?.error ?? null,
    refrescar,
  };
}
