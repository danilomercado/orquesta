import { useCallback, useEffect, useRef, useState } from "react";
import {
  projectInit,
  projectOpen,
  projectPick,
  toProjectError,
  type Project,
  type ProjectError,
} from "./projectsApi";

/** Un mensaje por kind, siempre como TEXTO (React lo escapa; nunca innerHTML). */
export function mensaje(e: ProjectError): string {
  switch (e.kind) {
    case "not_found":
      return "La carpeta no existe.";
    case "not_dir":
      return "Eso no es una carpeta.";
    case "no_repo":
    case "no_commits":
      return "Esta carpeta no es un repositorio git (o no tiene commits).";
    case "git_missing":
      return "No se encontró git en este equipo.";
    case "git_error":
      return "git falló al revisar la carpeta.";
    case "io":
      return "No se pudo leer o escribir en la carpeta.";
    case "unsupported":
      return "Solo se pueden abrir carpetas de un disco local (C:\\…).";
    case "not_root":
      return "Elegí la carpeta raíz del repositorio.";
    case "worktree":
      return "Esto es un worktree; abrí el repositorio principal.";
    case "git_identity":
      return "Configurá tu nombre y mail en git (user.name y user.email) y volvé a intentar.";
    default:
      return "No se pudo abrir la carpeta.";
  }
}

export interface OpenFlow {
  busy: boolean;
  error: string | null;
  /** Ruta que espera confirmación para `git init`. */
  confirmar: string | null;
  elegir: () => void;
  abrir: (path: string) => void;
  crear: () => void;
  cancelar: () => void;
}

const SIEMPRE = () => Promise.resolve(true);

/** Flujo compartido (estado vacío y menú de la barra): elegir/abrir, error o confirmación, init. */
export function useOpenFlow(
  onOpened: (p: Project) => void,
  /** Se pregunta ANTES de tocar nada (project_open / project_init); `false` = no seguir. */
  antes: (path: string) => Promise<boolean> = SIEMPRE,
): OpenFlow {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmar, setConfirmar] = useState<string | null>(null);
  const ocupado = useRef(false); // corte síncrono del doble clic

  const correr = useCallback(async (tarea: () => Promise<void>) => {
    if (ocupado.current) return;
    ocupado.current = true;
    setBusy(true);
    setError(null);
    try {
      await tarea();
    } finally {
      ocupado.current = false;
      setBusy(false);
    }
  }, []);

  const abrirRuta = useCallback(
    async (path: string) => {
      try {
        setConfirmar(null);
        if (!(await antes(path))) return;
        onOpened(await projectOpen(path));
      } catch (raw) {
        const e = toProjectError(raw);
        if (e.kind === "no_repo" || e.kind === "no_commits") setConfirmar(path);
        else setError(mensaje(e));
      }
    },
    [onOpened, antes],
  );

  const abrir = useCallback(
    (path: string) => void correr(() => abrirRuta(path)),
    [correr, abrirRuta],
  );

  const elegir = useCallback(
    () =>
      void correr(async () => {
        let ruta: string | null;
        try {
          ruta = await projectPick();
        } catch (raw) {
          setError(mensaje(toProjectError(raw)));
          return;
        }
        if (ruta !== null) await abrirRuta(ruta);
      }),
    [correr, abrirRuta],
  );

  const crear = useCallback(() => {
    if (confirmar === null) return;
    const path = confirmar;
    void correr(async () => {
      // Con una tarea corriendo, crear el repo también la cerraría: se pregunta antes.
      if (!(await antes(path))) return;
      try {
        setConfirmar(null);
        onOpened(await projectInit(path));
      } catch (raw) {
        const e = toProjectError(raw);
        // Ya tenía commits: no hay nada que crear, se abre directo.
        if (e.kind === "already_initialized") await abrirRuta(path);
        else setError(mensaje(e));
      }
    });
  }, [confirmar, correr, onOpened, abrirRuta, antes]);

  const cancelar = useCallback(() => setConfirmar(null), []);

  return { busy, error, confirmar, elegir, abrir, crear, cancelar };
}

/** Error o confirmación del flujo. */
export function OpenStatus({ flow }: { flow: OpenFlow }) {
  return (
    <>
      {flow.error !== null && (
        <p className="open-error" role="alert">
          {flow.error}
        </p>
      )}
      {flow.confirmar !== null && (
        <div className="open-confirm" role="group" aria-label="Crear repositorio">
          <p>
            Esta carpeta no es un repositorio git (o no tiene commits). ¿Crear un repositorio con un
            commit inicial vacío?
          </p>
          <code>{flow.confirmar}</code>
          <div className="open-actions">
            <button type="button" className="btn" onClick={flow.cancelar} disabled={flow.busy}>
              Cancelar
            </button>
            <button type="button" className="btn pri" onClick={flow.crear} disabled={flow.busy}>
              Crear
            </button>
          </div>
        </div>
      )}
    </>
  );
}

/** Estado vacío del centro: botón y lista de recientes (nombre + ruta). */
export function OpenProject({ flow, recientes }: { flow: OpenFlow; recientes: Project[] }) {
  return (
    <section className="open-project" aria-label="Abrir proyecto">
      <h1>Abrí un proyecto</h1>
      <p>Elegí la carpeta de un repositorio git para empezar.</p>
      <button type="button" className="btn pri" onClick={flow.elegir} disabled={flow.busy}>
        Abrir carpeta…
      </button>
      <OpenStatus flow={flow} />
      {recientes.length > 0 && (
        <div className="recents">
          <div className="sec">Recientes</div>
          <ul>
            {recientes.map((p) => (
              <li key={p.path}>
                <button type="button" onClick={() => flow.abrir(p.path)} disabled={flow.busy}>
                  <b>{p.name}</b>
                  <span>{p.path}</span>
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}

/** Nombre del proyecto en la barra de título, con menú para cambiar de proyecto. */
export function ProjectMenu({
  project,
  flow,
  recientes,
}: {
  project: Project | null;
  flow: OpenFlow;
  recientes: Project[];
}) {
  const [abierto, setAbierto] = useState(false);
  const contenedor = useRef<HTMLDivElement>(null);
  const boton = useRef<HTMLButtonElement>(null);

  // Clic afuera cierra el menú (solo mientras está abierto).
  useEffect(() => {
    if (!abierto) return;
    const alClic = (ev: MouseEvent) => {
      if (!contenedor.current?.contains(ev.target as Node)) setAbierto(false);
    };
    document.addEventListener("mousedown", alClic);
    return () => document.removeEventListener("mousedown", alClic);
  }, [abierto]);

  if (project === null) return <span className="crumb">Sin proyecto</span>;
  return (
    <div
      className="crumb-menu"
      ref={contenedor}
      onKeyDown={(ev) => {
        if (ev.key === "Escape" && abierto) {
          setAbierto(false);
          boton.current?.focus();
        }
      }}
    >
      <button
        type="button"
        className="crumb"
        ref={boton}
        aria-expanded={abierto}
        title={project.path}
        onClick={() => setAbierto(!abierto)}
      >
        {project.name}
        <span className="chev" aria-hidden="true">
          ▾
        </span>
      </button>
      {abierto && (
        <div className="menu">
          <button
            type="button"
            disabled={flow.busy}
            onClick={() => {
              setAbierto(false);
              flow.elegir();
            }}
          >
            Abrir carpeta…
          </button>
          {recientes.map((p) => (
            <button
              type="button"
              key={p.path}
              disabled={flow.busy}
              onClick={() => {
                setAbierto(false);
                flow.abrir(p.path);
              }}
            >
              <b>{p.name}</b>
              <span>{p.path}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
