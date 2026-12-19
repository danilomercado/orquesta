import { useEffect, useRef } from "react";
import type { ChangedFile, Status } from "./changesApi";
import type { MarcaArchivo } from "./decisiones";

const LETRA: Record<Status, string> = { added: "A", modified: "M", deleted: "D" };
const NOMBRE: Record<Status, string> = {
  added: "agregado",
  modified: "modificado",
  deleted: "borrado",
};

interface Props {
  files: ChangedFile[] | null;
  seleccionado: string | null;
  truncated: boolean;
  error: string | null;
  cargando: boolean;
  onElegir: (path: string) => void;
  onRefrescar: () => void;
  /** Mientras corre una acción de la barra, "Actualizar" espera. */
  refrescarApagado?: boolean;
  /** Estado de decisión de un archivo: si no llega, la lista no muestra marcas. */
  marcaDe?: (path: string) => MarcaArchivo;
}

const MARCA: Record<MarcaArchivo, { clase: string; texto: string }> = {
  sin_abrir: { clase: "", texto: "sin abrir" },
  pendiente: { clase: "pend", texto: "bloques por decidir" },
  aceptado: { clase: "done", texto: "todo aceptado" },
};

/** ¿El foco está donde se escribe (input, textarea, select, contenteditable, y los contenedores de Monaco y xterm)? */
function escribiendo(t: EventTarget | null): boolean {
  return (
    t instanceof Element &&
    t.closest("input, textarea, select, [contenteditable], .monaco-editor, .xterm") !== null
  );
}

/** Lista de archivos cambiados. J (siguiente) y K (anterior) la recorren desde cualquier lado. */
export function ChangesList({
  files,
  seleccionado,
  truncated,
  error,
  cargando,
  onElegir,
  onRefrescar,
  refrescarApagado = false,
  marcaDe,
}: Props) {
  const lista = files ?? [];
  const idx = lista.findIndex((f) => f.path === seleccionado);
  const ahora = useRef({ lista, idx, onElegir });
  useEffect(() => {
    ahora.current = { lista, idx, onElegir };
  });

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "j" && e.key !== "k" && e.key !== "J" && e.key !== "K") return;
      if (e.ctrlKey || e.altKey || e.metaKey || escribiendo(e.target)) return;
      if (document.querySelector('[role="dialog"], dialog[open]') !== null) return;
      const { lista, idx, onElegir } = ahora.current;
      const sig = Math.min(
        lista.length - 1,
        Math.max(0, idx + (e.key.toLowerCase() === "j" ? 1 : -1)),
      );
      if (lista.length > 0 && sig !== idx) onElegir(lista[sig].path);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <>
      <div className="files-list" role="listbox" aria-label="Archivos cambiados">
        {lista.map((f) => {
          const carpeta = f.path.includes("/") ? f.path.slice(0, f.path.lastIndexOf("/") + 1) : "";
          return (
            <button
              type="button"
              role="option"
              className="file"
              key={f.path}
              aria-selected={f.path === seleccionado}
              onClick={() => onElegir(f.path)}
              title={f.path}
            >
              {marcaDe && (
                <span
                  className={`mk ${MARCA[marcaDe(f.path)].clase}`}
                  role="img"
                  aria-label={MARCA[marcaDe(f.path)].texto}
                />
              )}
              <span className={`st st-${f.status}`} aria-label={NOMBRE[f.status]}>
                {LETRA[f.status]}
              </span>
              <span className="nm">
                <span className="dir">{carpeta}</span>
                {f.path.slice(carpeta.length)}
              </span>
              <span className="n">
                {f.binary ? (
                  "bin"
                ) : (
                  <>
                    {f.additions !== null && <span className="add">+{f.additions}</span>}
                    {f.deletions !== null && <span className="del">−{f.deletions}</span>}
                  </>
                )}
              </span>
            </button>
          );
        })}
      </div>
      {error !== null && (
        <p className="files-note" role="alert">
          {error}
        </p>
      )}
      {error === null && cargando && <p className="files-note">Leyendo cambios…</p>}
      {error === null && !cargando && lista.length === 0 && (
        <p className="files-note">Sin cambios todavía.</p>
      )}
      {truncated && <p className="files-note">Se muestran los primeros 2000 archivos.</p>}
      <button
        type="button"
        className="btn files-refresh"
        disabled={refrescarApagado}
        onClick={onRefrescar}
      >
        Actualizar
      </button>
    </>
  );
}
