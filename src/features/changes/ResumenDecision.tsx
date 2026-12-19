import type { Resumen } from "./decisiones";

/** Aplicar se habilita solo con todo decidido y al menos un bloque aceptado (como el prototipo). */
export const puedeAplicarCon = (r: Resumen) => r.pendientes === 0 && r.aceptados > 0;

const plural = (n: number, uno: string, varios: string) => `${n} ${n === 1 ? uno : varios}`;

/**
 * "N por decidir" / "Todo decidido" y el desglose. Los bloques rechazados ya no figuran: se
 * revirtieron en el worktree. Los archivos que todavía no se abrieron cuentan como por decidir.
 */
export function ResumenDecision({ resumen }: { resumen: Resumen }) {
  const { pendientes, aceptados, sinAbrir } = resumen;
  return (
    <div className="resumen" role="status" aria-live="polite">
      <b className={pendientes === 0 ? "ok" : undefined}>
        {pendientes === 0 ? "Todo decidido" : `${pendientes} por decidir`}
      </b>
      <span>{plural(aceptados, "bloque aceptado", "bloques aceptados")}</span>
      {sinAbrir > 0 && <span>{plural(sinAbrir, "archivo sin abrir", "archivos sin abrir")}</span>}
      {pendientes === 0 && aceptados === 0 && <span>Aceptá algo para poder aplicar.</span>}
    </div>
  );
}
