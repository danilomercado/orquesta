import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";
import { validarHallazgos, type Hallazgos } from "./auditApi";

/**
 * Escucha `audit-findings` mientras haya alguna auditoría con id (`a-N`). Se ignora lo que no
 * tiene la forma esperada y lo de un id que ninguna tarea abierta tiene (`ids` al día en cada
 * render, sin re-suscribirse). La observación sube tal cual; no se guarda texto crudo.
 */
export function useAuditFindings(
  ids: readonly string[],
  alRecibir: (taskId: string, h: Hallazgos) => void,
) {
  const vivos = useRef<ReadonlySet<string>>(new Set());
  const cb = useRef(alRecibir);
  useEffect(() => {
    vivos.current = new Set(ids);
    cb.current = alRecibir;
  });
  const hay = ids.length > 0;
  useEffect(() => {
    if (!hay) return;
    let vivo = true;
    let unlisten: (() => void) | null = null;
    listen<unknown>("audit-findings", (ev) => {
      const r = validarHallazgos(ev.payload);
      if (r === null || !vivos.current.has(r.taskId)) return;
      cb.current(r.taskId, r.hallazgos);
    }).then(
      (u) => {
        if (vivo) unlisten = u;
        else u();
      },
      () => {},
    );
    return () => {
      vivo = false;
      unlisten?.();
    };
  }, [hay]);
}
