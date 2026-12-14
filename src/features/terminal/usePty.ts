import { useEffect, type RefObject } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";

/** Mensajes que manda Rust por el Channel (ver `PtyEvent` en src-tauri/src/pty). */
export type PtyMsg = { kind: "data"; data: string } | { kind: "exit"; code: number };

const MAX_ROWS = 500;
const MAX_COLS = 1000;
/** 16384 unidades UTF-16 * 3 bytes = 48 KiB, bajo el tope de 64 KiB de Rust. */
const TROZO = 16384;

export function acotar(n: number, max: number): number {
  return Math.min(Math.max(Math.trunc(n) || 1, 1), max);
}

/** Parte el texto en trozos de hasta TROZO unidades sin cortar un par sustituto UTF-16. */
export function partir(data: string): string[] {
  const out: string[] = [];
  let i = 0;
  while (i < data.length) {
    let fin = Math.min(i + TROZO, data.length);
    const ultimo = data.charCodeAt(fin - 1);
    if (fin < data.length && ultimo >= 0xd800 && ultimo <= 0xdbff) fin--;
    out.push(data.slice(i, fin));
    i = fin;
  }
  return out;
}

function color(nombre: string, respaldo: string): string {
  const v = getComputedStyle(document.documentElement).getPropertyValue(nombre).trim();
  return v || respaldo;
}

function mensajeError(e: unknown): string {
  const t = typeof e === "string" ? e : e instanceof Error ? e.message : "error desconocido";
  return t.slice(0, 200);
}

/**
 * Crea una terminal xterm en `ref` y la conecta a un PTY de Rust.
 * El front solo pide pty_open/write/resize/close; no arma comandos ni rutas.
 */
export function usePty(ref: RefObject<HTMLDivElement | null>): void {
  useEffect(() => {
    const el = ref.current;
    if (!el) return;

    const term = new Terminal({
      fontFamily: color("--mono", "monospace"),
      fontSize: 13,
      cursorBlink: true,
      theme: {
        background: color("--panel", "#12101d"),
        foreground: color("--text", "#ece8f5"),
        cursor: color("--ink-x", "#c58bff"),
      },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    fit.fit();

    let activo = true;
    let terminado = false;
    let id: string | null = null;
    let enviado = { rows: acotar(term.rows, MAX_ROWS), cols: acotar(term.cols, MAX_COLS) };
    let pendiente: string[] = [];
    let frame = 0;
    let programado = false;

    const avisar = (texto: string) => {
      if (activo) term.write(`\r\n\x1b[2m[${texto}]\x1b[0m\r\n`);
    };

    // Cadena de promesas: cada write espera al anterior, así llegan en orden a Rust.
    // Un pegado de N trozos que falla avisa una sola vez y descarta los trozos restantes.
    let cadena: Promise<unknown> = Promise.resolve();
    const escribir = (ptyId: string, data: string) => {
      let fallo = false;
      for (const trozo of partir(data)) {
        cadena = cadena
          .then(() =>
            fallo || !activo || terminado
              ? undefined
              : invoke("pty_write", { id: ptyId, data: trozo }),
          )
          .catch(() => {
            if (fallo) return;
            fallo = true;
            // Si el programa ya terminó, Rust cerró la sesión: el error es esperable.
            if (!terminado) avisar("No se pudo enviar a la terminal");
          });
      }
    };

    const canal = new Channel<PtyMsg>();
    canal.onmessage = (msg) => {
      if (!activo) return;
      if (msg.kind === "data") {
        term.write(msg.data);
      } else if (msg.kind === "exit") {
        terminado = true;
        pendiente = [];
        avisar(`El programa terminó (código ${msg.code})`);
      }
    };

    const onData = term.onData((data) => {
      if (terminado) return;
      if (id === null) pendiente.push(data);
      else escribir(id, data);
    });

    const ajustar = () => {
      if (!activo) return;
      fit.fit();
      const rows = acotar(term.rows, MAX_ROWS);
      const cols = acotar(term.cols, MAX_COLS);
      if (rows === enviado.rows && cols === enviado.cols) return;
      if (id === null || terminado) return;
      enviado = { rows, cols };
      invoke("pty_resize", { id, rows, cols }).catch(() => {
        if (!terminado) avisar("No se pudo redimensionar");
      });
    };
    const observer = new ResizeObserver(() => {
      if (programado) return;
      programado = true;
      // El propio frame baja `programado`: `ajustar` también se llama desde otros lados.
      frame = requestAnimationFrame(() => {
        programado = false;
        ajustar();
      });
    });
    observer.observe(el);
    // Las fuentes web cargan después del primer fit: sin esto las columnas quedan medidas
    // con la fuente de respaldo y el contenedor no cambia de tamaño, así que nadie reajusta.
    document.fonts?.ready.then(ajustar, () => {});

    invoke<string>("pty_open", { rows: enviado.rows, cols: enviado.cols, onEvent: canal })
      .then((nuevo) => {
        if (!activo) {
          // Se desmontó antes de tener el id: cerrar igual para no dejar huérfanas.
          invoke("pty_close", { id: nuevo }).catch(() => {});
          return;
        }
        id = nuevo;
        const cola = pendiente;
        pendiente = [];
        for (const data of cola) escribir(nuevo, data);
        // Si cambió el tamaño mientras esperábamos el id, aplicarlo ahora.
        ajustar();
      })
      .catch((e: unknown) => {
        terminado = true;
        pendiente = [];
        avisar(`No se pudo abrir la terminal: ${mensajeError(e)}`);
      });

    return () => {
      activo = false;
      cancelAnimationFrame(frame);
      observer.disconnect();
      onData.dispose();
      canal.onmessage = () => {};
      if (id !== null) invoke("pty_close", { id }).catch(() => {});
      term.dispose();
    };
  }, [ref]);
}
