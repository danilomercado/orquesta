import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render } from "@testing-library/react";

const ev = vi.hoisted(() => ({
  hs: [] as ((x: { payload: unknown }) => void)[],
  listen: vi.fn(),
  soltado: vi.fn(),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (n: string, h: (x: { payload: unknown }) => void) => {
    ev.listen(n);
    ev.hs.push(h);
    return Promise.resolve(ev.soltado);
  },
}));

import { useAuditFindings } from "./useAuditFindings";
import type { Hallazgos } from "./auditApi";

const payload = (task_id: string, extra: object = {}) => ({
  task_id,
  estado: "ok",
  observaciones: [{ archivo: "a.ts", linea: 1, severidad: "alta", texto: "x" }],
  descartadas: 0,
  ...extra,
});
const emitir = (p: unknown) =>
  act(async () => {
    ev.hs.forEach((h) => h({ payload: p }));
  });

function Probe({ ids, cb }: { ids: string[]; cb: (id: string, h: Hallazgos) => void }) {
  useAuditFindings(ids, cb);
  return null;
}

beforeEach(() => {
  vi.clearAllMocks();
  ev.hs.length = 0;
});
afterEach(cleanup);

describe("useAuditFindings", () => {
  it("entrega el informe de un id conocido, ya validado", async () => {
    const cb = vi.fn();
    render(<Probe ids={["a-1"]} cb={cb} />);
    await act(async () => {});
    expect(ev.listen).toHaveBeenCalledWith("audit-findings");
    await emitir(payload("a-1"));
    expect(cb).toHaveBeenCalledWith("a-1", {
      estado: "ok",
      observaciones: [{ archivo: "a.ts", linea: 1, severidad: "alta", texto: "x" }],
      descartadas: 0,
    });
  });

  it("ignora ids desconocidos y payloads mal formados", async () => {
    const cb = vi.fn();
    render(<Probe ids={["a-1"]} cb={cb} />);
    await act(async () => {});
    await emitir(payload("a-9"));
    await emitir(payload("t1"));
    const malos = [
      null,
      "x",
      {},
      payload("a-1", { estado: "?" }),
      payload("a-1", { descartadas: -1 }),
    ];
    for (const malo of malos) await emitir(malo);
    expect(cb).not.toHaveBeenCalled();
  });

  it("sin auditorías no escucha; al quedarse sin ids suelta el oyente", async () => {
    const cb = vi.fn();
    const r = render(<Probe ids={[]} cb={cb} />);
    await act(async () => {});
    expect(ev.listen).not.toHaveBeenCalled();
    r.rerender(<Probe ids={["a-1"]} cb={cb} />);
    await act(async () => {});
    expect(ev.listen).toHaveBeenCalledTimes(1);
    r.rerender(<Probe ids={[]} cb={cb} />);
    expect(ev.soltado).toHaveBeenCalledTimes(1);
  });

  it("sigue la lista de ids sin re-suscribirse", async () => {
    const cb = vi.fn();
    const r = render(<Probe ids={["a-1"]} cb={cb} />);
    await act(async () => {});
    r.rerender(<Probe ids={["a-1", "a-2"]} cb={cb} />);
    await emitir(payload("a-2"));
    expect(cb).toHaveBeenCalledTimes(1);
    expect(ev.listen).toHaveBeenCalledTimes(1);
  });
});
