import type { CSSProperties } from "react";

const OSCURO = "#0c0b14"; // --ground
const CLARO = "#ece8f5"; // --text

/** Letras y números de cualquier idioma (sin emoji ni símbolos) y sin acentos sueltos. */
function palabras(nombre: string): string[] {
  return nombre
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .split(/[^\p{L}\p{N}]+/u)
    .filter((p) => p.length > 0);
}

/** 1 o 2 letras en mayúscula: inicial de las dos primeras palabras, o las dos primeras
 * letras si es una sola palabra. Sin letras (vacío, solo emoji) devuelve "?". */
export function iniciales(nombre: string): string {
  const ps = palabras(nombre);
  if (ps.length === 0) return "?";
  const letras = (p: string) => Array.from(p);
  const r = ps.length === 1 ? letras(ps[0]).slice(0, 2) : [letras(ps[0])[0], letras(ps[1])[0]];
  return r.join("").toLocaleUpperCase("es");
}

function luminancia(hex: string): number | null {
  const m = /^#([0-9a-f]{6})$/i.exec(hex.trim());
  if (m === null) return null;
  const canal = (i: number) => {
    const c = parseInt(m[1].slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * canal(0) + 0.7152 * canal(2) + 0.0722 * canal(4);
}

/** Texto oscuro o claro, el que dé más contraste (WCAG) sobre el color del agente.
 * Un color que no sea #rrggbb usa texto claro (el avatar siempre tiene fondo oscurecido). */
export function textoSobre(color: string): string {
  const l = luminancia(color);
  if (l === null) return CLARO;
  const contraste = (otro: number) => (Math.max(l, otro) + 0.05) / (Math.min(l, otro) + 0.05);
  return contraste(luminancia(OSCURO) ?? 0) >= contraste(luminancia(CLARO) ?? 1) ? OSCURO : CLARO;
}

/** Círculo con las iniciales sobre el color del agente. Con `nombreAlLado` queda oculto a los
 * lectores de pantalla (el nombre ya se lee); solo, se anuncia con el nombre. */
export function Avatar({
  nombre,
  color,
  nombreAlLado = true,
}: {
  nombre: string;
  color: string;
  nombreAlLado?: boolean;
}) {
  const estilo = { "--c": color, color: textoSobre(color) } as CSSProperties;
  return nombreAlLado ? (
    <span className="avatar" style={estilo} aria-hidden="true">
      {iniciales(nombre)}
    </span>
  ) : (
    <span className="avatar" style={estilo} role="img" aria-label={nombre}>
      {iniciales(nombre)}
    </span>
  );
}
