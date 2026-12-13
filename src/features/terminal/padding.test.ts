import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync("src/App.css", "utf-8");

describe("padding de la terminal", () => {
  it("va en .xterm (lo mide el fit addon) y no en el contenedor", () => {
    const regla = css.match(/\.xterm-host \.xterm\s*\{([^}]*)\}/);
    expect(regla?.[1]).toMatch(/padding:\s*8px/);
    expect(regla?.[1]).toMatch(/background:\s*var\(--panel\)/);
    expect(regla?.[1]).toMatch(/box-sizing:\s*border-box/);
    expect(css).toMatch(/\.xterm-viewport\s*\{[^}]*background-color:\s*var\(--panel\)/);
    const host = css.match(/\.xterm-host\s*\{([^}]*)\}/);
    expect(host?.[1]).not.toMatch(/padding/);
  });
});
