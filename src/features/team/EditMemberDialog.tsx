import { useEffect, useId, useRef, useState } from "react";
import {
  MAX_NAME,
  MAX_ROLE,
  MODELS,
  PALETTE,
  type Kind,
  type MemberInput,
  type Model,
} from "./teamApi";

interface Props {
  /** `null` = agente nuevo. */
  inicial: MemberInput | null;
  /** Colores libres para este agente (incluye el suyo). */
  colores: string[];
  puedeQuitar: boolean;
  guardando: boolean;
  error: string | null;
  onGuardar: (m: MemberInput) => void;
  onQuitar: () => void;
  onCancelar: () => void;
}

/** Diálogo modal accesible: foco al abrir, Escape cancela, el foco vuelve a quien lo abrió. */
export function EditMemberDialog(p: Props) {
  const titleId = useId();
  const box = useRef<HTMLDivElement>(null);
  const nameRef = useRef<HTMLInputElement>(null);
  const opener = useRef<Element | null>(document.activeElement);
  const [name, setName] = useState(p.inicial?.name ?? "");
  const [model, setModel] = useState<Model>(p.inicial?.model ?? "sonnet");
  const [kind, setKind] = useState<Kind>(p.inicial?.kind ?? "desarrolla");
  const [role, setRole] = useState(p.inicial?.role ?? "");
  const [color, setColor] = useState(p.inicial?.color ?? p.colores[0] ?? "");

  useEffect(() => {
    nameRef.current?.focus();
    const volver = opener.current;
    return () => {
      if (volver instanceof HTMLElement && volver.isConnected) volver.focus();
    };
  }, []);

  // Largos en caracteres Unicode (como Rust), no en unidades UTF-16.
  const largoNombre = [...name.trim()].length;
  const nombreOk = largoNombre >= 1 && largoNombre <= MAX_NAME;
  const rolOk = [...role.trim()].length <= MAX_ROLE;
  const puedeGuardar = nombreOk && rolOk && color !== "" && !p.guardando;

  // Mientras guarda o muestra un error, el botón pulsado queda deshabilitado y el foco
  // caería a <body>: se lo lleva a la caja del diálogo para que no escape al fondo.
  useEffect(() => {
    if (p.guardando || p.error !== null) box.current?.focus();
  }, [p.guardando, p.error]);

  // Escape y Tab se escuchan en document: valen aunque el foco esté en body.
  const { guardando, onCancelar } = p;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        if (!guardando) onCancelar();
      } else if (e.key === "Tab" && box.current) {
        const items = [
          ...box.current.querySelectorAll<HTMLElement>(
            "input:not(:disabled),select,button:not(:disabled)",
          ),
        ];
        if (items.length === 0) return;
        const first = items[0];
        const last = items[items.length - 1];
        const activo = document.activeElement;
        const dentro = box.current.contains(activo);
        const enBorde = e.shiftKey
          ? !dentro || activo === first || activo === box.current
          : !dentro || activo === last;
        if (enBorde) {
          e.preventDefault();
          (e.shiftKey ? last : first).focus();
        }
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [guardando, onCancelar]);

  return (
    <div
      className="dlg-back"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) box.current?.focus();
      }}
    >
      <div
        ref={box}
        className="dlg"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
      >
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (!puedeGuardar) return;
            p.onGuardar({
              id: p.inicial?.id,
              name: name.trim(),
              model,
              kind,
              role: role.trim(),
              color,
            });
          }}
        >
          <h3 id={titleId}>{p.inicial === null ? "Nuevo agente" : "Editar agente"}</h3>
          <label className="field">
            <span>Nombre</span>
            <input ref={nameRef} value={name} onChange={(e) => setName(e.target.value)} />
          </label>
          <div className="two">
            <label className="field">
              <span>Modelo</span>
              <select value={model} onChange={(e) => setModel(e.target.value as Model)}>
                {MODELS.map((m) => (
                  <option key={m} value={m}>
                    {m[0].toUpperCase() + m.slice(1)}
                  </option>
                ))}
              </select>
            </label>
            <label className="field">
              <span>Tipo</span>
              <select value={kind} onChange={(e) => setKind(e.target.value as Kind)}>
                <option value="desarrolla">Desarrolla</option>
                <option value="audita">Audita (solo lectura)</option>
              </select>
            </label>
          </div>
          <label className="field">
            <span>Rol (opcional)</span>
            <input
              value={role}
              placeholder="Ej.: escribe tests"
              onChange={(e) => setRole(e.target.value)}
            />
          </label>
          {largoNombre > MAX_NAME && (
            <p className="note">El nombre admite hasta {MAX_NAME} caracteres.</p>
          )}
          {!rolOk && <p className="note">El rol admite hasta {MAX_ROLE} caracteres.</p>}
          <fieldset className="field colors">
            <legend>Color</legend>
            <div className="sw">
              {PALETTE.filter((c) => p.colores.includes(c.hex)).map((c) => (
                <label key={c.hex} style={{ background: c.hex }} title={c.name}>
                  <input
                    type="radio"
                    name="color"
                    value={c.hex}
                    aria-label={c.name}
                    checked={color === c.hex}
                    onChange={() => setColor(c.hex)}
                  />
                </label>
              ))}
            </div>
          </fieldset>
          <p className="note">
            Quien audita corre en modo plan: lee y opina, nunca edita. Los permisos los sigue
            pidiendo Claude Code; Orquesta no los saltea.
          </p>
          {p.error !== null && (
            <p className="dlg-error" role="alert">
              {p.error}
            </p>
          )}
          <div className="dlgfoot">
            {p.inicial !== null && (
              <button
                type="button"
                className="btn danger"
                disabled={!p.puedeQuitar || p.guardando}
                title={p.puedeQuitar ? undefined : "El equipo necesita al menos un agente"}
                onClick={p.onQuitar}
              >
                Quitar del equipo
              </button>
            )}
            <span className="sp" />
            <button type="button" className="btn" disabled={p.guardando} onClick={p.onCancelar}>
              Cancelar
            </button>
            <button type="submit" className="btn pri" disabled={!puedeGuardar}>
              Guardar
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
