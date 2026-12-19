import { useEffect, useId, useRef, useState } from "react";
import type { TeamMember } from "../team/teamApi";
import { auditStop } from "../audit/auditApi";
import { useFocoDevuelto, useModal } from "../../shared/useModal";
import {
  changesApply,
  changesDiscard,
  changesErrorMessage,
  changesReject,
  limpio,
} from "./changesApi";

/** Lo que se está por hacer. `archivo` se fija al abrir el diálogo, por si la selección cambia. */
type Pedido =
  | { accion: "rechazar"; archivo: string }
  | { accion: "aplicar"; rama: string }
  | { accion: "descartar" };

/** Qué quedó hecho en esta tarea: define qué botones siguen sirviendo. */
type Fin = null | "aplicada" | "sin_limpiar" | "descartada";

interface Aviso {
  tipo: "ok" | "aviso" | "error" | "fuerte";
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
        titulo: `¿Aplicar la tarea a ${limpio(p.rama)}?`,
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
 * Tras un merge sin limpiar, o con la raíz dudosa tras un error (hasta el próximo "Actualizar"
 * manual), solo queda Descartar. Lo usan la barra y las tarjetas de bloque: una sola regla.
 */
export const soloDescartarTarea = (sinLimpiar: boolean, raizEn: number | null, manual: number) =>
  sinLimpiar || (raizEn !== null && raizEn === manual);

/** Cómo terminó la tarea para la pantalla: la lista deja de leerse porque el worktree ya no está. */
export type Decision = "aplicada" | "descartada";

interface Props {
  path: string | null;
  slug: string | null;
  /** Archivo seleccionado en la lista: es el que "Rechazar archivo" restaura a la base. */
  archivo: string | null;
  /**
   * Rama actual de la raíz tal cual la mandó Rust (`root_branch`): `undefined` = aún sin leer,
   * `null` = HEAD suelto (no hay dónde aplicar).
   */
  rama?: string | null;
  /** La lista de cambios se está leyendo por primera vez (todavía no hay `rama`). */
  cargando?: boolean;
  /** La tarea sigue corriendo: las tres acciones esperan (Rust también lo frena con `busy`). */
  tareaViva?: boolean;
  /** Cuenta los "Actualizar" que hace Danilo a mano (no los refrescos automáticos). */
  refrescoManual?: number;
  /** El desarrollo de la tarea terminó (su proceso salió): recién ahí se puede auditar. */
  terminada?: boolean;
  /** Miembros del equipo que auditan: uno = botón directo; varios = menú para elegir. */
  auditores?: readonly Pick<TeamMember, "id" | "name">[];
  /** Hay una auditoría corriendo en esta tarea: aplicar, descartar y rechazar esperan. */
  auditando?: boolean;
  /** Id de la terminal del auditor (la que `audit_start` abrió); `null` si todavía no llegó. */
  auditoriaPty?: string | null;
  /** Ya llegó algún informe (`audit-findings`) de la auditoría en curso. */
  conInforme?: boolean;
  /** La auditoría se terminó desde el botón (la terminal ya se mandó a cerrar). */
  onAuditoriaTerminada?: () => void;
  /** Ya hubo una auditoría de esta tarea (el botón dice "Auditar de nuevo"). */
  auditada?: boolean;
  /** Danilo pidió auditar con ese miembro (Rust valida todo y puede rechazarlo). */
  onAuditar?: (auditId: string) => void;
  /** La tarea ya se resolvió (aplicada o descartada): ningún botón sirve. */
  decision?: Decision | null;
  /** Lo que la barra recordaba de esta tarea al montarse (vive en `App`, por tarea). */
  inicial?: { sinLimpiar: boolean; raizEn: number | null };
  /** Avisa lo que la barra tiene que recordar si se desmonta (cambio de pestaña). */
  onRecordar?: (r: { sinLimpiar?: boolean; raizEn?: number | null }) => void;
  /**
   * Contador de pedidos de "Rechazar archivo" desde otro lado de la pantalla (la tarjeta de
   * un archivo de un solo bloque): cada vez que sube, se abre el mismo diálogo.
   */
  solicitudRechazo?: number;
  /** Otra acción de la pantalla (rechazar un bloque) está corriendo: las tres acciones esperan. */
  otraAccion?: boolean;
  /** Todo decidido y al menos un bloque aceptado: sin esto "Aplicar" espera. */
  puedeAplicar?: boolean;
  /** Se llama al terminar cada acción (bien o mal): la lista se vuelve a leer. */
  onHecho: () => void;
  /** Sube a `App` si hay una acción corriendo: mientras dure no se cambia de proyecto ni de tarea. */
  onEnCurso: (enCurso: boolean) => void;
  /** Aplicada o descartada por completo: la tarea terminó. */
  onFin: (d: Decision) => void;
}

/**
 * Barra de decisión: rechazar un archivo, aplicar la tarea o descartarla. Las tres acciones
 * piden confirmación y no corren dos a la vez. El front solo manda `path`, `slug` y el
 * archivo tal cual vino de la lista; Rust valida todo.
 */
export function DecisionBar({
  path,
  slug,
  archivo,
  rama,
  cargando = false,
  tareaViva = false,
  refrescoManual = 0,
  terminada = false,
  auditores = [],
  auditando = false,
  auditoriaPty = null,
  conInforme = false,
  onAuditoriaTerminada,
  auditada = false,
  onAuditar,
  decision = null,
  solicitudRechazo = 0,
  puedeAplicar = true,
  otraAccion = false,
  inicial,
  onRecordar,
  onHecho,
  onEnCurso,
  onFin,
}: Props) {
  const [pedido, setPedido] = useState<Pedido | null>(null);
  const [ocupado, setOcupado] = useState(false);
  const [fin, setFin] = useState<Fin>(inicial?.sinLimpiar ? "sin_limpiar" : null);
  const [aviso, setAviso] = useState<Aviso | null>(null);
  const [menu, setMenu] = useState(false);
  // Guarda de QUÉ terminal se pregunta: si la auditoría termina sola o es otra, no se muestra.
  const [confirmaTerminar, setConfirmaTerminar] = useState<string | null>(null);
  // Si la raíz quedó rara tras un error, Aplicar y Rechazar esperan a un "Actualizar" manual.
  const [raizEn, setRaizEn] = useState<number | null>(inicial?.raizEn ?? null);
  // `ocupado` (estado) se actualiza en el próximo render: dos clics seguidos podrían pasar
  // los dos. La ref cambia al instante y es la que de verdad frena la segunda acción.
  const corriendo = useRef(false);
  const zona = useRef<HTMLDivElement>(null);
  const enfocar = useRef(false);
  // El contador de "Actualizar" vigente: una acción larga lo lee al terminar, no el que
  // había al empezar (si no, un Actualizar a mitad de camino esquivaría el bloqueo de B7).
  const manualAhora = useRef(refrescoManual);
  useEffect(() => {
    manualAhora.current = refrescoManual;
  });

  // Al confirmar, el diálogo se va y el foco no puede quedar en un botón ya deshabilitado:
  // pasa a la zona de la barra (que no es un botón, pero acepta foco por código).
  useEffect(() => {
    if (pedido === null && enfocar.current) {
      enfocar.current = false;
      zona.current?.focus();
    }
  }, [pedido]);

  const cerrada = decision !== null || fin === "aplicada" || fin === "descartada";
  const bloqueado =
    path === null || slug === null || ocupado || otraAccion || tareaViva || cerrada || auditando;
  // Auditar espera a que termine el desarrollo; con una acción en curso o auditando, tampoco.
  const puedeAuditar =
    path !== null &&
    slug !== null &&
    terminada &&
    !tareaViva &&
    !cerrada &&
    !ocupado &&
    !auditando &&
    auditores.length > 0;
  const auditar = (id: string) => {
    setMenu(false);
    if (puedeAuditar) onAuditar?.(id);
  };
  // Terminar usa el `pty_close` de siempre: al salir el proceso, Rust libera al auditor solo.
  const puedeTerminar = auditando && auditoriaPty !== null;
  const terminar = () => {
    setConfirmaTerminar(null);
    if (!puedeTerminar) return;
    // Recién cuando `pty_close` responde Rust ya liberó al auditor (no llega un `Exit` después).
    auditStop(auditoriaPty)
      .catch(() => {
        setAviso({
          tipo: "error",
          texto:
            "No se pudo cerrar el auditor; puede seguir ocupado. Probá cerrar su terminal con /exit.",
        });
      })
      .finally(() => onAuditoriaTerminada?.());
  };
  const etiquetaAuditar = auditada ? "Auditar de nuevo" : "Auditar";
  // Con el merge hecho pero sin limpiar, o con la raíz dudosa, solo queda Descartar.
  const raizSucia = soloDescartarTarea(false, raizEn, refrescoManual);
  const soloDescartar =
    bloqueado || soloDescartarTarea(fin === "sin_limpiar", raizEn, refrescoManual);
  const sinRama = typeof rama !== "string";
  // Rust rechaza siempre un nombre de más de 255 bytes (`branch_changed`): se avisa antes.
  const ramaLarga = typeof rama === "string" && new TextEncoder().encode(rama).length > 255;

  const ejecutar = async (p: Pedido) => {
    if (corriendo.current || path === null || slug === null) return;
    corriendo.current = true;
    enfocar.current = true;
    onEnCurso(true);
    setPedido(null);
    setOcupado(true);
    setAviso({
      tipo: "aviso",
      texto: "Trabajando… No cambies de proyecto ni arranques otra tarea hasta que termine.",
    });
    try {
      if (p.accion === "rechazar") {
        await changesReject(path, slug, p.archivo);
        setAviso({ tipo: "ok", texto: `Archivo rechazado: ${limpio(p.archivo)}.` });
      } else if (p.accion === "descartar") {
        await changesDiscard(path, slug);
        // Si antes se aplicó (el merge se hizo y solo faltaba limpiar), la tarea quedó
        // APLICADA: descartar el resto no deshace el merge.
        const yaAplicada = fin === "sin_limpiar";
        const d: Decision = yaAplicada ? "aplicada" : "descartada";
        setFin(d);
        setAviso({
          tipo: "ok",
          texto: yaAplicada
            ? "Tarea aplicada. Se borraron el worktree y la rama que habían quedado."
            : "Tarea descartada: se borraron el worktree y la rama.",
        });
        onFin(d);
      } else {
        // `p.rama` es el `root_branch` tal cual vino de Rust, no el texto limpiado del diálogo.
        const r = await changesApply(path, slug, p.rama);
        if (r.cleaned) {
          setFin("aplicada");
          setAviso({
            tipo: "ok",
            texto: "Tarea aplicada a la rama actual. Se borraron el worktree y la rama.",
          });
          onFin("aplicada");
        } else {
          setFin("sin_limpiar");
          onRecordar?.({ sinLimpiar: true });
          setAviso({
            tipo: "aviso",
            texto:
              "El merge se hizo, pero no se pudieron borrar el worktree y la rama de la tarea. Podés descartarla después.",
          });
        }
      }
    } catch (e) {
      const fuerte = (e as { kind?: unknown } | null)?.kind === "root_dirty_after_error";
      if (fuerte) {
        setRaizEn(manualAhora.current);
        onRecordar?.({ raizEn: manualAhora.current });
      }
      setAviso({ tipo: fuerte ? "fuerte" : "error", texto: changesErrorMessage(e, p.accion) });
    } finally {
      corriendo.current = false;
      setOcupado(false);
      // Siempre se avisa, aunque la barra ya no esté montada: si no, App quedaría bloqueada.
      onEnCurso(false);
      onHecho();
    }
  };

  const abrir = (p: Pedido) => {
    if (!corriendo.current) setPedido(p);
  };

  // Un pedido nuevo de rechazo (la cuenta subió) abre el diálogo si la barra lo permite.
  const solicitudVista = useRef(solicitudRechazo);
  useEffect(() => {
    if (solicitudRechazo === solicitudVista.current) return;
    solicitudVista.current = solicitudRechazo;
    if (archivo !== null && !soloDescartar) abrir({ accion: "rechazar", archivo });
  });

  return (
    <div className="decide" ref={zona} tabIndex={-1}>
      {/* Siempre montada: el lector de pantalla anuncia los cambios de texto. */}
      <p
        className={`decide-aviso ${aviso?.tipo ?? ""}`}
        role="status"
        aria-live={aviso?.tipo === "error" || aviso?.tipo === "fuerte" ? "assertive" : "polite"}
      >
        {aviso?.texto ?? ""}
      </p>
      {aviso === null && raizSucia && (
        <p className="note">
          La raíz del proyecto puede haber quedado a medias. Actualizá la lista y revisala con git.
        </p>
      )}
      {aviso === null && fin === "sin_limpiar" && (
        <p className="note">El merge se hizo; falta limpiar. Podés descartar el resto.</p>
      )}
      {tareaViva && <p className="note">La tarea sigue corriendo. Esperá a que termine.</p>}
      {auditando && (
        <p className="note">
          Hay una auditoría en curso. Aplicar y descartar esperan a que termine. Para terminarla,
          usá "Terminar auditoría" o salí del auditor en su terminal (/exit).
        </p>
      )}
      {terminada && !cerrada && !tareaViva && auditores.length === 0 && (
        <p className="note">El equipo no tiene a nadie que audite.</p>
      )}
      {!tareaViva && ramaLarga && (
        <p className="note">
          El nombre de la rama de la raíz es demasiado largo para aplicar desde Orquesta.
        </p>
      )}
      {!tareaViva && rama === undefined && !cargando && slug !== null && (
        <p className="note">Se habilita cuando se pueda leer la lista de cambios.</p>
      )}
      {!tareaViva && rama === null && (
        <p className="note">
          La raíz del proyecto no está en una rama (HEAD suelto). Pasate a una rama y actualizá la
          lista para poder aplicar.
        </p>
      )}
      <div className="audit-pick" onKeyDown={(e) => e.key === "Escape" && setMenu(false)}>
        <button
          type="button"
          className="btn"
          disabled={!puedeAuditar}
          aria-haspopup={auditores.length > 1 ? "menu" : undefined}
          aria-expanded={auditores.length > 1 ? menu : undefined}
          onClick={() => {
            if (auditores.length === 1) auditar(auditores[0].id);
            else setMenu((m) => !m);
          }}
        >
          {etiquetaAuditar}
        </button>
        {menu && puedeAuditar && auditores.length > 1 && (
          <div role="menu" aria-label="Quién audita" className="audit-menu">
            {auditores.map((m) => (
              <button
                key={m.id}
                type="button"
                role="menuitem"
                className="btn"
                onClick={() => auditar(m.id)}
              >
                {limpio(m.name)}
              </button>
            ))}
          </div>
        )}
      </div>
      {auditando && (
        <button
          type="button"
          className="btn"
          disabled={!puedeTerminar}
          onClick={() => (conInforme ? terminar() : setConfirmaTerminar(auditoriaPty))}
        >
          Terminar auditoría
        </button>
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
          disabled={soloDescartar || sinRama || ramaLarga || !puedeAplicar}
          onClick={() => typeof rama === "string" && abrir({ accion: "aplicar", rama })}
        >
          Aplicar a la rama actual
        </button>
      </div>
      <div className="hint">
        <kbd>J</kbd> <kbd>K</kbd> moverse entre archivos
      </div>
      {confirmaTerminar !== null && confirmaTerminar === auditoriaPty && puedeTerminar && (
        <Confirmacion
          titulo="¿Terminar la auditoría?"
          texto="La auditoría no entregó informe todavía. ¿Terminarla igual?"
          etiqueta="Terminar"
          peligro={false}
          onCancelar={() => setConfirmaTerminar(null)}
          onConfirmar={terminar}
        />
      )}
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
