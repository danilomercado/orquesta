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
  - Front: React 19.3.1, TypeScript 6.0.3, Vite 8.4.2, `@vitejs/plugin-react` 6.3.1, Vitest 5.1.2, jsdom 31.1.0, Testing Library (react 16.3.3, dom 10.4.2), ESLint 10.16.0, typescript-eslint 8.75.0, Prettier 3.10.2.
  - Tauri: `@tauri-apps/api` y `@tauri-apps/cli` 2.13.0; crates `tauri` =2.13.0, `tauri-build` =2.8.0, `serde` =1.0.230, `serde_json` =1.0.157 (el resto lo fija `Cargo.lock`).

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
- El rol "audita" corre siempre con `--permission-mode plan`.
- Hooks: se pasan con `--settings` a un archivo temporal; nunca se toca `.claude/` del proyecto del cliente.
- La lógica vive en Rust; el front solo pide acciones por comandos Tauri y muestra estado.

## Seguridad (propia de esta app)
- Prohibido `--dangerously-skip-permissions` y `bypassPermissions`. Hay un test que lo verifica. Los permisos los aprueba Danilo en la terminal.
- El front nunca arma comandos ni rutas: Rust valida contra listas blancas y canonicaliza rutas dentro del proyecto o worktree.
- Servidor de hooks: solo `127.0.0.1`, puerto aleatorio, token por sesión; sin token se descarta.
- Tauri: CSP estricta y capabilities mínimas. Sin plugin de shell expuesto al front.
- Sin telemetría ni red propia. Nada de contenido de archivos, prompts ni audio en logs.
- "Aplicar a main" y "Descartar worktree" siempre con confirmación explícita.

## Flujo de trabajo
- Seguí `PLAN.md`. Cada tarea: 1 a 3 archivos y unas 300 líneas como máximo (sin tests, lockfiles ni archivos generados). Si no entra, frená y proponé cómo partirla.
- Una tarea no está terminada sin tests (caso feliz y casos que fallan) y con tests, lint y build en verde. Al cerrarla, actualizá su estado en `PLAN.md`.
- Una tarea: rama `feat/T1.2-<tema>`, implementá, probá, informá y frená. Un lote: rama `feat/lote-N-<tema>`, un commit por tarea (`T2.1: <qué hace>`).
- Commits sin `Co-Authored-By` ni ninguna atribución a Claude (configurado en `.claude/settings.json`).
- El merge a `main` lo hace Danilo. Nada destructivo sin preguntar. No cambies decisiones de arquitectura ni sumes librerías sin preguntar.

## Cómo trabajamos
- La sesión principal corre en Opus (`claude --model opus`) y orquesta: no programa, reparte.
- Cada tarea la implementa el subagente `desarrollador` (Sonnet, `.claude/agents/`).
- Después, el subagente `auditor` (Opus, solo lectura) revisa el diff. Si marca algo GRAVE, vuelve al desarrollador y se re-audita.
- Con tests, lint y build en verde y la auditoría aprobada: commit de la tarea y push de la rama. El merge a `main` lo hace Danilo.
- Al cerrar cada tarea, el informe a Danilo incluye una explicación didáctica de qué se hizo y por qué: los conceptos nuevos (qué son, para qué sirven), cómo fluye el código paso a paso, las decisiones tomadas y sus alternativas, y qué mirar en el código para entenderlo. Danilo es técnico universitario en programación y quiere seguir aprendiendo la lógica, no solo recibir código.

## Errores frecuentes
- (vacío)
