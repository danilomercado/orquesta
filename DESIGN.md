# Design — Orquesta

Modo: Operate (herramienta de trabajo). Solo oscuro, sin tema claro. Prototipo en `design/prototype.html`, logo en `design/logo/`.

## Idea: dos tintas

Orquesta se dibuja como una impresión a tintas. El equipo es de N agentes configurables (nombre, modelo, rol, color) y cada uno elige su tinta de una paleta fija; donde el trabajo de uno cruza con la mirada del auditor aparece la tinta violeta.

Paleta de agentes (fija): naranja `#FF8A3D`, azul `#5B7CFF`, amarillo `#F5C84B`, rosa `#FF6FB5`, celeste `#4CC9F0`, lima `#B7E35A`. Por defecto Sonnet desarrolla en naranja y Opus audita en azul, pero el color lo elige el usuario por agente.

| Rol | Token | Valor | Uso |
|---|---|---|---|
| Agente que desarrolla | `--dev` | color del agente | líneas agregadas del diff, paso "Desarrollo", archivo seleccionado |
| Agente que audita | `--aud` | color del agente | marcadores de observación, paso "Auditoría" |
| Foco / violeta | `--ink-x` | `#C58BFF` | foco, acción principal y líneas marcadas por el auditor |
| Aceptar | `--ok` | `#38D39F` | solo estado aceptado |
| Rechazar | `--bad` | `#FF4D6D` | solo líneas borradas y estado rechazado |

`--dev` y `--aud` se pisan en runtime con el color de quien tiene cada rol.

Superficies (azul-violeta tintado, nunca gris neutro): `--ground #0C0B14`, `--panel #12101D`, `--raised #1A1728`, `--line #2A2640`, `--line-soft #201D33`. Texto: `--text #ECE8F5`, `--dim #A39CBD`, `--faint #8F88AB`.

Regla: la tinta del auditor nunca decora; aparece solo donde el auditor hizo algo. Si una línea tiene tinta violeta es porque un humano tiene que mirarla.

## Tipografía

- Marca y títulos: Bricolage Grotesque 700, tracking −0.02em.
- Interfaz: Geist 400/500/600, 13px base.
- Código, rutas, números de línea, terminales: Geist Mono 12–12.5px.
- Números tabulares en toda la interfaz.

## Estructura (pantalla principal)

1. Barra de título: marca, proyecto y rama.
2. Riel izquierdo: agentes del equipo con estado en vivo (por hooks): terminó, auditando, pidiendo permiso. El pedido de permiso se resuelve ahí mismo. Agregar y editar agentes (nombre, modelo, rol, color). Botón "Nueva tarea".
3. Centro: tarea y progreso en tres tramos (Desarrollo, Auditoría, Tu revisión), lista de archivos, diff por hunks con Aceptar/Rechazar, y las dos terminales abajo.
4. Derecha: observaciones del auditor. Cada una salta a su línea. Abajo, resumen y "Aplicar a main", que se habilita solo cuando todo está decidido.

Teclado: `J`/`K` archivo, `A` aceptar, `R` rechazar.

### Dos layouts

- Horizontal (1920×1080): las cuatro zonas en columnas, como arriba.
- Vertical (1080×1920): el riel pasa a una fila de agentes arriba, el centro ocupa el medio, las terminales se apilan en dos columnas y la auditoría baja con las decisiones a la derecha.
- Se elige por orientación (alto > ancho), no por breakpoints de ancho.

### Nueva tarea

Diálogo con el prompt, botón de micrófono (dictado local, onda mientras escucha, tocar para cortar), elección de quiénes trabajan y el worktree que se va a crear. `Ctrl+Enter` arranca.

## Logo

Dos anillos desplazados: la "O" de Orquesta hecha por dos agentes, con el cruce en tinta violeta. Variantes: marca (`orquesta-mark.svg`), ícono de app (`orquesta-appicon.svg`), logotipo (`orquesta-lockup.svg`). Pendiente: convertir el texto del logotipo a trazos con la tipografía final.

## Cuando se implemente

- Monaco con tema propio usando estos tokens; el diff de Monaco se reemplaza por hunks con acciones propias o se decora con las mismas tintas.
- xterm.js con la paleta de la interfaz.
- Respetar `prefers-reduced-motion` (ya contemplado en el prototipo).
- Los datos del prototipo son sintéticos.
