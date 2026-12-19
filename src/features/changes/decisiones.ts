import { useCallback, useMemo, useState } from "react";
import type { ChangedFile, FileHunks } from "./changesApi";
import type { Marca } from "../diff/DiffView";

/** Id del único "bloque" de un archivo que se decide entero (nuevo, borrado, binario, grande). */
export const ENTERO = "@archivo";

/** Lo que se sabe de un archivo ya abierto: sus bloques actuales y cuáles se aceptaron. */
export interface DecArchivo {
  ids: readonly string[];
  aceptados: readonly string[];
  /** Huella del archivo en la lista cuando se decidió (ver `huellaDe`). */
  huella: string;
}

/** Un archivo de la lista con su huella. */
export interface ArchivoLista {
  path: string;
  huella: string;
}

/**
 * Lo único que la lista dice del contenido: estado y conteos. Si cambia, el archivo cambió.
 * No es una prueba total: una edición que deje los mismos conteos pasa; los bloques de un
 * archivo abierto sí llevan un id por contenido.
 */
export const huellaDe = (f: ChangedFile) =>
  `${f.status}|${f.additions ?? "-"}|${f.deletions ?? "-"}|${f.binary}`;

/** Decisiones de una tarea, por archivo. Solo en memoria: al cerrar la app se pierden. */
export type DecTarea = Readonly<Record<string, DecArchivo>>;

const VACIO: DecTarea = {};

/** Los ids que ofrece la respuesta de Rust: sus bloques, o el archivo entero. */
export function idsDe(h: FileHunks): string[] {
  return h.whole ? [ENTERO] : h.hunks.map((x) => x.id);
}

const igual = (a: readonly string[], b: readonly string[]) =>
  a.length === b.length && a.every((x, i) => x === b[i]);

/**
 * Pone los bloques actuales de `file`. Un aceptado se conserva solo si su id sigue presente;
 * el resto vuelve a "sin decidir". El "archivo entero" (`ENTERO`) no tiene id por contenido:
 * su aceptación vale solo con la misma huella. Si nada cambia, devuelve el mismo objeto.
 */
export function conciliar(
  d: DecTarea,
  file: string,
  ids: readonly string[],
  huella: string,
): DecTarea {
  const previo = d[file];
  const entero = ids.includes(ENTERO);
  const aceptados = (previo?.aceptados ?? []).filter(
    (id) => ids.includes(id) && (!entero || previo?.huella === huella),
  );
  if (
    previo &&
    igual(previo.ids, ids) &&
    igual(previo.aceptados, aceptados) &&
    previo.huella === huella
  )
    return d;
  return { ...d, [file]: { ids, aceptados, huella } };
}

/**
 * Quita lo de archivos que ya no están en la lista (rechazados enteros o revertidos) y lo de
 * los que cambiaron desde que se decidieron (otra huella): vuelven a "sin abrir". El archivo
 * `abierto` se salva: sus bloques se acaban de leer y se concilian por id.
 */
export function podar(
  d: DecTarea,
  archivos: readonly ArchivoLista[],
  abierto: string | null = null,
): DecTarea {
  const vigente = (f: string, a: DecArchivo) => {
    const en = archivos.find((x) => x.path === f);
    return en !== undefined && (f === abierto || en.huella === a.huella);
  };
  const sobran = Object.entries(d).filter(([f, a]) => !vigente(f, a));
  if (sobran.length === 0) return d;
  return Object.fromEntries(Object.entries(d).filter(([f, a]) => vigente(f, a)));
}

/** Acepta el bloque, o lo deja sin decidir si ya estaba aceptado. Un id desconocido no hace nada. */
export function alternar(d: DecTarea, file: string, id: string): DecTarea {
  const a = d[file];
  if (!a || !a.ids.includes(id)) return d;
  const aceptados = a.aceptados.includes(id)
    ? a.aceptados.filter((x) => x !== id)
    : a.ids.filter((x) => x === id || a.aceptados.includes(x));
  return { ...d, [file]: { ...a, aceptados } };
}

/** Acepta todos los bloques del archivo. */
export function aceptarTodo(d: DecTarea, file: string): DecTarea {
  const a = d[file];
  if (!a || a.aceptados.length === a.ids.length) return d;
  return { ...d, [file]: { ...a, aceptados: a.ids } };
}

export interface Resumen {
  /** Bloques sin decidir, más un bloque por cada archivo que todavía no se abrió. */
  pendientes: number;
  aceptados: number;
  /** Archivos de la lista cuyos bloques todavía no se leyeron. */
  sinAbrir: number;
}

/**
 * Cuenta sobre los archivos de la lista. Un archivo que no se abrió cuenta como (al menos) un
 * bloque por decidir: no se piden los bloques de todos los archivos de golpe; para aplicar
 * hay que haber pasado por cada uno. Con la lista truncada (hay archivos que ni se ven)
 * queda siempre algo por decidir.
 */
export function resumen(d: DecTarea, archivos: readonly string[], truncado = false): Resumen {
  let pendientes = truncado ? 1 : 0;
  let aceptados = 0;
  let sinAbrir = 0;
  for (const f of archivos) {
    const a = d[f];
    if (!a) {
      sinAbrir++;
      pendientes++;
    } else {
      pendientes += a.ids.length - a.aceptados.length;
      aceptados += a.aceptados.length;
    }
  }
  return { pendientes, aceptados, sinAbrir };
}

/** Líneas del lado modificado de cada bloque (para decorar el diff); `undefined` si no hay bloques. */
export function marcasDe(h: FileHunks | null, aceptados: readonly string[]): Marca[] | undefined {
  if (h === null || h.whole) return undefined;
  return h.hunks.map((x) => ({
    desde: x.new_start,
    hasta: x.new_start + Math.max(x.new_lines, 1) - 1,
    aceptado: aceptados.includes(x.id),
  }));
}

export type MarcaArchivo = "sin_abrir" | "pendiente" | "aceptado";

export function marcaArchivo(d: DecTarea, file: string): MarcaArchivo {
  const a = d[file];
  if (!a) return "sin_abrir";
  return a.ids.length > 0 && a.aceptados.length === a.ids.length ? "aceptado" : "pendiente";
}

/**
 * Decisiones de la tarea `clave` (en memoria, una entrada por tarea). Se concilian con los
 * bloques del archivo seleccionado cada vez que llegan y se podan con la lista de archivos.
 */
export function useDecisiones(
  clave: string | null,
  files: readonly ChangedFile[] | null,
  seleccionado: string | null,
  hunks: FileHunks | null,
  truncado: boolean,
  /** Claves de las tareas abiertas: las decisiones de las demás se sueltan. */
  abiertas: readonly string[] = [],
) {
  const [todas, setTodas] = useState<Readonly<Record<string, DecTarea>>>({});
  const archivos = useMemo<readonly ArchivoLista[] | null>(
    () => files?.map((f) => ({ path: f.path, huella: huellaDe(f) })) ?? null,
    [files],
  );
  const claves = abiertas.join("\n");
  const dec = (clave !== null ? todas[clave] : undefined) ?? VACIO;

  const actualizar = useCallback(
    (f: (d: DecTarea) => DecTarea) => {
      if (clave === null) return;
      setTodas((t) => {
        const antes = t[clave] ?? VACIO;
        const despues = f(antes);
        return despues === antes ? t : { ...t, [clave]: despues };
      });
    },
    [clave],
  );

  // Sincroniza con lo que llegó (bloques nuevos, lista nueva) AL RENDERIZAR, no en un efecto:
  // si cambió alguna de las entradas se recalcula en el mismo paso y no hay un render con
  // decisiones viejas (patrón "ajustar el estado durante el render" de React).
  const [visto, setVisto] = useState<{
    clave: string | null;
    archivos: readonly ArchivoLista[] | null;
    seleccionado: string | null;
    hunks: FileHunks | null;
    claves: string;
  }>({ clave: null, archivos: null, seleccionado: null, hunks: null, claves: "" });
  if (
    visto.clave !== clave ||
    visto.archivos !== archivos ||
    visto.seleccionado !== seleccionado ||
    visto.hunks !== hunks ||
    visto.claves !== claves
  ) {
    setVisto({ clave, archivos, seleccionado, hunks, claves });
    // Las decisiones de tareas que ya se cerraron no se guardan para siempre.
    const vivas = claves.split("\n");
    setTodas((t) =>
      Object.keys(t).every((k) => vivas.includes(k))
        ? t
        : Object.fromEntries(Object.entries(t).filter(([k]) => vivas.includes(k))),
    );
    actualizar((d) => {
      const sinSobrantes = archivos !== null ? podar(d, archivos, seleccionado) : d;
      const en = archivos?.find((a) => a.path === seleccionado);
      const abierto =
        seleccionado !== null && hunks !== null && (archivos === null || en !== undefined);
      return abierto
        ? conciliar(sinSobrantes, seleccionado, idsDe(hunks), en?.huella ?? "")
        : sinSobrantes;
    });
  }

  const rutas = useMemo(() => archivos?.map((a) => a.path) ?? [], [archivos]);
  const resumido = useMemo(() => resumen(dec, rutas, truncado), [dec, rutas, truncado]);
  return {
    dec,
    resumen: resumido,
    alternar: useCallback(
      (id: string) => seleccionado !== null && actualizar((d) => alternar(d, seleccionado, id)),
      [actualizar, seleccionado],
    ),
    aceptarTodo: useCallback(
      () => seleccionado !== null && actualizar((d) => aceptarTodo(d, seleccionado)),
      [actualizar, seleccionado],
    ),
  };
}
