# Orquesta

App de escritorio personal (Windows) para orquestar agentes de Claude Code: abrís un proyecto, das un prompt (escrito o por voz) y un equipo configurable trabaja en un worktree propio. Uno desarrolla, otro audita en solo lectura, y Danilo acepta o rechaza los cambios en un diff.

## Stack
- Tauri 2 (Rust) + React + TypeScript + Vite. Estado con Zustand.
- Monaco (`@monaco-editor/react`, `DiffEditor`) empaquetado local, sin CDN.
- Terminales: xterm.js + crate `portable-pty` (ConPTY en Windows), corriendo el `claude` real.
- Git: el `git` instalado vía `std::process::Command`. Sin libgit2.
- Persistencia: JSON en la carpeta de datos de la app. Voz: Whisper local (fase 6).
- Versiones (fijadas en T1.1, exactas, sin `^`; no subir mayores sin preguntar):
  - Herramientas: Node 24.22.3, npm 11.19.1, Rust 1.99.1 (`rust-toolchain.toml`).
  - Front: React 19.3.1, TypeScript 6.0.3, Vite 8.4.2, `@vitejs/plugin-react` 6.3.1, `monaco-editor` 0.58.0, `@monaco-editor/react` 4.7.0, Vitest 5.1.2, jsdom 31.1.0, Testing Library (react 16.3.3, dom 10.4.2), ESLint 10.16.0, typescript-eslint 8.75.0, Prettier 3.10.2.
  - Tauri: `@tauri-apps/api` y `@tauri-apps/cli` 2.13.0; crates `tauri` =2.13.0, `tauri-plugin-dialog` =2.9.0, `tauri-build` =2.8.0, `serde` =1.0.230, `serde_json` =1.0.157 (el resto lo fija `Cargo.lock`).

## Comandos
- Instalar: `npm install`
- Local: `npm run tauri dev`
- Tests: `npm test` (Vitest) y `cargo test --manifest-path src-tauri/Cargo.toml`
- Lint / formato: `npm run lint`, `npm run format`, `cargo clippy -- -D warnings`, `cargo fmt --check`
- Auditoría de dependencias: `npm audit` y `cargo audit`
- Build: `npm run tauri build`

## Estructura
- `src-tauri/src/pty/`: crear, escribir, redimensionar y cerrar terminales.
- `src-tauri/src/agents/`: armar y lanzar comandos `claude` por rol.
- `src-tauri/src/hooks/`: servidor HTTP local que recibe los hooks de Claude Code.
- `src-tauri/src/git/`: cambios del worktree, versiones de archivo, restaurar, aplicar, descartar.
- `src-tauri/src/projects/`: proyectos recientes, equipos y tareas (JSON).
- `src/features/<feature>/`: team, terminal, changes, diff, tasks, audit, voice.
- `src/shared/`: tokens de diseño, cliente de comandos Tauri.
- `design/`: prototipo y logos. `DESIGN.md`: tokens y reglas visuales.

## Decisiones tomadas
- El worktree lo crea `claude --worktree <slug>`; la app no reimplementa worktrees.
- Equipo de N agentes por proyecto (nombre, modelo, rol, color). Por tarea: como máximo un "desarrolla" y un "audita".
- Modelos: lista cerrada `sonnet | opus | haiku` (alias de `claude --model`).
- El rol "audita" corre siempre con `--permission-mode plan` y `--tools "Read,Grep,Glob"` (sin herramientas de edición ni shell: aceptar el plan por error no le da con qué editar), más `--restricted` (herramientas de archivos confinadas al worktree y al `--add-dir`), `--setting-sources user` y `--strict-mcp-config` (no carga `.claude/` ni `.mcp.json` del worktree, que pudo escribir quien desarrolla, ni ningún servidor MCP; decisión de Danilo, 2026-12-18). No corre `git`: la app le genera el diff en un archivo temporal fuera del proyecto y le da lectura con `--add-dir`. Hay un test que verifica todo eso.
- Hooks: se pasan con `--settings` a un archivo temporal; nunca se toca `.claude/` del proyecto del cliente.
- La lógica vive en Rust; el front solo pide acciones por comandos Tauri y muestra estado.

## Seguridad (propia de esta app)
- Prohibido `--dangerously-skip-permissions` y `bypassPermissions`. Hay un test que lo verifica. Los permisos los aprueba Danilo en la terminal.
- El front nunca arma comandos ni rutas: Rust valida contra listas blancas y canonicaliza rutas dentro del proyecto o worktree.
- Servidor de hooks: solo `127.0.0.1`, puerto aleatorio, token por sesión; sin token se descarta.
- Tauri: CSP estricta y capabilities mínimas. Sin plugin de shell expuesto al front.
  - Excepción consciente: xterm.js 6 inyecta `<style>` dinámicos sin nonce, por eso `style-src` permite `'unsafe-inline'` y `dangerousDisableAssetCspModification: ["style-src"]`. `script-src` sigue estricto; no aflojar más sin preguntar.
  - Monaco corre su worker desde el bundle: la CSP suma `worker-src 'self'` (sin `blob:`).
- Sin telemetría ni red propia. Nada de contenido de archivos, prompts ni audio en logs.
- "Aplicar a main" y "Descartar worktree" siempre con confirmación explícita.

## Flujo de trabajo
- Seguí `PLAN.md`. Cada tarea: 1 a 3 archivos y unas 300 líneas como máximo (sin tests, lockfiles ni archivos generados). Si no entra, frená y proponé cómo partirla.
- Una tarea no está terminada sin tests (caso feliz y casos que fallan) y con tests, lint y build en verde. Al cerrarla, actualizá su estado en `PLAN.md`.
- Un lote: rama `feat/lote-N-<tema>` (o `feat/T#-<tema>` si es una sola tarea), un commit por tarea (`T2.1: <qué hace>`). Cada cambio en Rust va en su propio commit y el dev frena para la auditoría; lo que es solo pantalla va de corrido.
- Archivos con fin de línea LF.
- Commits sin `Co-Authored-By` ni ninguna atribución a Claude (configurado en `.claude/settings.json`).
- Nada de push, merge ni acciones destructivas sin el OK explícito de Danilo para ESE lote. Con el OK: push de la rama, merge `--no-ff` a `main` y push de `main`. No se borran ramas. No cambies decisiones de arquitectura ni sumes librerías sin preguntar.

## Cómo trabajamos
- La sesión principal corre en Opus (`claude --model opus`) y orquesta: no programa, reparte.
- Cada tarea la implementa el subagente `desarrollador` (Sonnet, `.claude/agents/`).
- Los encargos usan las plantillas de `docs/AGENTES.md`: el subagente no ve la conversación, así que el encargo lleva rama, tareas, qué leer, decisiones tomadas y qué no puede hacer.
- El desarrollador commitea cada tarea y frena. El subagente `auditor` (Opus, solo lectura) audita cada commit que toque lógica, datos persistidos, permisos, procesos o concurrencia (no estilos, textos ni layout). Devuelve hallazgos Alta/Media/Baja, bloqueantes y anotables, y un veredicto.
- Lo bloqueante lo arregla el desarrollador (`git commit --amend` si es el último commit; si no, `<T#>: arreglos de la auditoría`) y el auditor re-audita solo el arreglo. Lo anotable va al plan, sin código.
- Las decisiones de producto las toma Danilo: se le llevan en una tabla con recomendación. Si dice "hacé lo recomendado", el orquestador elige lo más simple y seguro y le cuenta qué eligió.
- Al cerrar el lote, el orquestador corre los controles completos (build sin warnings, formato, lint, typecheck, todos los tests) y, si hay pantallas, prueba visual en 1920 y 390. Después pide el OK para push y merge.
- Al cerrar cada tarea, el informe a Danilo incluye una explicación didáctica de qué se hizo y por qué: los conceptos nuevos (qué son, para qué sirven), cómo fluye el código paso a paso, las decisiones tomadas y sus alternativas, y qué mirar en el código para entenderlo. Danilo es técnico universitario en programación y quiere seguir aprendiendo la lógica, no solo recibir código.

## Errores frecuentes
- (vacío)
