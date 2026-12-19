import { useRef, useState } from "react";
import {
  changesErrorMessage,
  changesRejectHunk,
  limpio,
  type FileHunks,
  type Hunk,
} from "./changesApi";
import { ENTERO } from "./decisiones";

interface Aviso {
  tipo: "aviso" | "ok" | "error";
  texto: string;
}

/**
 * Rechazo de un bloque: sin diálogo (se avisa en pantalla) y de a uno por vez. La ref frena
 * el segundo clic al instante (el estado se actualiza recién en el próximo render). Al
 * terminar, bien o mal, avisa para que se relean la lista y los bloques.
 */
export function useRechazarBloque(
  path: string | null,
  slug: string | null,
  onEnCurso: (enCurso: boolean) => void,
  onHecho: () => void,
) {
  const [ocupado, setOcupado] = useState(false);
  const [aviso, setAviso] = useState<Aviso | null>(null);
  const corriendo = useRef(false);
  const rechazar = async (file: string, hunkId: string, n: number) => {
    if (corriendo.current || path === null || slug === null) return;
    corriendo.current = true;
    onEnCurso(true);
    setOcupado(true);
    setAviso({ tipo: "aviso", texto: `Rechazando el bloque ${n}…` });
    try {
      await changesRejectHunk(path, slug, file, hunkId);
      setAviso({
        tipo: "ok",
        texto: `Bloque ${n} rechazado: se revirtió en ${limpio(file)}. No hay vuelta atrás.`,
      });
    } catch (e) {
      setAviso({ tipo: "error", texto: changesErrorMessage(e, "rechazar_bloque") });
    } finally {
      corriendo.current = false;
      setOcupado(false);
      onEnCurso(false);
      onHecho();
    }
  };
  return { rechazar, ocupado, aviso };
}

/** `@@ −a,b +c,d @@ fn`, como en el prototipo. */
export function cabecera(h: Hunk): string {
  const fn = h.fn !== null && h.fn !== "" ? ` ${limpio(h.fn)}` : "";
  return `@@ −${h.old_start},${h.old_lines} +${h.new_start},${h.new_lines} @@${fn}`;
}

interface Props {
  path: string | null;
  slug: string | null;
  archivo: string | null;
  /** `null` mientras se leen o si falló (`error`). */
  hunks: FileHunks | null;
  error: string | null;
  aceptados: readonly string[];
  /** Tarea viva, auditando, cerrada o con otra acción en curso. */
  deshabilitado: boolean;
  onAlternar: (id: string) => void;
  onAceptarTodo: () => void;
  /** Rechazar un archivo de un solo bloque: abre el diálogo de "Rechazar archivo". */
  onRechazarArchivo: () => void;
  onIr: (linea: number) => void;
  onEnCurso: (enCurso: boolean) => void;
  onHecho: () => void;
}

/**
 * Tarjetas de los bloques del archivo elegido: Aceptar (alterna), Rechazar e "Ir al bloque".
 * Un archivo de un solo bloque (`whole`) es una tarjeta cuyo Rechazar es "Rechazar archivo".
 */
export function BloquesDiff({
  path,
  slug,
  archivo,
  hunks,
  error,
  aceptados,
  deshabilitado,
  onAlternar,
  onAceptarTodo,
  onRechazarArchivo,
  onIr,
  onEnCurso,
  onHecho,
}: Props) {
  const { rechazar, ocupado, aviso } = useRechazarBloque(path, slug, onEnCurso, onHecho);
  const apagado = deshabilitado || ocupado;
  const lista = hunks?.hunks ?? [];
  const total = hunks?.whole ? 1 : lista.length;
  const todos = total > 0 && aceptados.length === total;
  return (
    <section className="bloques" aria-label="Bloques del archivo">
      <div className="bloques-head">
        <span className="bloques-n">
          {hunks === null || archivo === null
            ? "Bloques"
            : hunks.whole
              ? "Archivo entero"
              : `${total} ${total === 1 ? "bloque" : "bloques"}`}
        </span>
        {total > 1 && (
          <button
            type="button"
            className="btn sm"
            disabled={apagado || todos}
            onClick={onAceptarTodo}
          >
            Aceptar todo el archivo
          </button>
        )}
        <p
          className={`bloques-aviso ${aviso?.tipo ?? ""}`}
          role="status"
          aria-live={aviso?.tipo === "error" ? "assertive" : "polite"}
        >
          {aviso?.texto ?? ""}
        </p>
      </div>
      {error !== null && (
        <p className="bloques-aviso error" role="alert">
          {error}
        </p>
      )}
      {hunks?.whole === true && (
        <ul className="bloques-lista">
          <li className="hunk">
            <span className="hh-txt">Un solo bloque: se acepta o se rechaza todo el archivo.</span>
            <Chip aceptado={aceptados.includes(ENTERO)} />
            <div className="acts">
              <AceptarBtn
                etiqueta="Aceptar el archivo"
                aceptado={aceptados.includes(ENTERO)}
                apagado={apagado}
                onClick={() => onAlternar(ENTERO)}
              />
              <button
                type="button"
                className="btn sm"
                disabled={apagado}
                aria-label="Rechazar el archivo"
                onClick={onRechazarArchivo}
              >
                Rechazar
              </button>
            </div>
          </li>
        </ul>
      )}
      {hunks?.whole === false && archivo !== null && (
        <ol className="bloques-lista">
          {lista.map((h, i) => {
            const n = i + 1;
            const ok = aceptados.includes(h.id);
            return (
              <li className="hunk" key={h.id} aria-label={`Bloque ${n} de ${total}`}>
                <span className="hh-txt">
                  <b>{n}</b> <code>{cabecera(h)}</code>
                </span>
                <Chip aceptado={ok} />
                <div className="acts">
                  <button
                    type="button"
                    className="btn sm"
                    aria-label={`Ir al bloque ${n}`}
                    onClick={() => onIr(Math.max(1, h.new_start))}
                  >
                    Ir al bloque
                  </button>
                  <AceptarBtn
                    etiqueta={`Aceptar el bloque ${n}`}
                    aceptado={ok}
                    apagado={apagado}
                    onClick={() => onAlternar(h.id)}
                  />
                  <button
                    type="button"
                    className="btn sm"
                    disabled={apagado}
                    aria-label={`Rechazar el bloque ${n}`}
                    onClick={() => void rechazar(archivo, h.id, n)}
                  >
                    Rechazar
                  </button>
                </div>
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}

function Chip({ aceptado }: { aceptado: boolean }) {
  return aceptado ? (
    <span className="chip ok">Aceptado</span>
  ) : (
    <span className="chip">Sin decidir</span>
  );
}

function AceptarBtn({
  etiqueta,
  aceptado,
  apagado,
  onClick,
}: {
  etiqueta: string;
  aceptado: boolean;
  apagado: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className="btn sm"
      aria-label={etiqueta}
      aria-pressed={aceptado}
      disabled={apagado}
      onClick={onClick}
    >
      Aceptar
    </button>
  );
}
