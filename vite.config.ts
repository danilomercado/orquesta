/// <reference types="vitest/config" />
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import process from "node:process";

const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    // App de escritorio: el bundle se carga del disco local, no por red.
    // xterm.js lleva el chunk principal a ~590 kB y Monaco (chunk aparte, carga perezosa) a
    // ~2,8 MB; el aviso por defecto (500 kB) no aplica a un bundle local.
    chunkSizeWarningLimit: 2900,
  },
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.{ts,tsx}"],
  },
});
