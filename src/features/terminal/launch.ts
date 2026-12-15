import type { Channel } from "@tauri-apps/api/core";
import type { PtyMsg } from "./usePty";

/** Error de `launch` con un mensaje ya listo y fijo: es lo único que se muestra en la terminal. */
export class LaunchError extends Error {}

/** Abre el proceso de la terminal con el tamaño real. Devuelve el `pty_id`. */
export type Launch = (rows: number, cols: number, canal: Channel<PtyMsg>) => Promise<string>;
