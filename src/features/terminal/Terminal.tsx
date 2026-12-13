import { useRef } from "react";
import { usePty } from "./usePty";

/** Terminal con el `cmd.exe` que decide Rust. Ocupa todo el contenedor. */
export function Terminal() {
  const ref = useRef<HTMLDivElement>(null);
  usePty(ref);
  return <div className="xterm-host" ref={ref} data-testid="terminal" />;
}
