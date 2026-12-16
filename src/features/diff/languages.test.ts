import { describe, expect, it } from "vitest";
import { languageFor } from "./languages";

describe("languageFor", () => {
  it.each([
    ["a/b.ts", "typescript"],
    ["x.tsx", "typescript"],
    ["x.js", "javascript"],
    ["x.jsx", "javascript"],
    ["x.css", "css"],
    ["x.html", "html"],
    ["x.md", "markdown"],
    ["src/lib.rs", "rust"],
    ["x.py", "python"],
    ["x.yaml", "yaml"],
    ["x.yml", "yaml"],
    ["MAIN.RS", "rust"],
  ])("%s -> %s", (p, l) => expect(languageFor(p)).toBe(l));

  it.each(["x.json", "Cargo.toml", "Makefile", ".gitignore", "a.b/readme", "x.zzz", "x."])(
    "%s -> plaintext",
    (p) => expect(languageFor(p)).toBe("plaintext"),
  );
});
