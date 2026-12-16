import { useEffect, useId, useRef, useState } from "react";
import { useFocoDevuelto, useModal } from "../../shared/useModal";
import {
  changesApply,
  changesDiscard,
  changesErrorMessage,
  changesReject,
  limpio,
} from "./changesApi";

interface Props {
  path: string | null;
  slug: string | null;
  /** Archivo seleccionado en la lista: es el que "Rechazar archivo" restaura a la base. */
  archivo: string | null;
  /** Se llama al terminar cada acción (bien o mal): la lista se vuelve a leer. */
  onHecho: () => void;
}

/** Lo que se está por hacer. `archivo` se fija al abrir el diálogo, por si la selección cambia. */
type Pedido = { accion: "rechazar"; archivo: string } | { accion: "aplicar" | "descartar" };

/** Qué quedó hecho en esta tarea: define qué botones siguen sirviendo. */
type Fin = null | "aplicada" | "sin_limpiar" | "descartada";

interface Aviso {
  tipo: "ok" | "aviso" | "error";
  texto: string;
}

function Confirmacion({
  titulo,
  texto,
  etiqueta,
  peligro,
  onCancelar,
  onConfirmar,
}: {
  titulo: string;
  texto: string;
  etiqueta: string;
  peligro: boolean;
  onCancelar: () => void;
  onConfirmar: () => void;
}) {
  const titleId = useId();
  const box = useRef<HTMLDivElement>(null);
  const cancelar = useRef<HTMLButtonElement>(null);
  useFocoDevuelto();
  useModal(box, onCancelar);
  // El foco arranca en Cancelar: un Enter sin querer no confirma nada.
  useEffect(() => cancelar.current?.focus(), []);
  return (
    <div className="dlg-back">
      <div
        ref={box}
        className="dlg"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
      >
        <div className="confirm">
          <h3 id={titleId}>{titulo}</h3>
          <p className="note">{texto}</p>
          <div className="dlgfoot">
            <span className="sp" />
            <button ref={cancelar} type="button" className="btn" onClick={onCancelar}>
              Cancelar
            </button>
            <button
              type="button"
              className={peligro ? "btn danger" : "btn pri"}
              onClick={onConfirmar}
            >
              {etiqueta}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

function textos(p: Pedido): { titulo: string; texto: string; etiqueta: string; peligro: boolean } {
  switch (p.accion) {
    case "rechazar":
      return {
        titulo: `¿Rechazar ${limpio(p.archivo)}?`,
        texto:
          "El archivo vuelve a como está en la base de la tarea y se pierde lo que hizo el agente en él. No hay vuelta atrás.",
        etiqueta: "Rechazar archivo",
        peligro: true,
      };
    case "aplicar":
      return {
        titulo: "¿Aplicar la tarea a la rama actual?",
        texto:
          "Se hace un merge de la tarea en la rama en la que está la raíz del proyecto. Lo que el worktree tenga sin commitear se commitea antes. Después se borran el worktree y la rama de la tarea.",
        etiqueta: "Aplicar",
        peligro: false,
      };
    case "descartar":
      return {
        titulo: "¿Descartar la tarea?",
        texto:
          "Se borran el worktree y la rama de la tarea, con todo lo que hizo el agente. No hay vuelta atrás.",
        etiqueta: "Descartar",
        peligro: true,
      };
  }
}

/**
 * Barra de decisión: rechazar un archivo, aplicar la tarea o descartarla. Las tres acciones
 * piden confirmación y no corren dos a la vez. El front solo manda `path`, `slug` y el
 * archivo tal cual vino de la lista; Rust valida todo.
 */
export function DecisionBar({ path, slug, archivo, onHecho }: Props) {
  const [pedido, setPedido] = useState<Pedido | null>(null);
  const [ocupado, setOcupado] = useState(false);
  const [fin, setFin] = useState<Fin>(null);
  const [aviso, setAviso] = useState<Aviso | null>(null);
  // `ocupado` (estado) se actualiza en el próximo render: dos clics seguidos podrían pasar
  // los dos. La ref cambia al instante y es la que de verdad frena la segunda acción.
  const corriendo = useRef(false);

  const cerrada = fin === "aplicada" || fin === "descartada";
  const bloqueado = path === null || slug === null || ocupado || cerrada;
  // Con el merge hecho pero sin limpiar solo queda Descartar.
  const soloDescartar = bloqueado || fin === "sin_limpiar";

  const ejecutar = async (p: Pedido) => {
    if (corriendo.current || path === null || slug === null) return;
    corriendo.current = true;
    setPedido(null);
    setOcupado(true);
    setAviso(null);
    try {
      if (p.accion === "rechazar") {
        await changesReject(path, slug, p.archivo);
        setAviso({ tipo: "ok", texto: `Archivo rechazado: ${limpio(p.archivo)}.` });
      } else if (p.accion === "descartar") {
        await changesDiscard(path, slug);
        setFin("descartada");
        setAviso({ tipo: "ok", texto: "Tarea descartada: se borraron el worktree y la rama." });
      } else {
        const r = await changesApply(path, slug);
        if (r.cleaned) {
          setFin("aplicada");
          setAviso({
            tipo: "ok",
            texto: "Tarea aplicada a la rama actual. Se borraron el worktree y la rama.",
          });
        } else {
          setFin("sin_limpiar");
          setAviso({
            tipo: "aviso",
            texto:
              "El merge se hizo, pero no se pudieron borrar el worktree y la rama de la tarea. Podés descartarla después.",
          });
        }
      }
    } catch (e) {
      setAviso({ tipo: "error", texto: changesErrorMessage(e, p.accion) });
    } finally {
      corriendo.current = false;
      setOcupado(false);
      onHecho();
    }
  };

  const abrir = (p: Pedido) => {
    if (!corriendo.current) setPedido(p);
  };

  return (
    <div className="decide">
      {aviso !== null && (
        <p
          className={aviso.tipo === "error" ? "dlg-error" : "note"}
          role={aviso.tipo === "error" ? "alert" : "status"}
        >
          {aviso.texto}
        </p>
      )}
      <button
        type="button"
        className="btn"
        disabled={soloDescartar || archivo === null}
        onClick={() => archivo !== null && abrir({ accion: "rechazar", archivo })}
      >
        Rechazar archivo
      </button>
      <div className="row">
        <button
          type="button"
          className="btn"
          disabled={bloqueado}
          onClick={() => abrir({ accion: "descartar" })}
        >
          Descartar worktree
        </button>
        <button
          type="button"
          className="btn pri"
          disabled={soloDescartar}
          onClick={() => abrir({ accion: "aplicar" })}
        >
          Aplicar a la rama actual
        </button>
      </div>
      <div className="hint">
        <kbd>J</kbd> <kbd>K</kbd> moverse entre archivos
      </div>
      {pedido !== null && (
        <Confirmacion
          {...textos(pedido)}
          onCancelar={() => setPedido(null)}
          onConfirmar={() => void ejecutar(pedido)}
        />
      )}
    </div>
  );
}
