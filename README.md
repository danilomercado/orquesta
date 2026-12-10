# Orquesta

App de escritorio personal (Tauri + React + Monaco) que orquesta agentes de Claude Code: un agente Sonnet desarrolla, uno Opus audita, y ves las terminales, el estado de cada agente y los diffs para aceptar o rechazar.

La idea nació de una frustración: armar worktrees, terminales y flujos de revisión a mano es lento. Orquesta lo resuelve con Claude Code directamente: le das un prompt, un agente trabaja en su propio worktree y otro lo audita.

## Cómo funciona

1. **Abrís un proyecto y escribís un prompt.** Elegís la carpeta del repo y qué querés que se haga.
2. **Worktree automático.** Cada agente corre con `claude --worktree`, así trabaja aislado en su propia rama sin pisar tu copia de trabajo.
3. **Hooks para saber qué hace cada agente.** Se usan los hooks de Claude Code para mostrar en vivo el estado (pensando, editando, esperando permiso, terminado).
4. **Auditoría con Opus.** Cuando Sonnet termina, un agente Opus revisa los cambios y deja sus observaciones.
5. **Revisión de diffs.** Ves los cambios en un editor Monaco y aceptás o rechazás cada uno antes de que lleguen a tu rama.

## Stack

- [Tauri 2](https://tauri.app/) para la app de escritorio
- React + TypeScript + Vite para la interfaz
- [Monaco](https://microsoft.github.io/monaco-editor/) para editor y diffs
- [xterm.js](https://xtermjs.org/) para las terminales
- [portable-pty](https://crates.io/crates/portable-pty) para lanzar los procesos en un pseudo-terminal

## Estado

En planificación, MVP en desarrollo. Todavía no hay una versión usable.

## Seguridad

- Nunca usa `--dangerously-skip-permissions`: los permisos de Claude Code se respetan y los aprobás vos.
- Sin telemetría.
- Todo corre en local, en tu máquina.

## Licencia

Pendiente de definir.
