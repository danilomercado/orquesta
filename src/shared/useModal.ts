import { useEffect, useRef, type MouseEvent, type RefObject } from "react";

/**
 * Comportamiento común de los diálogos modales: Escape cancela y Tab queda dentro de la caja.
 * Se escucha en `document`: vale aunque el foco haya caído a <body>. `onCancelar` debe ser
 * estable (o el efecto se vuelve a enganchar en cada render).
 */
export function useModal(box: RefObject<HTMLDivElement | null>, onCancelar: () => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onCancelar();
      } else if (e.key === "Tab" && box.current) {
        const items = [
          ...box.current.querySelectorAll<HTMLElement>(
            "input:not(:disabled),select,textarea,button:not(:disabled)",
          ),
        ];
        if (items.length === 0) return;
        const first = items[0];
        const last = items[items.length - 1];
        const activo = document.activeElement;
        const dentro = box.current.contains(activo);
        const enBorde = e.shiftKey
          ? !dentro || activo === first || activo === box.current
          : !dentro || activo === last;
        if (enBorde) {
          e.preventDefault();
          (e.shiftKey ? last : first).focus();
        }
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [box, onCancelar]);
}

/** Guarda quién tenía el foco al abrir y se lo devuelve al cerrar (si sigue en pantalla). */
export function useFocoDevuelto() {
  const opener = useRef<Element | null>(document.activeElement);
  useEffect(() => {
    const volver = opener.current;
    return () => {
      if (volver instanceof HTMLElement && volver.isConnected) volver.focus();
    };
  }, []);
}

/**
 * `mousedown` del fondo oscuro: sin `preventDefault` el navegador manda el foco a <body>
 * (fuera del diálogo); con él, el foco se queda en la caja.
 */
export function alPresionarFondo(
  e: MouseEvent<HTMLDivElement>,
  box: RefObject<HTMLDivElement | null>,
) {
  if (e.target === e.currentTarget) {
    e.preventDefault();
    box.current?.focus();
  }
}
