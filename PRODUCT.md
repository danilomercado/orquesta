# Product

<!-- impeccable:product-schema 1 -->

> Nota: inferido del pedido de Danilo en el chat del proyecto (no hubo ronda de preguntas interactiva). Lo marcado como [supuesto] está pendiente de confirmar.

## Platform

web

## Stack

Tauri 2 + React + TypeScript + Vite. Monaco (editor y diffs), xterm.js (terminales), portable-pty (backend). Decidido por el usuario.

## Users

Una sola persona: Danilo, desarrollador que ya trabaja con Claude Code en la terminal. Usa la app en su PC con Windows, sesiones largas, en pantalla de escritorio, varios agentes en paralelo. [supuesto] Más adelante podría abrirse a otros devs.

## Product Purpose

Orquestar agentes de Claude Code sin armar nada a mano: abrir un proyecto, escribir un prompt, y que un equipo de agentes configurable trabaje: uno desarrolla en su worktree mientras otro audita (por defecto Sonnet desarrolla y Opus audita). El prompt se escribe o se dicta por voz (Whisper local). El usuario ve las terminales, el estado de cada agente y los diffs, y acepta o rechaza. Éxito: pasar de prompt a cambio revisado en minutos, sin crear worktrees ni terminales a mano.

## Positioning

Alternativas como Orca obligan a configurar todo a mano. Orquesta trae el flujo armado: desarrolla un agente, audita otro, el humano decide en el diff.

## Operating Context

Claude Code con `claude --worktree`, hooks para eventos de cada agente, terminales reales (pty), repos git locales. Todo local.

## Capabilities and Constraints

- Abrir proyecto + prompt (escrito o por voz, Whisper local); worktree automático.
- Equipo de N agentes por proyecto: nombre, modelo, rol y color editables.
- Estado en vivo por agente (hooks): pensando, editando, esperando permiso, terminado.
- Auditoría de solo lectura por el agente con rol "audita" sobre lo que hizo el que desarrolla.
- Revisión de diffs con aceptar/rechazar.
- Nunca usa `--dangerously-skip-permissions`. Sin telemetría. Todo local (el audio de voz no sale de la PC).
- Licencia sin definir.

## Brand Commitments

- Nombre: Orquesta.
- Modo oscuro siempre (pedido explícito del usuario). No hay tema claro.
- Moderno, con identidad propia, no un clon genérico de editor.
- Español rioplatense en la interfaz y el README. [supuesto]

## Evidence on Hand

No hay capturas, usuarios ni métricas. Todo dato en los diseños es demostración sintética.

## Product Principles

1. El humano decide en el diff: los agentes proponen, nunca aplican solos.
2. Ver qué hace cada agente de un vistazo, sin abrir nada.
3. Cero configuración para el caso común; el flujo ya viene armado.
4. Local y sin sorpresas: permisos visibles, nada sale de la máquina.

## Accessibility & Inclusion

Contraste AA sobre fondo oscuro, uso completo por teclado, estados que no dependan solo del color.
