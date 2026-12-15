import { useRef } from "react";
import type { Launch } from "./launch";
import { usePty } from "./usePty";

interface Props {
  /** Cómo abrir el proceso. `null` = sin tarea: no se abre nada. */
  launch: Launch | null;
  /** Avisa cuando el programa terminó (código de salida). */
  onExit?: (code: number) => void;
}

/**
 * Terminal que ocupa todo el contenedor. Sin `launch` muestra "Sin tarea"; con `launch` lo
 * llama una vez al montarse. Para lanzar otra cosa, el padre la remonta con otra `key`.
 */
export function Terminal({ launch, onExit }: Props) {
  return launch === null ? (
    <div className="xterm-host sin-tarea" data-testid="terminal-vacia">
      Sin tarea
    </div>
  ) : (
    <TerminalViva launch={launch} onExit={onExit} />
  );
}

function TerminalViva({ launch, onExit }: { launch: Launch; onExit?: (code: number) => void }) {
  const ref = useRef<HTMLDivElement>(null);
  usePty(ref, launch, onExit);
  return <div className="xterm-host" ref={ref} data-testid="terminal" />;
}
