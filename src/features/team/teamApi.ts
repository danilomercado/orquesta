import { invoke } from "@tauri-apps/api/core";

export type Model = "sonnet" | "opus" | "haiku";
export type Kind = "desarrolla" | "audita";

/** Miembro tal como lo devuelve Rust (los ids los crea Rust). */
export interface TeamMember {
  id: string;
  name: string;
  model: Model;
  kind: Kind;
  role: string;
  color: string;
}

/** Lo que se manda a guardar: sin `id` el miembro es nuevo. */
export interface MemberInput {
  id?: string;
  name: string;
  model: Model;
  kind: Kind;
  role: string;
  color: string;
}

export const MODELS: Model[] = ["sonnet", "opus", "haiku"];
export const MAX_MEMBERS = 6;
export const MAX_NAME = 24;
export const MAX_ROLE = 60;

/** Paleta fija (misma que `Color` en team.rs; Rust es quien la hace valer). */
export const PALETTE: { hex: string; name: string }[] = [
  { hex: "#FF8A3D", name: "Naranja" },
  { hex: "#5B7CFF", name: "Azul" },
  { hex: "#F5C84B", name: "Amarillo" },
  { hex: "#FF6FB5", name: "Rosa" },
  { hex: "#4CC9F0", name: "Celeste" },
  { hex: "#B7E35A", name: "Lima" },
];

const REASONS: Record<string, string> = {
  empty: "El equipo necesita al menos un agente.",
  too_many: "El equipo admite como máximo 6 agentes.",
  name: "El nombre debe tener entre 1 y 24 caracteres. No se admiten caracteres invisibles ni algunos emoji compuestos.",
  name_duplicate: "Ya hay un agente con ese nombre.",
  role: "El rol admite hasta 60 caracteres, sin caracteres especiales.",
  color_duplicate: "Ese color ya lo usa otro agente.",
  unknown_id: "Ese agente ya no existe en el equipo. Cerrá y volvé a abrir el proyecto.",
  id_duplicate: "El equipo tiene un agente repetido. Cerrá y volvé a abrir el proyecto.",
};

/** Errores de proyecto o de git (no del archivo de equipos). */
const PROYECTO = [
  "not_found",
  "not_dir",
  "no_repo",
  "no_commits",
  "git_missing",
  "git_error",
  "unsupported",
  "not_root",
  "worktree",
];

/** Mensaje fijo en español según el error de Rust; nunca se muestra su `message`. */
export function teamErrorMessage(e: unknown, accion: "leer" | "guardar"): string {
  const kind = typeof e === "object" && e !== null ? (e as { kind?: unknown }).kind : undefined;
  if (kind === "invalid_team") {
    const reason = (e as { reason?: unknown }).reason;
    if (typeof reason === "string" && Object.prototype.hasOwnProperty.call(REASONS, reason))
      return REASONS[reason];
    return "El equipo no es válido.";
  }
  if (typeof kind === "string" && PROYECTO.includes(kind)) {
    return "El proyecto ya no está disponible o git no responde. Volvé a abrirlo.";
  }
  return accion === "guardar"
    ? "No se pudo guardar el equipo. Puede haber un problema con el archivo de equipos (teams.json) en la carpeta de datos de la app."
    : "No se pudo leer el equipo. Puede haber un problema con el archivo de equipos (teams.json) en la carpeta de datos de la app.";
}

/** La ruta va tal cual: Rust la valida y canonicaliza. */
export const teamGet = (path: string) => invoke<TeamMember[]>("team_get", { path });
/** Siempre la lista completa; devuelve el equipo guardado. */
export const teamSave = (path: string, members: MemberInput[]) =>
  invoke<TeamMember[]>("team_save", { path, members });
