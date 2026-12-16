import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  config: vi.fn<(c: unknown) => void>(),
  defineTheme: vi.fn<(n: string, d: unknown) => void>(),
  fake: { editor: {} as unknown },
}));

vi.mock("@monaco-editor/react", () => ({ loader: { config: h.config } }));
vi.mock("monaco-editor/editor/editor.api", () => {
  h.fake.editor = { defineTheme: h.defineTheme };
  return h.fake;
});
vi.mock("monaco-editor/editor/editor.worker?worker", () => ({ default: class {} }));
vi.mock("monaco-editor/languages/definitions/css/register", () => ({}));
vi.mock("monaco-editor/languages/definitions/html/register", () => ({}));
vi.mock("monaco-editor/languages/definitions/javascript/register", () => ({}));
vi.mock("monaco-editor/languages/definitions/markdown/register", () => ({}));
vi.mock("monaco-editor/languages/definitions/python/register", () => ({}));
vi.mock("monaco-editor/languages/definitions/rust/register", () => ({}));
vi.mock("monaco-editor/languages/definitions/typescript/register", () => ({}));
vi.mock("monaco-editor/languages/definitions/yaml/register", () => ({}));

import { defineTheme, setupMonaco } from "./monaco";

beforeEach(() => vi.clearAllMocks());

describe("setupMonaco", () => {
  it("usa el monaco local, sin URL, y es idempotente", () => {
    setupMonaco();
    setupMonaco();
    expect(h.config).toHaveBeenCalledTimes(1);
    const cfg = h.config.mock.calls[0][0] as { monaco: unknown };
    expect((cfg.monaco as typeof h.fake).editor).toBe(h.fake.editor);
    expect(JSON.stringify(Object.keys(cfg))).not.toMatch(/paths|http/);
    expect(typeof self.MonacoEnvironment?.getWorker).toBe("function");
  });

  it("define el tema con el fallback si no hay tokens y sin violeta", () => {
    // El primer setup ya corrió arriba (módulo con estado): se prueba defineTheme directo.
    return Promise.resolve().then(() => {
      defineTheme();
      const [name, data] = h.defineTheme.mock.calls[0] as [
        string,
        { colors: Record<string, string> },
      ];
      expect(name).toBe("orquesta");
      expect(data.colors["diffEditor.insertedLineBackground"]).toBe("#FF8A3D26");
      expect(JSON.stringify(data)).not.toMatch(/c58bff/i);
    });
  });
});

describe("token()", () => {
  const lineBg = () => {
    defineTheme();
    const [, data] = h.defineTheme.mock.calls[h.defineTheme.mock.calls.length - 1] as [
      string,
      { colors: Record<string, string> },
    ];
    return data.colors["diffEditor.insertedLineBackground"];
  };
  afterEach(() => document.documentElement.style.removeProperty("--dev"));

  it("un valor que no es #rrggbb usa el fallback", () => {
    document.documentElement.style.setProperty("--dev", "red;x");
    expect(lineBg()).toBe("#FF8A3D26");
  });

  it("un #rrggbb válido se usa", () => {
    document.documentElement.style.setProperty("--dev", "#123456");
    expect(lineBg()).toBe("#12345626");
  });
});

describe("setupMonaco con error", () => {
  it("si defineTheme tira, la próxima llamada reintenta", async () => {
    vi.resetModules();
    const fresh = await import("./monaco");
    h.defineTheme.mockImplementationOnce(() => {
      throw new Error("falla");
    });
    expect(() => fresh.setupMonaco()).toThrow("falla");
    fresh.setupMonaco();
    expect(h.defineTheme).toHaveBeenCalledTimes(2);
    fresh.setupMonaco(); // ya quedó listo: no vuelve a definir
    expect(h.defineTheme).toHaveBeenCalledTimes(2);
  });
});
