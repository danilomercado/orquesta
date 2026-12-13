import { useEffect, useState } from "react";
import "./App.css";
import { Terminal } from "./features/terminal/Terminal";

const STEPS = ["Desarrollo", "Auditoría", "Tu revisión"];

function Mark() {
  return (
    <svg viewBox="0 0 64 64" aria-hidden="true">
      <mask id="mark-cruce" maskUnits="userSpaceOnUse" x="0" y="0" width="64" height="64">
        <rect width="64" height="64" fill="#000" />
        <circle cx="24" cy="32" r="15" fill="none" stroke="#fff" strokeWidth="9" />
      </mask>
      <circle cx="24" cy="32" r="15" fill="none" stroke="var(--agent-orange)" strokeWidth="9" />
      <circle cx="40" cy="32" r="15" fill="none" stroke="var(--agent-blue)" strokeWidth="9" />
      <circle
        cx="40"
        cy="32"
        r="15"
        fill="none"
        stroke="var(--ink-x)"
        strokeWidth="9"
        mask="url(#mark-cruce)"
      />
    </svg>
  );
}

/** Vertical cuando alto > ancho (DESIGN.md: por orientación, no por breakpoints de ancho). */
export function esVertical(ancho: number, alto: number): boolean {
  return alto > ancho;
}

function useVertical(): boolean {
  const [vertical, setVertical] = useState(() => esVertical(window.innerWidth, window.innerHeight));
  useEffect(() => {
    const onResize = () => setVertical(esVertical(window.innerWidth, window.innerHeight));
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  return vertical;
}

function App() {
  const vertical = useVertical();
  return (
    <div className={vertical ? "app portrait" : "app"} data-testid="app">
      <header className="titlebar">
        <div className="brand">
          <Mark />
          Orquesta
        </div>
        <span className="crumb">Sin proyecto</span>
      </header>

      <div className="body">
        <aside className="rail" aria-label="Equipo">
          <div className="sec">Equipo</div>
          <div className="agents">
            <div className="empty">
              <b>Sin agentes.</b>Abrí un proyecto para armar el equipo.
            </div>
          </div>
          <div className="railbtns">
            <button type="button" className="btn ghost" disabled>
              Agregar agente
            </button>
            <button type="button" className="btn pri" disabled>
              Nueva tarea
            </button>
          </div>
        </aside>

        <main className="center">
          <section className="task" aria-label="Tarea">
            <div>
              <h1>Sin tarea</h1>
              <p>Cuando arranques una tarea, el progreso aparece acá.</p>
            </div>
            <div className="steps" aria-label="Progreso">
              {STEPS.map((step) => (
                <div className="step" key={step}>
                  <div className="bar" />
                  <span>{step}</span>
                </div>
              ))}
            </div>
          </section>

          <section className="review" aria-label="Cambios">
            <nav className="files" aria-label="Archivos cambiados" />
            <div className="diffwrap" />
          </section>

          <section className="term" aria-label="Terminales">
            <div className="pane">
              <Terminal />
            </div>
            <div className="pane" />
          </section>
        </main>

        <aside className="audit" aria-label="Auditoría">
          <h2>Auditoría</h2>
          <div className="finds">
            <div className="empty">
              <b>Sin observaciones.</b>Lo que encuentre quien audita aparece acá.
            </div>
          </div>
          <div className="decide">
            <div className="row">
              <button type="button" className="btn" disabled>
                Descartar worktree
              </button>
              <button type="button" className="btn pri" disabled>
                Aplicar a main
              </button>
            </div>
            <div className="hint">
              <kbd>J</kbd> <kbd>K</kbd> moverse · <kbd>A</kbd> aceptar · <kbd>R</kbd> rechazar
            </div>
          </div>
        </aside>
      </div>
    </div>
  );
}

export default App;
