import { useEffect, useRef, type RefObject } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { LaunchError, type Launch } from "./launch";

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

/** Sesión de una terminal: sobrevive al doble montaje de StrictMode (ver `usePty`). */
interface Sesion {
  canal: Channel<PtyMsg>;
  lanzada: boolean;
  id: string | null;
  fallo: unknown;
  hayFallo: boolean;
  cerrada: boolean;
  cierre: ReturnType<typeof setTimeout> | null;
  /** Reacciones del montaje vivo (null mientras está desmontado). */
  activa: {
    alId: (id: string) => void;
    alFallar: (e: unknown) => void;
    alCerrar: () => void;
  } | null;
}

/**
 * Crea una terminal xterm en `ref`, llama a `launch` UNA vez con su tamaño real y la conecta
 * al PTY que devuelve. La terminal no sabe de tareas ni de comandos: quien la monta decide
 * qué se lanza. Solo pide pty_write/resize/close.
 *
 * StrictMode (desarrollo) monta, desmonta y vuelve a montar el efecto: lanzar dos veces
 * abriría dos procesos. Por eso el lanzamiento y el cierre viven en una sesión por
 * componente, y el cierre se posterga un turno para que el remontaje lo cancele.
 */
export function usePty(
  ref: RefObject<HTMLDivElement | null>,
  launch: Launch,
  onExit?: (code: number) => void,
  onInput?: () => void,
  cerrada?: boolean,
): void {
  const sesion = useRef<Sesion | null>(null);
  const exitRef = useRef(onExit);
  const inputRef = useRef(onInput);
  const launchRef = useRef(launch);
  // Siempre lo último que pasó el padre, sin volver a montar la terminal.
  useEffect(() => {
    exitRef.current = onExit;
    inputRef.current = onInput;
    launchRef.current = launch;
  });

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    sesion.current ??= {
      canal: new Channel<PtyMsg>(),
      lanzada: false,
      id: null,
      fallo: null,
      hayFallo: false,
      cerrada: false,
      cierre: null,
      activa: null,
    };
    const s = sesion.current;
    if (s.cierre !== null) clearTimeout(s.cierre);
    s.cierre = null;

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
    // Oculta (display: none) el contenedor mide 0: ajustar ahí achicaría xterm a 1 fila y
    // reacomodaría su contenido, y Rust recibiría un tamaño inútil. Se espera a que se vea.
    const oculta = () => el.clientWidth === 0 || el.clientHeight === 0;
    if (!oculta()) fit.fit();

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

    s.canal.onmessage = (msg) => {
      if (!activo) return;
      if (msg.kind === "data") {
        term.write(msg.data);
      } else if (msg.kind === "exit") {
        // Ya cerrada desde afuera: el aviso de fin ya salió, no se repite.
        if (!terminado) avisar(`El programa terminó (código ${msg.code})`);
        terminado = true;
        pendiente = [];
        exitRef.current?.(msg.code);
      }
    };

    const onData = term.onData((data) => {
      if (terminado) return;
      if (id === null) pendiente.push(data);
      else escribir(id, data);
    });

    // `onData` también emite respuestas automáticas de xterm (posición del cursor, foco,
    // atributos del terminal): no son de Danilo. La señal de "hubo input" sale solo de
    // teclas reales (`onKey`) y del pegado; nunca lleva el texto.
    const onKey = term.onKey(() => {
      if (!terminado) inputRef.current?.();
    });
    const alPegar = () => {
      if (!terminado) inputRef.current?.();
    };
    // En captura: xterm frena el evento (stopPropagation) en un hijo, y en burbuja no llegaría.
    el.addEventListener("paste", alPegar, true);

    const ajustar = () => {
      if (!activo || oculta()) return;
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
    // Al volverse visible el contenedor cambia de 0 a su tamaño: el observer llama a `ajustar`.
    observer.observe(el);
    // Las fuentes web cargan después del primer fit: sin esto las columnas quedan medidas
    // con la fuente de respaldo y el contenedor no cambia de tamaño, así que nadie reajusta.
    document.fonts?.ready.then(ajustar, () => {});

    s.activa = {
      alId: (nuevo) => {
        id = nuevo;
        // Para poder responderle a claude enseguida (confianza de carpeta, permisos), salvo
        // que haya un diálogo abierto: no se le roba el foco.
        if (!document.querySelector('[role="dialog"]')) term.focus();
        const cola = pendiente;
        pendiente = [];
        for (const data of cola) escribir(nuevo, data);
        // Si cambió el tamaño mientras esperábamos el id, aplicarlo ahora.
        ajustar();
      },
      alFallar: (e) => {
        terminado = true;
        pendiente = [];
        avisar(e instanceof LaunchError ? e.message : "No se pudo abrir la terminal.");
      },
      // Cerrada desde afuera: Rust no manda `Exit` después de `pty_close`.
      alCerrar: () => {
        if (terminado) return;
        terminado = true;
        pendiente = [];
        avisar("El programa terminó");
      },
    };
    if (!s.lanzada) {
      s.lanzada = true;
      launchRef.current(enviado.rows, enviado.cols, s.canal).then(
        (nuevo) => {
          if (s.cerrada) {
            // Se desmontó antes de tener el id: cerrar igual para no dejar huérfanas.
            invoke("pty_close", { id: nuevo }).catch(() => {});
            return;
          }
          s.id = nuevo;
          s.activa?.alId(nuevo);
        },
        (e: unknown) => {
          s.hayFallo = true;
          s.fallo = e;
          s.activa?.alFallar(e);
        },
      );
    } else if (s.id !== null) s.activa.alId(s.id);
    else if (s.hayFallo) s.activa.alFallar(s.fallo);

    return () => {
      activo = false;
      s.activa = null;
      cancelAnimationFrame(frame);
      observer.disconnect();
      onData.dispose();
      onKey.dispose();
      el.removeEventListener("paste", alPegar, true);
      s.canal.onmessage = () => {};
      term.dispose();
      // Un turno de espera: si es el remontaje de StrictMode, el efecto lo cancela.
      s.cierre = setTimeout(() => {
        s.cerrada = true;
        if (s.id !== null) invoke("pty_close", { id: s.id }).catch(() => {});
      }, 0);
    };
  }, [ref]);

  // Si la cierran desde afuera, la terminal muestra el fin y deja de escribir.
  useEffect(() => {
    if (cerrada) sesion.current?.activa?.alCerrar();
  }, [cerrada]);
}
