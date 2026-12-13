/// <reference types="node" />
import { describe, expect, it } from "vitest";
import { existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const css = readFileSync(resolve(here, "tokens.css"), "utf8");

const TOKENS: Record<string, string> = {
  "--ground": "#0c0b14",
  "--panel": "#12101d",
  "--raised": "#1a1728",
  "--line": "#2a2640",
  "--line-soft": "#201d33",
  "--text": "#ece8f5",
  "--dim": "#a39cbd",
  "--faint": "#8f88ab",
  "--ink-x": "#c58bff",
  "--ok": "#38d39f",
  "--bad": "#ff4d6d",
  "--dev": "#ff8a3d",
  "--aud": "#5b7cff",
};

function token(name: string): string | undefined {
  return new RegExp(`${name}:\\s*(#[0-9a-f]{6})`, "i").exec(css)?.[1]?.toLowerCase();
}

describe("tokens.css", () => {
  it("define los tokens de DESIGN.md con sus valores", () => {
    for (const [name, value] of Object.entries(TOKENS)) {
      expect(token(name), name).toBe(value);
    }
  });

  it("no reconoce un token que no existe", () => {
    expect(token("--no-existe")).toBeUndefined();
  });

  it("empaqueta las tres familias y todas las fuentes existen", () => {
    const urls = [...css.matchAll(/url\("([^"]+)"\)/g)].map((m) => m[1]);
    expect(urls).toHaveLength(3);
    for (const url of urls) {
      expect(existsSync(resolve(here, url)), url).toBe(true);
    }
    for (const family of ["Bricolage Grotesque", "Geist", "Geist Mono"]) {
      expect(css).toContain(`font-family: "${family}"`);
    }
  });

  it("no carga nada de la red", () => {
    expect(css).not.toMatch(/https?:\/\//);
    expect(css).not.toMatch(/@import/);
  });
});
