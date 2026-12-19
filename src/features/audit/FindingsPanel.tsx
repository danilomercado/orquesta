import type { Auditoria } from "../tasks/useTasks";
import { limpio } from "../changes/changesApi";
import { SEVERIDADES, type Observacion, type Severidad } from "./auditApi";

const TITULO: Record<Severidad, string> = { alta: "Alta", media: "Media", baja: "Baja" };

/** El texto lo escribe un modelo: se muestra sin caracteres de control ni de dirección. */
function textoLimpio(x: string): string {
  let s = "";
  for (const ch of x) {
    const c = ch.codePointAt(0) ?? 0;
    const raro =
      (c < 32 && c !== 10 && c !== 9) ||
      (c >= 127 && c <= 159) ||
      c === 0x061c ||
      (c >= 0x200b && c <= 0x200f) ||
      c === 0x2028 ||
      c === 0x2029 ||
      (c >= 0x202a && c <= 0x202e) ||
      (c >= 0x2066 && c <= 0x2069) ||
      c === 0xfeff;
    s += raro ? "?" : ch;
  }
  return s;
}

const descartadas = (n: number) =>
  `${n} ${n === 1 ? "observación descartada" : "observaciones descartadas"}, ver en la terminal.`;

function Vacio({ titulo, texto, alerta }: { titulo: string; texto: string; alerta?: boolean }) {
  return (
    <div className="empty" role={alerta ? "alert" : undefined}>
      <b>{titulo}</b>
      {texto}
    </div>
  );
}

function Item({
  o,
  enlazable,
  onIr,
}: {
  o: Observacion;
  enlazable: boolean;
  onIr: (o: Observacion) => void;
}) {
  const donde = `${limpio(o.archivo)}${o.linea === null ? "" : `:${o.linea}`}`;
  const cuerpo = (
    <>
      <span className="obs-donde">{donde}</span>
      <span className="obs-texto">{textoLimpio(o.texto)}</span>
    </>
  );
  // Sin enlace si el archivo no está entre los cambiados: no hay diff al que llevar.
  return (
    <li className={`obs ${o.severidad}`}>
      {enlazable ? (
        <button type="button" className="obs-link" onClick={() => onIr(o)}>
          {cuerpo}
        </button>
      ) : (
        <div className="obs-plana">{cuerpo}</div>
      )}
    </li>
  );
}

/**
 * Columna "Auditoría": las observaciones de la última auditoría de la tarea, por severidad.
 * `archivos` son las rutas de la lista de cambios (`changes_list`): `archivo` solo se usa como
 * clave contra ellas; nunca se arma una ruta. Si hay algo que no se pudo leer, se manda a la
 * terminal del auditor.
 */
export function FindingsPanel({
  auditoria,
  archivos,
  onIr,
}: {
  auditoria: Auditoria | null;
  archivos: readonly string[] | null;
  onIr: (o: Observacion) => void;
}) {
  const conocidos = new Set(archivos ?? []);
  if (auditoria === null)
    return <Vacio titulo="Sin observaciones." texto="Lo que encuentre quien audita aparece acá." />;
  if (auditoria.estado === "error")
    return (
      <Vacio
        titulo="No se pudo auditar."
        texto={auditoria.error ?? "No arrancó la auditoría."}
        alerta
      />
    );
  const h = auditoria.hallazgos;
  if (h === null)
    return auditoria.estado === "corriendo" ? (
      <Vacio
        titulo="Auditando…"
        texto="Las observaciones aparecen cuando quien audita entrega su informe."
      />
    ) : (
      <Vacio
        titulo="Ver en la terminal."
        texto="La auditoría terminó sin un informe que se pueda leer."
      />
    );
  if (h.estado === "invalido")
    return (
      <Vacio titulo="Ver en la terminal." texto="El informe de la auditoría no se pudo leer." />
    );
  const aviso = auditoria.aviso !== null && (
    <p className="note obs-aviso" role="status">
      {auditoria.aviso}
    </p>
  );
  if (h.observaciones.length === 0 && h.descartadas === 0)
    return (
      <>
        <Vacio titulo="Sin observaciones." texto="Quien audita no encontró nada para marcar." />
        {aviso}
      </>
    );
  return (
    <div className="obs-lista">
      {SEVERIDADES.map((sev) => {
        const lista = h.observaciones.filter((o) => o.severidad === sev);
        if (lista.length === 0) return null;
        return (
          <section key={sev} aria-label={`Severidad ${TITULO[sev]}`}>
            <h3 className={`obs-sev ${sev}`}>
              {TITULO[sev]} <span>{lista.length}</span>
            </h3>
            <ul>
              {lista.map((o, i) => (
                <Item key={i} o={o} enlazable={conocidos.has(o.archivo)} onIr={onIr} />
              ))}
            </ul>
          </section>
        );
      })}
      {h.descartadas > 0 && (
        <p className="note obs-aviso" role="status">
          {descartadas(h.descartadas)}
        </p>
      )}
      {aviso}
    </div>
  );
}
