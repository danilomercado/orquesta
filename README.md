<p align="center">
  <img src="design/logo/orquesta-mark.svg" alt="Orquesta" width="96">
</p>

<h1 align="center">Orquesta</h1>

<p align="center">
  Un equipo de agentes de Claude Code, uno desarrolla, otro audita y vos decidís en el diff.<br>
  App de escritorio para Windows, hecha con Tauri, React y Monaco.
</p>

> **Estado: en construcción.** La app todavía no tiene el flujo completo. Las capturas de este README son del **prototipo de diseño** (`design/prototype.html`), con datos de demostración. Sirven para mostrar hacia dónde va el producto, no lo que ya funciona.

![Pantalla principal de Orquesta: equipo de agentes, diff, observaciones del auditor y terminales](docs/screenshots/01-principal.png)

## Qué es

Orquesta es una app de escritorio personal para trabajar con [Claude Code](https://claude.com/claude-code) sin armar nada a mano. Abrís un proyecto, escribís (o dictás) un prompt y un equipo de agentes se pone a trabajar:

- Un agente **desarrolla** en su propio worktree de git, así no toca tu copia de trabajo.
- Otro agente **audita** lo que hizo, en modo solo lectura.
- Vos ves el estado de cada uno, sus terminales reales y los cambios, y **aceptás o rechazás bloque por bloque** antes de que algo llegue a tu rama.

Por defecto Sonnet desarrolla y Opus audita, pero el equipo es configurable.

## Cómo funciona

1. **Abrís un proyecto y escribís el prompt.** Elegís la carpeta de un repo git y qué querés que se haga. También podés dictarlo por voz (transcripción local, el audio no sale de tu PC).
2. **Worktree automático.** El agente que desarrolla corre con `claude --worktree`, en una rama aparte. No tenés que crear worktrees ni terminales a mano.
3. **Estado en vivo.** Orquesta usa los hooks de Claude Code para mostrar qué hace cada agente: trabajando, esperando permiso, terminó. Los pedidos de permiso se resuelven ahí mismo, en la tarjeta del agente.
4. **Auditoría de solo lectura.** Cuando el desarrollo termina, el agente con rol "audita" revisa el diff con `--permission-mode plan` y deja observaciones por severidad. Cada una salta a su línea.
5. **Decidís vos.** Aceptás o rechazás cada bloque del diff (atajos `J`/`K` para moverte, `A` aceptar, `R` rechazar). **Aplicar a main** se habilita recién cuando todo está decidido.

### El diff, con las observaciones del auditor

Las líneas marcadas por el auditor llevan un número que lo une con su observación en el panel derecho. Si una línea tiene tinta violeta es porque una persona tiene que mirarla.

![Diff con una observación del auditor resaltada y un bloque aceptado](docs/screenshots/02-diff-observaciones.png)

### Aceptar, rechazar y aplicar

Cada archivo muestra un marcador de estado (aceptado, rechazado, pendiente). Con todo decidido se habilita **Aplicar a main**; **Descartar worktree** borra el worktree y su rama (con confirmación).

![Un bloque rechazado en login.ts y el botón Aplicar a main habilitado](docs/screenshots/05-aplicar.png)

### Nueva tarea, con voz

Un prompt, elegir quiénes trabajan y arrancar (`Ctrl+Enter`). El diálogo te muestra el nombre del worktree que se va a crear. El micrófono muestra una onda mientras escucha y se corta al tocarlo.

![Diálogo de nueva tarea con el prompt dictado y los agentes elegidos](docs/screenshots/03-nueva-tarea.png)

### Un equipo a tu medida

Cada agente tiene nombre, modelo, rol y color. Solo uno desarrolla y solo uno audita por tarea; el resto puede escribir tests, documentar o hacer otra cosa.

![Diálogo para editar un agente: nombre, modelo, rol y color](docs/screenshots/04-editar-agente.png)

### Monitor vertical

El layout se elige por orientación: en una pantalla vertical (1080×1920) el equipo pasa a una fila arriba, las terminales se apilan y la auditoría baja junto a las decisiones.

![Orquesta en una pantalla vertical de 1080×1920](docs/screenshots/06-vertical.png)

## Diseño: "dos tintas"

Orquesta se dibuja como una impresión a tintas. Cada agente elige su color de una paleta fija; por defecto, **Sonnet es naranja** (`#FF8A3D`) y **Opus es azul** (`#5B7CFF`). Donde el trabajo de uno cruza con la mirada del otro aparece la tinta **violeta** (`#C58BFF`), que también marca el foco y la acción principal. El logo son dos anillos desplazados: la "O" hecha por dos agentes, con el cruce en violeta.

Siempre en modo oscuro. Tipografías: Bricolage Grotesque (marca y títulos), Geist (interfaz) y Geist Mono (código). El detalle está en [`DESIGN.md`](DESIGN.md) y el producto en [`PRODUCT.md`](PRODUCT.md).

## Stack

- [Tauri 2](https://tauri.app/): app de escritorio, backend en Rust
- React + TypeScript + Vite: interfaz
- [Monaco](https://microsoft.github.io/monaco-editor/): editor y diffs
- [xterm.js](https://xtermjs.org/): terminales
- [portable-pty](https://crates.io/crates/portable-pty): pseudo-terminales para lanzar `claude`
- Whisper local (whisper.cpp) para dictar prompts, más adelante

## Seguridad

- Nunca usa `--dangerously-skip-permissions`: los permisos de Claude Code se respetan y los aprobás vos.
- El auditor corre en modo plan: lee y opina, no edita tu proyecto.
- El servidor de hooks escucha solo en `127.0.0.1` y exige un token por sesión.
- Sin telemetría. Todo corre en tu máquina.

## Estado y roadmap

El plan completo está en [`PLAN.md`](PLAN.md), con tareas chicas y criterios de aceptación.

| Fase | Qué incluye | Estado |
|---|---|---|
| 0. Verificar lo incierto | Spike de Claude Code en Windows: worktrees, hooks y modo plan | Hecho |
| 1. Base del proyecto | App Tauri vacía, lint, formato, tests y CI; tokens y layout; terminal real con PTY y xterm.js | En curso (proyecto y CI listos, en una rama) |
| 2. Proyecto, equipo y tarea | Abrir proyecto, equipo editable, lanzar la tarea, diálogo "Nueva tarea" | Pendiente |
| 3. Estado de cada agente | Servidor de hooks y estado en vivo | Pendiente |
| 4. Revisar y decidir | Cambios del worktree, diff en Monaco, rechazar, aplicar y descartar | Pendiente |
| 5. Auditoría | Lanzar el auditor y mostrar sus observaciones | Pendiente |
| 6. Voz y pulido | Dictado local, decisión por bloque, avatares, logo y animaciones | Pendiente |
| 7. Cierre | Revisión de seguridad e instalador | Pendiente |

## Desarrollo

El código de la app todavía no está en `main`: la base del proyecto (tarea T1.1) vive en la rama `feat/T1.1-proyecto-tauri` hasta que se mergee. Las instrucciones para correrla se agregan acá cuando llegue.

## Licencia

[MIT](LICENSE) © 2026 Danilo Mercado.
