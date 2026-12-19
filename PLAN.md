# Plan de Orquesta

MVP: un proyecto, un equipo (por defecto Sonnet desarrolla y Opus audita), diff con aceptar o rechazar. Lo lindo (voz, avatares, animaciones) va después del flujo de punta a punta.

Regla para todas las tareas: al cerrarla se le explica a Danilo qué se hizo y por qué (conceptos nuevos, flujo del código paso a paso, decisiones y alternativas, qué mirar en el código). Ver "Cómo trabajamos" en `CLAUDE.md`.

## Fase 0: verificar lo incierto

### T0.1 Spike manual de Claude Code en Windows
- Objetivo: confirmar las piezas de las que depende todo, sin escribir código de la app.
- Archivos: `docs/spike.md` (resultado de cada prueba, con el comando exacto y lo que pasó).
- Detalle: probar en un repo descartable con al menos un commit:
  1. `claude --worktree prueba --model sonnet` desde cmd: crea `.claude/worktrees/prueba` y rama `worktree-prueba`.
  2. `claude --settings <archivo.json>` con un hook `http` en `PostToolUse` y `Stop` hacia un servidor local de prueba: ¿llega el JSON? ¿se pueden mandar headers (para el token)? Si no, probar hook `command` con `curl`.
  3. `claude --model opus --permission-mode plan` dentro del worktree: confirma que no edita.
  4. `--version` de Claude Code usado, para anotarlo.
- Seguridad: repo descartable, nunca un proyecto de cliente.
- Criterios de aceptación: `docs/spike.md` dice sí o no a cada punto, con evidencia. Si algo falla, proponer alternativa antes de seguir.
- Tests: no aplica (es verificación manual).
- Estado: hecho (ver `docs/spike.md`)

### T0.2 Flujo de agentes
- Objetivo: prompts fijos del desarrollador y del auditor (`docs/AGENTES.md`) y reglas de trabajo alineadas con el playbook de Danilo en `CLAUDE.md` y `.claude/agents/`.
- Estado: hecho

### T0.3 Fin de línea LF
- Objetivo: `.gitattributes` con `eol=lf` para que el checkout no deje archivos en CRLF aunque `core.autocrlf` esté activo.
- Estado: hecho

## Fase 1: base del proyecto

### T1.1 Proyecto Tauri + herramientas de calidad + CI
- Objetivo: app vacía que abre una ventana, con lint, formato, tests y CI corriendo.
- Archivos: scaffold de `create-tauri-app` (React + TS), configs de ESLint/Prettier y Vitest, `.github/workflows/ci.yml`.
- Detalle: CI en `windows-latest` que corre lint, `cargo fmt --check`, `cargo clippy -D warnings`, tests de front y Rust, y build. Fijar versiones vigentes y anotarlas en CLAUDE.md.
- Seguridad: CSP estricta en `tauri.conf.json`; capabilities solo las por defecto de la ventana.
- Criterios de aceptación: `npm run tauri dev` abre la ventana; CI verde en un push.
- Tests: uno trivial de front y uno de Rust para que el pipeline corra.
- Estado: hecho (rama `feat/T1.1-proyecto-tauri`). Lint, formato, tests de front y Rust, clippy y build en verde; CI verde en GitHub; `npm run tauri dev` confirmado por Danilo.

### T1.2 Tokens "dos tintas" y layout vacío
- Objetivo: el esqueleto visual: barra de título, equipo, centro, auditoría, con las dos orientaciones.
- Detalle: tokens y reglas de `DESIGN.md`; Bricolage Grotesque, Geist y Geist Mono empaquetadas (nada de Google Fonts en runtime). Vertical cuando alto > ancho, como en `design/prototype.html`.
- Criterios de aceptación: se ve igual al prototipo sin datos, en 1920×1080 y 1080×1920.
- Partida en tres por tamaño (lote `feat/lote-1-tokens-layout`):

#### T1.2a Tokens y fuentes
- Archivos: `src/shared/tokens.css`, `src/main.tsx`, fuentes woff2 + licencias OFL en `src/assets/fonts/`.
- Tests: valores de los tokens, fuentes existentes y nada cargado de la red.
- Estado: hecho

#### T1.2b Layout horizontal vacío
- Archivos: `src/App.tsx`, `src/App.css`.
- Tests: render de las cuatro zonas sin datos; acciones deshabilitadas.
- Estado: hecho

#### T1.2c Layout vertical por orientación
- Archivos: `src/App.tsx`, `src/App.css`.
- Tests: render en ambas orientaciones y cambio al redimensionar.
- Estado: hecho

### T1.3 Módulo PTY en Rust
- Objetivo: crear, escribir, redimensionar y cerrar terminales desde comandos Tauri.
- Archivos: `src-tauri/src/pty/mod.rs`, registro en `lib.rs`.
- Detalle: `portable-pty`. La salida se emite al front (en T1.3b pasó a un `Channel`). Solo se puede escribir o cerrar una terminal que la app creó.
- Seguridad: el programa a lanzar no viene del front (en esta tarea, un `cmd` de prueba fijo).
- Criterios de aceptación: abrir, escribir `echo hola`, recibir la salida, cerrar.
- Tests: id inexistente devuelve error; cerrar dos veces no rompe.
- Estado: hecho. `PtyManager` (portable-pty =0.9.0) testeable con callback, más comandos async `pty_open/write/resize/close` (I/O fuera del hilo principal) y evento `pty-output`; programa fijo `cmd.exe`; cerrar es idempotente. Auditoría (commit 2fcd0f8): aprobada con anotaciones, sin bloqueantes.
- Anotaciones de la auditoría: todas resueltas en T1.3b (ver abajo).

### T1.3b Arreglos de la auditoría de T1.3
- Objetivo: resolver las anotaciones de la auditoría de T1.3 antes de conectar el front.
- Archivos: `src-tauri/src/pty/mod.rs`, `src-tauri/src/lib.rs`.
- Detalle: la salida va por un `tauri::ipc::Channel<PtyEvent>` que el front pasa a `pty_open` (se quita el evento global `pty-output`). `PtyEvent` es un enum con etiqueta `kind`: `{"kind":"data","data":"..."}` y `{"kind":"exit","code":N}` (aviso cuando el programa termina solo). `close_all` en `RunEvent::Exit`. Topes: rows 1..=500, cols 1..=1000, `pty_write` <= 64 KiB.
- Tests: topes (en el límite pasa, uno más falla), close concurrente con write, close_all (hijos terminados), aviso de salida, lista exacta de campos del mensaje, e2e con `set /a 31337*2` -> `62674`.
- Estado: hecho. Resuelve todas las anotaciones de T1.3 (Channel, `RunEvent::Exit`, `62674`, topes, aviso de salida, tests de concurrencia y de cierre del gestor). Auditoría (commit ee87126): aprobada con anotaciones, sin bloqueantes.
- Anotaciones de la auditoría (pendientes):
  - Media, antes de lanzar `claude` (T2.4) [aprobado, a implementar antes de T2.4: Danilo aprobó el crate `windows-sys`, versión exacta a fijar al implementarlo]: `kill` de portable-pty hace `TerminateProcess` solo sobre `cmd.exe`; los nietos (node de `claude`, servidores MCP, `git`) pueden sobrevivir, sobre todo al salir de la app (`process::exit` llega antes de `ClosePseudoConsole`) o si la app muere sin `RunEvent::Exit`. Arreglo: meter al hijo en un Job Object con `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Necesita `windows-sys` (crate nuevo) o `unsafe` mínimo: decisión de Danilo.
  - Media: sesiones huérfanas si el front se recarga o se desmonta sin `pty_close` (el error de `on_event.send` se ignora y no hay tope de terminales). Arreglo en Rust: si `send` falla, cerrar la sesión; tope de terminales abiertas (p. ej. 16). En T1.4 el front cierra siempre al desmontar.
  - Baja: el aviso `exit` depende de una espera de 150 ms; con la PC cargada puede llegar `data` después de `exit`, o `exit` justo después de `close`. Arreglo: que el lector mande `Exit` al ver EOF tras soltar el pseudoconsole, sin `sleep`.
  - Baja: UTF-8 con un byte inválido y un carácter cortado en el mismo bloque da dos U+FFFD, y el corte multibyte no tiene test. Arreglo: función pura `split_utf8` con tests ("ñ" partida, `0xFF` en el medio).
  - Baja: tests débiles: el tope de `write` se prueba con un id inexistente (comparar el mensaje), `close_concurrente_con_write` sin `Barrier` y ventana de 600 ms atada a los `sleep` del vigilante.

### T1.4 Terminal xterm.js conectada
- Objetivo: ver una terminal real en el centro.
- Archivos: `src/features/terminal/usePty.ts`, `src/features/terminal/Terminal.tsx`, `src/features/terminal/Terminal.test.tsx`, montaje en `src/App.tsx` (+ estilo en `src/App.css`).
- Detalle: xterm.js con fit addon; resize al cambiar tamaño.
- Criterios de aceptación: escribir en la terminal y ver la salida; redimensionar sin cortar líneas.
- Tests: el hook llama a resize al cambiar tamaño; limpia al desmontar.
- Hecho: `@xterm/xterm` 6.0.0 y `@xterm/addon-fit` 0.11.0 (exactos). El hook abre `pty_open` con el tamaño del fit y un `Channel` (`onmessage` asignado antes de invocar); `data` -> `term.write`, `exit` -> aviso con el código y corta el input. El input previo al id se encola y se envía en orden; pegados grandes se parten en trozos de 16384 para no pasar los 64 KiB. Resize con `ResizeObserver` + `requestAnimationFrame`, recortado a rows 1..500 y cols 1..1000, solo se llama a `pty_resize` si cambia. Al desmontar: `pty_close` (también si el id llega tarde), observer desconectado, dispose de listeners y terminal, Channel ignorado (seguro con StrictMode). Errores de invoke se muestran en la terminal.
- Padding: 8px en `.xterm-host .xterm` (no en el contenedor: el fit addon descuenta el padding del elemento `.xterm`; en el padre la terminal se desbordaría) con fondo `var(--panel)`, igual al tema de xterm. `box-sizing: border-box` para que el padding no se sume al 100 % de alto; fondo `--panel` también en `.xterm-viewport` (absoluto, cubría el padding en negro); reajuste con `document.fonts.ready` porque el primer `fit()` mide con la fuente de respaldo antes de que cargue Geist Mono.
- CSP: xterm.js 6 inyecta `<style>` dinámicos sin nonce; commit previo `T1.4: CSP permite estilos inline para xterm.js` agrega `'unsafe-inline'` a `style-src` de producción y `dangerousDisableAssetCspModification: ["style-src"]`. `script-src` sigue estricto.
- Estado: hecho. Prueba visual sobre el build de producción en 1920 y 390 (`62674`, sin violaciones de CSP, sin procesos vivos al cerrar). Auditoría: CSP (c56ca60) aprobada; terminal requirió cambios (writes serializados con cadena de promesas, resize antes del id, no partir pares sustitutos) y tras el amend (dbcba79) aprobada con anotaciones. Padding (235f28e): aprobado con anotaciones.
- Anotaciones de la auditoría (pendientes):
  - Media (Rust, sube de prioridad): PTY huérfano al recargar el webview (F5 o recarga completa de Vite; `App.tsx` exporta `esVertical`, así que cada edición recarga la página). Ver la anotación de T1.3b: cerrar la sesión si `on_event.send` falla, o `pty_close_all` al cargar el front.
  - Baja: un `requestAnimationFrame` puede quedar vivo tras desmontar (`programado` se pone en false en el `ajustar()` directo). Ya inofensivo: `ajustar` empieza con `if (!activo) return` (235f28e). Falta: no tocar `programado` dentro de `ajustar` (callback propio del frame) y cancelar `frame` siempre en el cleanup.
  - Media: falta test del guard `if (!activo) return`: resolver `document.fonts.ready` después de desmontar y comprobar que no hay `fit` ni `pty_resize`. Si se borra el guard, hoy ningún test falla.
  - Baja: en los tests "color del tema" y "al cargar las fuentes", `vi.restoreAllMocks()` y el borrado de `document.fonts` van al final del test y no en `afterEach`/`finally`; si un `expect` falla, el mock contamina los tests siguientes.
  - Baja: falta test de que un write encolado se descarta si llega `exit` o se desmonta con otro write pendiente (el código ya lo hace).
  - Baja: si el PTY muere antes del `exit`, un pegado de N trozos muestra N avisos de error.
  - Baja: 4 archivos de producción en vez de 1 a 3 (usePty.ts, Terminal.tsx, +3 en App.tsx, +4 en App.css; ~154 líneas).
  - Baja: el bundle JS pasó de 223 kB a 559 kB (154 kB gzip) y Vite avisa del chunk > 500 kB (resuelto en T1.5).
  - Decisión de Danilo: la terminal queda sin botón de reabrir tras `exit` hasta T2.4.

### T1.5 Build sin warnings
- Objetivo: `npm run build` y `tauri build` sin avisos.
- Archivos: `src-tauri/tauri.conf.json`, `vite.config.ts`.
- Detalle: `identifier` pasa de `com.orquesta.app` a `com.orquesta.desktop` (terminar en `.app` choca con la extensión de bundle de macOS; el identificador define la carpeta de datos de la app y todavía no se persiste nada, T2.1 no empezó). `build.chunkSizeWarningLimit: 700` en Vite (app de escritorio, el bundle se carga del disco; xterm.js lleva el chunk a ~560 kB).
- Decisiones de Danilo: aprobado el crate `windows-sys` (versión exacta a fijar al implementarlo) para un Job Object con `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, requisito antes de T2.4 (ver anotación Media de T1.3b); la terminal queda sin botón de reabrir tras `exit` hasta T2.4.
- Estado: hecho (falta `tauri build` de Danilo).

### Lote 3: PTY robusto (`feat/lote-3-pty-robusto`)
Resuelve las anotaciones pendientes de T1.3b y T1.4 antes de la Fase 2. Decisión de Danilo (2026-12-14): va antes de T2.1.

#### T1.6 Job Object: matar el árbol de procesos
- Objetivo: al cerrar una terminal o salir de la app (aunque muera sin `RunEvent::Exit`) no sobrevive ningún nieto (node de `claude`, MCP, `git`).
- Archivos: `src-tauri/Cargo.toml`, `src-tauri/src/pty/job.rs` (nuevo), `src-tauri/src/pty/mod.rs`.
- Detalle: crate `windows-sys` (aprobado por Danilo; versión exacta, preferir una que ya esté en `Cargo.lock`, solo las features necesarias) solo en `[target.'cfg(windows)'.dependencies]`. Un Job Object por terminal con `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`; el hijo se asigna al job apenas se lanza; el handle del job vive en la sesión y se cierra al cerrarla (eso mata el árbol). `unsafe` mínimo, encapsulado en `job.rs` con un tipo dueño del handle (`Drop` cierra) y comentario `// SAFETY:` en cada bloque.
- Tests: cerrar la terminal mata a un nieto (p. ej. `cmd /c start /b ping -n 30 127.0.0.1` y comprobar por PID que ya no existe); `close_all` idem; error al crear el job se informa sin dejar el hijo vivo.
- Estado: hecho (`windows-sys` =0.61.2, features `Win32_Foundation`, `Win32_Security`, `Win32_System_JobObjects`, `Win32_System_Threading`; ya estaba en `Cargo.lock`, sin duplicar). Job creado antes del spawn; si asignar falla se mata al hijo y `open` devuelve error. Arreglos de la auditoría: la asignación usa el handle de portable-pty (`as_raw_handle`, sin reabrir por PID), el camino de error de `open` es `open_with` con asignación inyectable y tiene test, `process_ids` usa `offset_of!`, y el comentario de la ventana spawn→asignación aclara que no hay `CREATE_SUSPENDED` y que en T2.4 se verifica con `claude`.
- Anotaciones de la auditoría (pendientes):
  - Media, en T2.4: portable-pty llama a `CreateProcessW` sin `CREATE_SUSPENDED`; lo que `claude` lance antes de `assign_handle` queda fuera del job. Al cambiar a `claude`, test con `process_ids()` de que los procesos de arranque quedan en el job; si escapan, evaluar un wrapper que se autoasigne antes de lanzar `claude`.
  - Baja, decisión de producto de Danilo en T2.4: `KILL_ON_JOB_CLOSE` también cierra navegadores o editores lanzados desde la terminal (`claude /login`, `start https://...`, `code .`) si no estaban abiertos.
  - Solo Windows: `compile_error!` fuera de Windows (ya puesto en `pty/mod.rs`).

#### T1.7 Sesiones huérfanas y tope de terminales
- Objetivo: ningún PTY queda vivo sin un front que lo escuche.
- Archivos: `src-tauri/src/pty/mod.rs`, `src-tauri/src/lib.rs`.
- Detalle: (1) si `on_event.send` falla, el lector cierra la sesión; (2) `on_page_load` con `PageLoadEvent::Started` llama a `close_all` (cubre F5 y la recarga de Vite: el Channel viejo puede no dar error); (3) tope de 16 terminales abiertas, `pty_open` devuelve error claro al pasarlo.
- Tests: send que falla cierra la sesión; abrir 16 pasa y la 17 falla; tras cerrar una se puede abrir otra.
- Estado: hecho. El lector recibe el mapa (`Arc<Mutex<HashMap>>`) y su id y cierra con `close_session` si el callback devuelve `false` (`send` fallido); `on_page_load` Started cierra todo (una sola ventana hoy: con más webviews, cerrar solo las de `webview.label()`); tope 16 con reserva de cupo bajo el lock del mapa (`reserved` + `Reservation` que se libera si `open` falla). Arreglos de la auditoría: época (`epoch`) que sube en `close_all` y hace descartar la sesión de un `open` en curso durante F5; el vigilante cierra la sesión tras `Exit` (libera cupo y job); el lector suelta el reader antes de cerrar.
- Anotaciones de la auditoría (pendientes):
  - Baja: `opens_concurrentes_nunca_superan_el_tope` es test de humo; sin el lock pasaría casi siempre (la ventana chequeo→`fetch_add` es de ns). Si se quiere determinista, hook de pausa solo para tests.
  - Baja: el cierre por "send falló" casi solo se activa al cerrar la app; la protección real ante F5 es `on_page_load` + la época.
  - Baja (pasa a T1.9, front): aviso falso "No se pudo enviar/redimensionar" si un `write`/`resize` en vuelo llega después de que el vigilante cerró la sesión por exit; arreglo: no avisar si `terminado` ya es true.
  - Baja (resuelta en T1.8): `close_session` por fin del programa debe ocurrir después de que el lector entregó toda la salida (EOF), no por tiempo.

#### T1.8 Aviso de salida sin `sleep` y UTF-8 partido
- Objetivo: orden garantizado (`data` siempre antes de `exit`, nada después de `close`) y decodificación correcta.
- Archivos: `src-tauri/src/pty/mod.rs` (y `src-tauri/src/pty/utf8.rs` si conviene separar).
- Detalle: el lector manda `Exit` al ver EOF, sin las esperas de 150/100 ms. Función pura `split_utf8(&[u8]) -> (String, Vec<u8>)` que devuelve el texto válido y los bytes de un carácter cortado al final; un byte inválido en el medio da un solo U+FFFD. Tests débiles de T1.3b: el tope de `write` contra una sesión real comparando el mensaje, `close_concurrente_con_write` con `Barrier`, sin ventanas atadas a `sleep`.
- Tests: "ñ" partida entre dos bloques, `0xFF` en el medio, emoji de 4 bytes cortado en cada posición, bloque vacío; `exit` llega después de toda la `data`.
- Estado: hecho. El vigilante, al ver terminar al hijo, suelta el master (ClosePseudoConsole), espera el EOF del lector (canal que se desconecta cuando el lector termina; tope de seguridad 5 s), manda `Exit` y recién entonces cierra la sesión. `Gate` (`closed` + lock de emisión) garantiza que nada sale después de `close`. `split_utf8` en `pty/utf8.rs`. Tests débiles de T1.3b reforzados (mensaje exacto del tope, `Barrier`, sin ventanas con `sleep`). Arreglos de la auditoría: `close_all_detached` (kill en otro hilo) para `on_page_load` por el riesgo de deadlock con el hilo de UI (p. ej. `tauri/tracing`), `RunEvent::Exit` usa `close_all_on_exit` (suelta solo el job) y `close_all` sincrónico queda para Drop y tests; carácter cortado en EOF da un solo U+FFFD; el timeout sella la sesión con `Exit` en su turno; el master se suelta fuera de su lock; tests más estrictos. Segunda ronda: `close_all_on_exit` (suelta solo el job, sin compuerta ni espera) para `RunEvent::Exit`; el vigilante cierra la sesión también si `try_wait` da error.
- Anotaciones de la auditoría (pendientes):
  - Baja: `nada_llega_despues_de_close` no vigila el intervalo entre que `close` vuelve y `cerrado.store(true)`; sirve para mutaciones gruesas del Gate.

#### T1.9 Tests pendientes de la terminal (front)
- Objetivo: cerrar las anotaciones Media/Baja de T1.4 que son del front.
- Archivos: `src/features/terminal/usePty.ts`, `src/features/terminal/Terminal.test.tsx`.
- Detalle: no tocar `programado` dentro de `ajustar` y cancelar siempre el frame en el cleanup; test del guard `if (!activo) return` (fuentes que cargan después de desmontar: sin `fit` ni `pty_resize`); mocks restaurados en `afterEach`; test de write encolado descartado tras `exit` o al desmontar; un solo aviso de error si un pegado de N trozos falla. No avisar "No se pudo enviar/redimensionar" si `terminado` ya es true (write/resize en vuelo tras el cierre por exit; anotación Baja de T1.7).
- Estado: hecho. `programado` lo baja el callback del frame (no `ajustar`) y el cleanup siempre cancela el frame; guard `activo` de fuentes con test; mocks restaurados en `afterEach`; writes encolados descartados tras `exit`/desmontaje; un solo aviso por pegado fallido; sin avisos de envío/resize fallido si `terminado`.
- Anotaciones de la auditoría (pendientes):
  - Baja: el test de rAF no distingue el cancel incondicional del viejo `if (programado)` (al desmontar `programado` está en true); el cancel incondicional queda como defensa.

## Fase 2: proyecto, equipo y tarea

### T2.1 Abrir proyecto
- Objetivo: elegir una carpeta y validarla.
- Seguridad: canonicalizar la ruta; guardar solo rutas, nunca contenido.
- Criterios de aceptación: abre un repo válido, rechaza una carpeta sin git con mensaje claro.
- Decisiones de Danilo (2026-12-14): partida en tres; selector con el plugin oficial `tauri-plugin-dialog` (versión exacta) y solo el permiso `dialog:allow-open`.

#### T2.1a Validar proyecto y recientes (Rust)
- Archivos: `src-tauri/src/projects/mod.rs`, `src-tauri/src/projects/recent.rs`, registro en `lib.rs`.
- Detalle: comando que recibe una ruta, la canonicaliza y exige repo git con al menos un commit (`git rev-parse`). Recientes en JSON en la carpeta de datos de la app (formato con `version`), máx. 10, sin duplicados, los que ya no existen se descartan al leer.
- Tests: ruta inexistente, carpeta sin git, repo sin commits, repo válido, JSON corrupto, duplicados, tope.
- Estado: hecho. Comandos `project_open(path) -> Project {path, name}` y `project_recent()`; error `ProjectError` etiquetado por `kind` (`not_found`, `not_dir`, `no_repo`, `no_commits`, `git_missing`, `unsupported`, `not_root`, `worktree`, `git_error{message}`, `io{message}`). Decisiones de Danilo (2026-12-14): se rechaza la carpeta que no es la raíz del repo (`not_root`, sin devolver la ruta del padre) y los worktrees enlazados (`worktree`). Exige HEAD. Forma de ruta validada ANTES de tocar el disco: solo UTF-8 absoluta con letra de unidad (`C:\` o `\\?\C:\`); UNC (`\\srv\x`), `\\.\pipe`, relativas y no UTF-8 son `unsupported` (evita SMB/NTLM); el mismo filtro se aplica a `recent.json` al leer. `no_repo` = git falla y no hay `.git` en la carpeta (no depende del idioma); con `.git` roto es `git_error`. Un solo constructor de git: sin variables `GIT_*` heredadas, `core.fsmonitor=false`, `core.hooksPath=NUL`. Si guardar recientes falla, `project_open` igual devuelve el proyecto. Arreglos de la auditoría aplicados. Primer formato persistido: `recent.json` en la carpeta de datos, `{ "version": 1, "projects": [ { "path", "opened_at" (segundos Unix) } ] }`; máx. 10, sin duplicados sin distinguir mayúsculas (también al leer), escritura atómica (`.tmp` + `sync_all` + rename), corrupto o versión desconocida = lista vacía.
- Anotaciones de la auditoría (pendientes):
  - Baja: git sin timeout (un `.git` con gitdir UNC o include UNC puede colgar git y filtrar NTLM a ese host; inherente a correr git sobre repos ajenos). A futuro: timeout con wait+kill al crear `src-tauri/src/git/`.
  - Baja (resuelta en T2.1b): `core.hooksPath=NUL` en Windows era una ruta relativa; ahora las lecturas no lo setean y `commit` usa una carpeta vacía absoluta (`<app_data>\empty-hooks`).
  - Baja: un symlink de directorio a una UNC elegido a mano hace que `canonicalize` abra SMB; mismo caso que una unidad de red mapeada.
  - Baja: un repo normal con `core.bare=true` o `core.worktree` inválido en su config da `not_root` aunque se eligió la raíz; mensaje confuso pero seguro (nunca ofrece git init).
  - Nota: T2.1a quedó en ~350 líneas de producción por los arreglos de la auditoría.

#### T2.1b Inicializar repo con confirmación (Rust)
- Archivos: `src-tauri/src/projects/init.rs` (+ registro en `lib.rs`, mínimo en `projects/mod.rs`).
- Detalle: si la carpeta no es repo o no tiene commits, comando aparte `git init` + commit inicial vacío (`--allow-empty`), solo sobre una ruta ya validada y con confirmación explícita en la UI.
- Tests: carpeta sin git queda con un commit; repo con commits rechazado; ruta no validada rechazada.
- Estado: hecho. `project_init(path) -> Project`: re-valida con `validate`; solo actúa con `no_repo` (`git init` + commit) o `no_commits` (solo commit); válido = `already_initialized`; otro error se devuelve tal cual sin tocar nada. El commit inicial NO usa `git commit` (en un `.git` ajeno ejecutaría la firma `gpg.program` de la config local, filtros `clean` de `.gitattributes` al refrescar el índice, incluiría lo que hubiera en el índice y podría lanzar gc) sino plumbing: `hash-object -w -t tree --stdin` (árbol vacío), `commit-tree --no-gpg-sign -m "Commit inicial"` y `update-ref HEAD <sha> ""` (valor viejo vacío = solo crea; si falla y HEAD ya existe, `already_initialized`). El commit inicial NO se firma: decisión técnica por seguridad (commit vacío en un repo potencialmente ajeno). Identidad ANTES de tocar nada: `git var GIT_COMMITTER_IDENT` y `GIT_AUTHOR_IDENT` (código de salida, no texto); sin ella = `git_identity` y no queda `.git` creado; las variables `GIT_AUTHOR_*`/`GIT_COMMITTER_*` del entorno se ignoran (`git_command` las quita): la identidad debe estar en la config. Hooks: los tres comandos corren con `-c core.hooksPath=<app_data>\empty-hooks` (carpeta vacía creada por la app, verificada vacía con `read_dir`, pasada por parámetro; si no = `io`). Rama por defecto de la config del usuario. Se agrega a recientes como `project_open`.
- Anotaciones de la auditoría (pendientes):
  - Baja: la identidad del commit inicial puede venir de la config local del repo ajeno (user.name/email definidos ahí); es lo mismo que haría `git commit` y el commit es vacío. Si se quiere forzar la de Danilo: leer `git config --global` y pasarla con `-c`.
  - Baja: `objects/info/alternates` apuntando a una UNC hace que `hash-object -w` toque SMB (NTLM); mismo caso que la anotación de timeout/UNC de T2.1a.
  - Baja: la verificación de `hooks_dir` vacía es TOCTOU; requiere un atacante local con escritura en app_data.

#### T2.1c Pantalla "Abrir proyecto"
- Archivos: `src/features/projects/OpenProject.tsx` (+ test).
- Detalle: botón que abre el diálogo nativo, lista de recientes, mensaje claro si falla y confirmación para `git init`.
- Tests: error mostrado como texto, confirmación cancelable, reciente que abre.
- Decisión de Danilo (2026-12-14): el selector se abre desde Rust (`project_pick() -> Option<String>` en `src-tauri/src/projects/pick.rs`, opciones fijas: solo carpetas, una, título fijo, sin carpeta inicial), sin permisos de `dialog` en el front. Motivo: con `dialog:allow-open` el front controla `defaultPath` y un front comprometido podría abrir el selector en una UNC (hash NTLM aunque se cancele), y el comando `open` del plugin agrega la carpeta a los scopes de asset/fs. Por eso NO hay paquete npm `@tauri-apps/plugin-dialog` y la capability queda en `core:default`. Archivos reales de la parte Rust: `Cargo.toml` (crate `tauri-plugin-dialog =2.9.0`), `lib.rs` (`.plugin(...)` y registro del comando), `capabilities/default.json` (sin cambios de permisos), `projects/pick.rs`. `project_pick` no valida: el front pasa la ruta a `project_open`.
- Anotación Baja: si algún día se activa el asset protocol o se registra `tauri-plugin-fs`, revisar los scopes. Hoy `tauri-plugin-fs` entra solo como dependencia transitiva del plugin de diálogo y no se registra.
- Estado: hecho. `projectsApi.ts` (cliente tipado de `project_pick/open/recent/init`), `OpenProject.tsx` (hook `useOpenFlow`, estado vacío `OpenProject`, `ProjectMenu` en la barra y `OpenStatus`), montaje en `App.tsx`/`App.css`. Estado con `useState` en App. Sin proyecto el centro es el estado vacío (botón y recientes); con proyecto, terminal como antes y menú en la barra. Al iniciar reabre el último reciente con `project_open`; si falla, sin proyecto y sin error. Mensajes fijos por `kind`, como texto (el `message` de git_error/io nunca se muestra). Botones deshabilitados mientras hay una operación en curso.
- Prueba visual (2026-12-14): build de producción en el navegador con `invoke` simulado, 1920 y 390: estado vacío con recientes, confirmación de `git init`, error, proyecto abierto y menú de la barra; sin scroll horizontal. Ajustes en `T2.1c: ajustes de la prueba visual` (menú dentro del ancho a 390, chevron ▾). Falta la prueba en la app real (selector nativo modal).
- Anotación de la prueba visual (resuelta en T5.2b, ajustes de la prueba visual): a 390 el panel de Auditoría del layout vertical (T1.2c) quedaba muy angosto y cortaba los textos; ahora va a todo el ancho con las decisiones debajo.
- Anotaciones de la auditoría (pendientes):
  - Baja: en T2.4 la terminal debe reiniciarse al cambiar de proyecto (`key={project.path}` o cerrar/abrir la sesión) y verificar que el desmontaje cierre el PTY.
  - Baja: el banner de error no se puede cerrar (queda hasta la próxima acción).
  - Baja: tamaño de la tarea, unas 330 líneas de TS y 136 de CSS en 5 archivos de producción.

### T2.2 Equipo por proyecto (Rust)
- Objetivo: guardar y validar el equipo.
- Archivos: `src-tauri/src/projects/team.rs`.
- Detalle: `TeamMember { id, name, model, role, color }`. Por defecto: Sonnet desarrolla (naranja) y Opus audita (azul). Modelo en lista cerrada; rol en enum; color de la paleta fija de `DESIGN.md`; nombre 1 a 24 caracteres.
- Criterios de aceptación: CRUD de miembros persistido por proyecto.
- Tests: modelo inválido, nombre vacío o largo, color fuera de paleta, dos "desarrolla" en la misma tarea rechazado.
- Decisiones de Danilo (2026-12-14):
  - Cada agente tiene un **tipo** fijo (`desarrolla` | `audita`) que define permisos (el que audita siempre en modo plan) y un **rol** libre escrito por Danilo (ej. "escribe tests", "documenta"), que se le pasa como instrucción. El rol nunca decide permisos.
  - Puede haber varios `desarrolla` (y varios `audita`) en el equipo: cada uno trabaja en tareas distintas. Por tarea: como máximo un `desarrolla` y un `audita`.
  - Colores únicos dentro del equipo; eso deja el equipo en máximo 6 (la paleta).
  - Tareas en paralelo: después de la fase 4 (ver T4.4).
- Decisiones técnicas del orquestador: persistido en `teams.json` en la carpeta de datos de la app (nunca en el proyecto del cliente), por ruta canónica del proyecto; el front manda la ruta y Rust la re-valida con `validate`; guardado de la lista completa (ids creados por Rust); sin equipo guardado se devuelve el de por defecto (Sonnet desarrolla naranja, Opus audita azul) sin escribir; nombres únicos sin distinguir mayúsculas; mínimo un miembro.
- Estado: hecho. `team.rs`: `TeamMember { id, name, model, kind, role, color }` (enums cerrados `Model`, `Kind`, `Color` con la paleta como hex), `load`/`save` por ruta canónica, `team_get`/`team_save` (re-validan con `validate`), `pick_for_task` para T2.4, `ProjectError::InvalidTeam { reason }` con códigos fijos (`empty`, `too_many`, `name`, `name_duplicate`, `role`, `color_duplicate`, `unknown_id`, `id_duplicate`). Reglas: 1 a 6 miembros, nombre 1 a 24 y rol 0 a 60 caracteres sin control, nombres y colores únicos. Formato de `teams.json` v1: `{ "version": 1, "teams": [ { "path": "<ruta canónica>", "next_id": 3, "members": [ { "id", "name", "model", "kind", "role", "color" } ] } ] }`. `next_id` nunca baja (ids `a<n>` no se reutilizan; el default arranca en 3). Lectura tolerante: cada entrada se lee por separado, una ilegible se ve como default y se conserva al guardar otro proyecto; si el archivo entero no se puede leer, `team_save` da `Io` y no lo pisa. Nombre y rol rechazan también caracteres invisibles y separadores Unicode. Escritura atómica compartida con `recent.rs` (`atomic_write`) y `TeamLock`.
- Auditoría: 7eaf137 aprobada con anotaciones; las Media (archivo que borraba todos los equipos, ids reutilizados, invisibles) y dos Baja se arreglaron por amend (5faeddf, re-auditado: aprobado con anotaciones). 26e6c34 quita un CR suelto en un comentario de `validate`.
- Anotaciones de la auditoría (pendientes):
  - Media (resuelta en T2.4a: rangos sumados con test) (antes de usar `role` en T2.4): `is_invisible` no frena los caracteres de etiqueta U+E0000..=U+E007F ("ASCII smuggling": texto invisible que el modelo sí lee), U+061C, U+180E, U+206A..=U+206F, U+FFF9..=U+FFFB ni los selectores de variación U+FE00..=U+FE0F y U+E0100..=U+E01EF. Sumarlos con test.
  - Baja (T2.3): si `teams.json` queda ilegible, `team_get` muestra el default y todo `team_save` da `Io` hasta borrar el archivo a mano; la pantalla debe mostrar el error claro. Opcional: renombrar a `teams.json.bad` cuando el contenido no se puede interpretar.
  - Baja (T2.4): si la entrada de una ruta queda inválida y se guarda esa ruta, se parte del default con `next_id` 3 y se pueden repetir ids viejos; tomar el `next_id` más alto legible de esa ruta.
  - Baja: falta un test de "entrada inválida de la misma ruta, se guarda esa ruta, queda una sola entrada".
  - Baja: normalización NFC de nombres (ñ compuesta vs descompuesta) requiere el crate `unicode-normalization`; no se suma sin preguntar.
  - Baja: tamaño, `team.rs` quedó en unas 400 líneas de producción (regla ~300).

### T2.3 Panel de equipo y edición
- Objetivo: ver y editar el equipo como en el prototipo.
- Archivos: `src/features/team/TeamPanel.tsx`, `src/features/team/EditMemberDialog.tsx`.
- Detalle: agregar, editar (nombre, modelo, tipo, rol libre, color) y quitar. Nombres y roles siempre como texto (nada de HTML). Colores ya usados por otro agente no se ofrecen; con 6 agentes no se puede agregar.
- Criterios de aceptación: los cambios se guardan y sobreviven a reiniciar.
- Tests: guardar, cancelar, quitar el último miembro bloqueado.
- Estado: hecho. `teamApi.ts` (cliente tipado, paleta, mensajes fijos por `kind` y `reason`), `TeamPanel.tsx` (riel con `key` por proyecto: lo que llega tarde del anterior se descarta; guarda siempre la lista completa y muestra lo que devuelve Rust) y `EditMemberDialog.tsx` (rol dialog, foco, Escape, trampa de Tab, colores libres como radios). Quitar el último agente y agregar con 6 están bloqueados. Sin confirmación al quitar (pendiente de decidir). "Nueva tarea" sigue deshabilitado (T2.5).
- Auditoría: 922500d requirió cambios (se podía guardar antes de que llegara `team_get` y Rust reemplazaba el equipo entero; foco que se escapaba del modal hacia la terminal). Arreglos en eb2e92d (`members` en `null` hasta cargar, Escape/Tab escuchados en `document`, largos medidos como Rust, mensajes de git propios, foco tras quitar): re-auditado, aprobado con anotaciones.
- Prueba visual (2026-12-14): build de producción con `invoke` simulado, 1920 y 390. A 390 el riel se rompía (tarjetas aplastadas sin nombre); arreglado en 8e625b0 (fila de agentes a todo el ancho con scroll propio y botones debajo). Sin scroll horizontal de la página.
- Anotaciones de la auditoría (pendientes):
  - Baja: en desarrollo, `StrictMode` lanza dos `team_get` y el segundo, si llega después de un guardado, pisa la pantalla. No pasa en producción. Arreglo: flag `activo` local en el efecto.
  - Baja: el clic en el fondo del diálogo probablemente deja el foco en `body` en WebView2 (falta `e.preventDefault()` en el `mousedown`); Tab y Escape igual funcionan.
  - Baja: tras un error al guardar con Enter, el foco queda en la caja del diálogo y no en el campo de nombre.
  - Baja: tamaño, unas 450 líneas de TS de producción y 190 de CSS en 3 archivos (regla ~300).

### T2.4 Lanzar la tarea (Rust)
- Objetivo: arrancar el agente que desarrolla en su worktree.
- Archivos: `src-tauri/src/agents/command.rs`, `src-tauri/src/agents/mod.rs`.
- Detalle: arma `claude --worktree <slug> --model <modelo>` con el prompt, cwd en la raíz del proyecto. Slug derivado del prompt: minúsculas, `[a-z0-9-]`, máx. 40.
- Seguridad: argumentos armados en Rust desde datos validados; nunca concatenar texto del usuario a una línea de shell.
- Criterios de aceptación: la tarea abre una terminal con `claude` trabajando en `.claude/worktrees/<slug>`.
- Tests: el comando nunca contiene `--dangerously-skip-permissions` ni `bypassPermissions`; slug con tildes, símbolos y vacío; modelo inválido rechazado.
- Decisiones de Danilo (2026-12-14):
  - Sin tarea las terminales quedan vacías ("Sin tarea"); al arrancar, la de la izquierda corre `claude` en el worktree. Se deja de abrir `cmd.exe` solo.
  - La app agrega `.claude/worktrees/` a `.git/info/exclude` del proyecto (local, no se commitea). No toca `.gitignore` ni `.claude/`.
  - Se mantiene `KILL_ON_JOB_CLOSE`: al cerrar la terminal o la app se cierra todo lo que lanzó, incluido un navegador o editor que abra `claude`.
- Decisiones técnicas del orquestador:
  - Solo se ejecuta `claude.exe` (instalador nativo, buscado en `PATH`), nunca `claude.cmd`/`.bat`: con un `.cmd` Windows pasa los argumentos por `cmd.exe` y un prompt con `&`, `|` o `%` podría ejecutar comandos (clase de fallo "BatBadBut").
  - El rol libre va con `--append-system-prompt`; el prompt va último, después de `--`, para que un prompt que empieza con `-` no se lea como opción.
  - Prompt de 1 a 8000 caracteres, sin NUL (el límite de la línea de comandos de Windows es 32767).
  - Si el slug ya existe (carpeta en `.claude/worktrees/` o rama `worktree-<slug>`), se agrega `-2`, `-3`…
- Partida en tres:

#### T2.4a Armar el comando (Rust)
- Archivos: `src-tauri/src/agents/command.rs`, `src-tauri/src/agents/mod.rs` (+ `team.rs` para la anotación Media de invisibles).
- Detalle: función pura que recibe el miembro (de `pick_for_task`), el prompt y el slug y devuelve programa + lista de argumentos; `audita` agrega `--permission-mode plan`. Slug desde el prompt. Búsqueda de `claude.exe`. Antes: sumar a `is_invisible` los rangos de la anotación Media de T2.2.
- Tests: los de arriba, más prompt vacío/largo/con NUL, prompt que empieza con `-` queda después de `--`, rol con caracteres de etiqueta rechazado, `.cmd` rechazado.
- Estado: hecho. `agents/command.rs`: `validate_prompt` (trim, 1 a 8000 chars, sin NUL, sin caracteres de etiqueta U+E0000..=E007F), `slug_from_prompt` (primeras 6 palabras, tildes a ASCII, máx. 40, vacío = `tarea`, nombres reservados de Windows como `nul` dan `nul-tarea`), `is_valid_slug` (rechaza `con`, `prn`, `aux`, `nul`, `com1-9`, `lpt1-9`), `unique_slug` (`None` si la base es inválida o tras 1000 intentos), `find_claude_exe` (solo `claude.exe`, `usable_path_dir`: solo rutas `C:\...`), `build_args` (vector de argumentos, `--permission-mode default` para `desarrolla` y `plan` para `audita` siempre explícito, `--` antes del prompt, re-valida slug y rol con `team::valid_role`). `is_invisible` suma etiquetas, selectores de variación, rellenos y demás. `projects::testutil` pasa a `pub(crate)`. El `allow(dead_code)` de `agents::command` se quita en T2.4b.
- Auditoría: 2ed766f requirió cambios (slug con nombres reservados de Windows). Arreglos por amend en 36cc84c, que además fija `--permission-mode default` para quien desarrolla (la opción de línea de comandos le gana al `defaultMode` de los settings del repo del cliente), restringe la búsqueda de `claude.exe` a carpetas con letra de unidad y rechaza caracteres de etiqueta en el prompt. Re-auditado: aprobado con anotaciones. Verificado a mano (2026-12-14): `claude` 2.1.309 acepta `--permission-mode default` (alias de `manual`) y rechaza valores inventados.
- Anotaciones de la auditoría (pendientes):
  - Baja (T2.5): un nombre con emoji del panel de Windows (❤️ lleva U+FE0F) ahora se rechaza; un equipo guardado con eso se ve como el de por defecto sin aviso. El diálogo debe explicarlo.
  - Baja: ningún test falla si `find_claude_exe` deja de llamar a `usable_path_dir` (la función sí está testeada aparte); faltan los casos `\\?\C:\x` aceptado y `\\.\C:\x` rechazado.
  - Baja (T3.1): sumar `permissions.disableBypassPermissionsMode: "disable"` al archivo de `--settings` como segunda capa, verificando que se respete desde `--settings`.

#### T2.4b Lanzar `claude` en una terminal (Rust)
- Archivos: `src-tauri/src/agents/mod.rs` (comando `task_start`), `src-tauri/src/pty/mod.rs` (abrir con un programa armado en Rust), `src-tauri/src/agents/exclude.rs`.
- Detalle: `task_start(path, prompt, dev_id)` re-valida el proyecto, carga el equipo, `pick_for_task`, slug único, `.git/info/exclude`, abre el PTY con `claude.exe` en la raíz y devuelve `{ pty_id, slug }`. Verificar que los procesos de arranque quedan en el Job Object (anotación Media de T1.6).
- Pendientes de la auditoría de T2.4a que entran acá: justo antes del spawn re-verificar que el programa es un archivo `claude.exe` (si la ruta desapareció, portable-pty prueba las extensiones de PATHEXT y podría lanzar un `.cmd`); test que lance un programa propio por portable-pty y compare el argv recibido con prompts que tienen comillas, barras antes de comillas, barra final, saltos de línea y tabs; verificar con el `claude` real que respeta `--`.
- Estado: hecho. `task_start(path, prompt, dev_id, rows, cols, on_event)` devuelve `{ pty_id, slug }`; errores `TaskError` con `kind`: `project` (`{error: ProjectError}`), `member`, `prompt` (`reason`: `empty`/`too_long`/`nul`/`hidden`), `slug`, `claude_missing`, `exclude`, `too_many_terminals` (error tipado `OpenError::TooMany` del `reserve`, sin mirar texto), `pty`. Orden: validar proyecto, equipo, `pick_for_task`, prompt, buscar `claude.exe` (antes de escribir nada), y bajo un solo lock: slug único, `build_args`, anotar el slug y `.git/info/exclude` (`agents/exclude.rs`: temporal único, rechaza `info`/`exclude` que sean enlaces, si falla el rename relee). Slug ocupado = anotado en `SlugRegistry` (en memoria, por ruta canónica sin mayúsculas, porque `claude` crea la carpeta segundos después), carpeta en `.claude/worktrees/`, rama `worktree-<slug>` o alguna rama debajo (`worktree-<slug>/x`); si falla `task_start` después de reservar, el slug queda reservado. `pty`: `Launch { program, args, cwd, env }`; `open_claude` re-verifica con `verify_claude_exe` y abre el `.exe` sin `FILE_SHARE_DELETE`/`WRITE` hasta terminar el spawn (no se puede renombrar ni borrar en la ventana). Entorno del hijo: el de la app sin `CLAUDECODE`, `CLAUDE_CODE_ENTRYPOINT`, `CLAUDE_CODE_SSE_PORT`, `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES`, `GIT_COMMON_DIR`, `GIT_NAMESPACE`, `GIT_CEILING_DIRECTORIES` (sin distinguir mayúsculas); el resto se hereda. Tests: argv por portable-pty con un `claude.exe` de mentira (`examples/argv_echo.rs` copiado, que también imprime variables de entorno pedidas), y job con un nieto lanzado al arrancar. Sin probar con el `claude` real: queda para Danilo (respeto de `--`, carrera spawn a asignación al job).
- Auditoría: 862dc7c aprobada con anotaciones; las dos Media (dos tareas seguidas recibían el mismo slug porque `claude` crea la carpeta después; el hijo heredaba `CLAUDECODE` y las `GIT_*` que cambian de repo) y seis Baja se arreglaron por amend en 1816f85. Re-auditado: aprobado con anotaciones.
- Anotaciones de la auditoría (pendientes):
  - Baja: con `env_clear` el hijo recibe el entorno exacto del proceso (antes portable-pty lo pisaba con el del registro de Windows). En `npm run tauri dev` eso incluye `node_modules\.bin` de Orquesta primero en el PATH, `npm_*` e `INIT_CWD`; solo en desarrollo. Aceptado por ahora.
  - Baja: el lock de `SlugRegistry` es uno solo para todos los proyectos y git corre bajo él; con cientos de ramas `worktree-x-N` otro `task_start` esperaría. Si importa: lock por proyecto o listar las ramas una vez.
  - Baja: `el_tope_es_un_error_tipado` no comprueba que un tamaño inválido dé `OpenError::Other`; el test del registro de slugs usa ids `pty-3`/`pty-4` a mano.
  - Baja: tamaño, unas 550 líneas de producción en 5 archivos (regla ~300), por los arreglos de seguridad.
  - Pendiente a mano con el `claude` real (prueba del lote): que respete `--`, que cree `.claude/worktrees/<slug>`, que arranque sin `CLAUDECODE`, y `process_ids()` del job con sus procesos de arranque.

#### T2.4c Terminales sin tarea (pantalla)
- Archivos: `src/features/terminal/Terminal.tsx`, `src/App.tsx`.
- Detalle: sin tarea, terminal vacía ("Sin tarea") y sin `cmd.exe`; con tarea, se conecta al `pty_id` que devolvió `task_start`. Se reinicia al cambiar de proyecto (anotación de T2.1c).
- Estado: hecho. `Terminal` recibe `launch(rows, cols, channel) => Promise<pty_id>` (o `null` = "Sin tarea", sin xterm ni comandos) y `onExit`. `usePty` lo llama una vez al montarse con el tamaño real y conserva todo lo anterior. Como StrictMode (desarrollo) monta dos veces el efecto y eso abriría dos `claude`, el lanzamiento y el cierre viven en una sesión por componente: el cierre (`pty_close`) se posterga un turno (`setTimeout 0`) y el remontaje lo cancela. Errores de `launch`: solo se muestra el mensaje de un `LaunchError` (texto fijo); cualquier otro rechazo da "No se pudo abrir la terminal.". Se remonta con `key` por proyecto. Tests adaptados al `launch`.

### T2.5 Diálogo "Nueva tarea"
- Objetivo: prompt + elegir quiénes trabajan + arrancar.
- Archivos: `src/features/tasks/NewTaskDialog.tsx`.
- Detalle: igual al prototipo, sin micrófono todavía. Ctrl+Enter arranca. Muestra el worktree que se va a crear.
- Criterios de aceptación: arranca la tarea y el panel muestra al agente trabajando.
- Tests: botón deshabilitado sin prompt o sin agentes elegidos.
- Decisiones de Danilo (2026-12-14): el nombre del worktree se muestra antes de arrancar con una vista previa calculada en Rust (puede cambiar a `-2` si justo se ocupa); si hay una tarea corriendo y se cambia de proyecto, se pide confirmación ("Hay una tarea corriendo. Cambiar de proyecto la cierra.") y el worktree queda en disco.
- Decisiones técnicas del orquestador: por ahora se elige solo quién desarrolla (un `desarrolla`); elegir auditor llega con T5.1. La terminal recibe del padre una función que la lanza (`task_start` con su `Channel`, filas y columnas) en lugar de abrir `cmd.exe`.
- Estado: hecho (T2.5a y T2.5b).

#### T2.5a Vista previa del worktree y sin `pty_open` (Rust)
- Archivos: `src-tauri/src/agents/mod.rs`, `src-tauri/src/pty/mod.rs`, `src-tauri/src/lib.rs`.
- Detalle: comando `task_preview(path, prompt) -> { slug }` que calcula el slug que tocaría sin reservarlo ni escribir nada (misma lógica que `task_start`, mirando el registro). Se quita el comando `pty_open` (cmd.exe fijo): desde T2.4c ninguna terminal abre `cmd.exe`.
- Estado: hecho. `task_preview` devuelve `{"slug"}` con la misma función `pick_slug` que `task_start` (solo lee el registro). `pty_open` y su registro quitados; `open`, `open_with` y `shell_launch` quedaron `#[cfg(test)]`. El front (`usePty.ts`) aún llama a `pty_open` hasta T2.4c.

#### T2.5b Diálogo "Nueva tarea" (pantalla)
- Archivos: `src/features/tasks/NewTaskDialog.tsx`, `src/features/tasks/tasksApi.ts`, `src/App.tsx` (+ `App.css`, `TeamPanel.tsx`, `terminal/launch.ts`).
- Estado: hecho. `NewTaskDialog` (prompt, radios de quien desarrolla, vista previa con debounce de 300 ms que descarta respuestas viejas, Ctrl+Enter, Arrancar según el largo en caracteres Unicode) y `ConfirmSwitchDialog`; `tasksApi.ts` (`taskStart`, `taskPreview`, `taskErrorMessage` con texto fijo por `kind`/`reason`). `App` guarda la tarea `{key, prompt, devId, slug, estado}`; el `launch` de la terminal izquierda llama a `task_start`, y un `LaunchError` con el mensaje fijo es lo único que muestra la terminal. Si falla, la cabecera vuelve a "Sin tarea" (con aviso) y "Nueva tarea" sigue habilitado; si `claude` sale, "La tarea terminó". Cambiar de proyecto con tarea corriendo pide confirmación en `alAbrir` (después de que Rust valida el proyecto elegido). El mensaje del nombre de agente explica los caracteres invisibles (anotación de T2.4a).
- Arreglos de la auditoría (T2.4c y T2.5b): el diálogo replica en `tasksApi` los chequeos de Rust (trim de White_Space Unicode con U+0085, NUL, caracteres de etiqueta) y muestra el motivo fijo del rechazo de la vista previa; una tarea que no arrancó reabre el diálogo con su prompt y agente; la confirmación de cambio de proyecto se pide antes de `project_open` (y por lo tanto de `project_init`) con el parámetro `antes` de `useOpenFlow`; la terminal toma el foco al abrir la sesión (si no hay un diálogo abierto); `src/shared/useModal.ts` (Escape, Tab, foco de vuelta, `mousedown` del fondo con `preventDefault`) lo usan los tres diálogos.
- Auditoría de T2.4c/T2.5b: 930cee4 y dbafadc aprobados con anotaciones (prompt rechazado por Rust se perdía al cerrar el diálogo). Arreglos en 7e51262 (espejo de `validate_prompt` en el front, `recortar` con White_Space de Unicode como Rust, prompt precargado tras un fallo, foco en la terminal al arrancar, confirmación ANTES de `project_open`/`project_init`, `src/shared/useModal.ts`). La primera versión del arreglo dejaba que "Crear" repo cerrara una tarea sin confirmar; corregido con `antes` en `crear` y un permiso de un solo uso en `abrirProyecto`. Re-auditado: aprobado con anotaciones. T2.5a: arreglo 79be714 (la vista previa suelta el lock antes de correr git).
- Prueba visual (2026-12-14): build de producción con `invoke` simulado, 1920 y 390: diálogo con vista previa del worktree, cabecera con el prompt y el worktree, tramo "Desarrollo" activo, segunda terminal "Sin tarea". Sin scroll horizontal.
- Anotaciones de la auditoría (pendientes):
  - Baja: si se arranca una tarea mientras `project_open`/`project_init` está en vuelo, la apertura se descarta sin mensaje (con `project_init`, el repo ya quedó creado). Mostrar un aviso fijo.
  - Baja: con una tarea viva y una carpeta sin repo, se pregunta dos veces (al elegir y al "Crear"). Seguro, solo molesto.
  - Baja: falta un test propio de la barrera de `abrirProyecto` (permiso viejo tras un `project_open` fallido); el test de `recortar` mide tiempo (< 200 ms) y podría fallar en una máquina cargada.
  - Baja (fase 4): "Cerrar y cambiar" en pleno `git worktree add` puede dejar un worktree a medias o un `index.lock`.
  - Baja: la vista previa compara la ruta del selector con la actual normalizando solo para decidir si preguntar.
  - Baja: tamaño, T2.5b quedó en unas 540 líneas de producción en 7 archivos más el arreglo (regla ~300, 1 a 3 archivos).
  - Pendiente con el `claude` real (prueba del lote): ver anotación de T2.4b.

## Fase 3: saber qué hace cada agente

### T3.1 Servidor de hooks
- Objetivo: recibir eventos de Claude Code.
- Archivos: `src-tauri/src/hooks/server.rs`, `src-tauri/src/hooks/settings.rs`.
- Detalle: HTTP en `127.0.0.1` con puerto aleatorio; genera el JSON temporal para `--settings` con `PostToolUse`, `Stop` y `PermissionRequest` (según el resultado de T0.1). Emite eventos al front con `session_id`, herramienta y archivo.
- Seguridad: token por sesión; sin token o token incorrecto → 401 y se descarta. No loguear `tool_input` completo.
- Criterios de aceptación: al editar un archivo, la app recibe el evento.
- Tests: token faltante, token incorrecto, JSON inválido, evento válido.
- Decisión de Danilo (2026-12-14): servidor propio sobre `std::net::TcpListener`, con `httparse` (lectura del pedido HTTP) y `getrandom` (token), ambas ya presentes en `Cargo.lock` como dependencias de Tauri; versión exacta de la que ya está en el lock.
- Decisiones técnicas del orquestador:
  - Los hooks solo observan: los permisos se siguen aprobando en la terminal (CLAUDE.md). La app nunca responde un permiso por hook.
  - Un token por tarea (no por app): el servidor identifica la tarea por su token. Comparación en tiempo constante.
  - Límites: solo `POST`, solo `127.0.0.1`, cabeceras ≤ 8 KB, cuerpo ≤ 64 KB con `Content-Length` obligatorio, timeout de lectura corto, conexiones simultáneas acotadas.
  - Al front solo sale lo necesario: tarea, tipo de evento, nombre de herramienta y ruta del archivo si la hay. Nunca `tool_input` completo ni el texto del agente.
  - El archivo de `--settings` va en la carpeta de datos de la app (lleva el token), se borra al terminar la tarea y al salir, y suma `permissions.disableBypassPermissionsMode: "disable"` (anotación de T2.4a).
- Partida en dos:

#### T3.1a Servidor de hooks (Rust)
- Archivos: `src-tauri/src/hooks/mod.rs`, `src-tauri/src/hooks/server.rs`, `Cargo.toml` (dependencias directas `httparse` y `getrandom`).
- Detalle: servidor, registro de tokens por tarea, lectura y validación del pedido, extracción del evento. Sin integrar todavía con `task_start`.
- Estado: hecha (servidor, tokens por tarea, límites y extracción del evento; cuerpo hasta 4 MB y evento `activity` si lo supera con token válido; sin integrar con `task_start`)
- Auditoría: 0ace11d aprobada con anotaciones; arreglos por amend (límite de cuerpo 4 MB con evento `activity` si se pasa, pausa si `accept` falla, `shutdown` que no se cuelga, sin eventos tras apagar, cabeceras repetidas → 400). Re-auditado: aprobado con anotaciones.
- Anotaciones de la auditoría (pendientes):
  - Media (riesgo conocido): un proceso local sin token puede ocupar los 8 cupos con conexiones mudas y dejar la UI sin eventos. No expone datos.
  - Baja: cerrar con bytes sin leer manda RST en Windows y el cliente puede no ver el código (drenar antes de cerrar); httparse re-parsea el buffer entero en cada lectura.
  - Baja: carrera de microsegundos entre la revisión de `stop` y `on_event`; `shutdown` no espera a las conexiones en curso.
  - Baja (T3.2): agrupar eventos repetidos por tarea (p. ej. uno cada ~100 ms) en el front.
  - Baja: tamaño, unas 366 líneas de producción en `server.rs`.

#### T3.1b Settings por tarea e integración (Rust)
- Archivos: `src-tauri/src/hooks/settings.rs`, `src-tauri/src/agents/mod.rs`, `src-tauri/src/agents/command.rs`.
- Detalle: genera el JSON de `--settings` por tarea, lo pasa en `build_args`, registra el token en el servidor, emite el evento al front y limpia al terminar.
- Estado: hecha, auditada (aprobada con anotaciones). `HookServer` arranca en el setup (`HooksState`, `TaskError::Hooks` si no); `task_id` `t-<n>` en `TaskStarted`; `settings.rs` escribe `<data>/hooks/<nonce>-<task_id>.json` (atómico, nonce por ejecución, hooks con `timeout` de 5 s) y al arrancar limpia solo los de más de 24 h; `build_args` agrega `--settings <ruta>` antes de `--`; `Launch.on_end` (lo corre la sesión una vez, en `kill` y `close_all_on_exit`) suelta `TaskCleanup`, que desregistra el token y borra el archivo en `Drop` (también en los errores de `start_task`); evento `hook-event` `{task_id, kind, tool, file}` con `tool`/`file` saneados y `file` relativo al worktree.
  - Pendiente con el `claude` real: que lea `--settings` y mande `X-Token`, y que no mande `Expect: 100-continue`. Además (auditoría de e15c3b8): que un `CLAUDE.md`, un `.claude/agents/x.md` y una skill en `.claude/skills/` del worktree (y el `CLAUDE.md` de la raíz, ancestro del cwd) no aparezcan en `/memory`, `/agents` ni `/skills` del auditor; que `/mcp` salga vacío (incluidos los conectores de claude.ai). Si algo aparece, decisión para Danilo.
- Auditoría: 08858e7 aprobada con anotaciones; arreglos por amend (timeout de 5 s en los hooks, nonce por ejecución en el nombre del settings y limpieza solo de archivos de más de 24 h, tests de cierre exactamente una vez, `notebook_path`, comparación ASCII).
- Anotaciones de la auditoría (pendientes):
  - Baja (T3.2): puede llegar un `hook-event` de una tarea ya terminada; el front ignora tareas cerradas o desconocidas, y agrupa eventos repetidos.
  - Baja: `emit` es global; si hay más ventanas, usar `emit_to`.
  - Baja: si la app sale durante un F5, un settings puede quedar en disco hasta 24 h (el token muere con el proceso).
  - Baja (T4.x): `file` es léxico; si alguna función lo usa para leer, re-canonicalizar en Rust (junctions dentro del worktree).
  - Baja: tamaño, 12 archivos y unas 330 líneas de producción (regla ~300, 1 a 3 archivos).
  - Pendiente con el `claude` real (prueba del lote): que lea `--settings` y mande `X-Token`, sin `Expect: 100-continue`; que `PermissionRequest` con 200 vacío muestre el pedido normal en la terminal; que Shift+Tab no ofrezca bypass; si relee el settings en caliente; qué pasa si el repo del cliente tiene `disableAllHooks: true`.
  - Baja (re-auditoría): `clean_stale` puede borrar el settings de otra instancia viva si su tarea lleva más de 24 h o si el reloj salta; solo importa si `claude` relee el settings en caliente.

### T3.2 Estado en vivo del equipo
- Objetivo: cada tarjeta muestra trabajando, pidiendo permiso, terminó, y la última acción.
- Archivos: `src/features/team/useAgentEvents.ts`, ajuste en `TeamPanel.tsx`.
- Criterios de aceptación: el estado cambia sin recargar.
- Tests: secuencia de eventos produce los estados esperados.
- Estado: hecho. `useAgentEvents.ts`: `validarEvento` (descarta payloads mal formados), reductor puro `estadoAgente`, `aplicarLote` (lotes de 100 ms; un permiso/atención del lote no se pierde) y el hook (listen/unlisten con la carrera al desmontar; ignora otros `task_id`; `terminada` por el `exit` de la terminal). `TaskStarted` suma `task_id`. La tarjeta del agente que desarrolla muestra punto, estado y última acción. Límite conocido: eventos que lleguen antes de que `task_start` responda (aún sin `task_id`) se pierden; el estado se corrige con el siguiente.
- Auditoría: 2ed22ff aprobada con anotaciones; arreglos en `T3.2: arreglos de la auditoría` (permiso pegajoso que se libera con la misma herramienta, `stop` o input de Danilo en esa terminal; notificación y `activity` no pisan el permiso; límites de largo; región `status` siempre montada).
- Anotaciones (pendientes): se pierden los eventos que llegan antes de que `task_start` responda o antes de que `listen` resuelva (claude tarda segundos en mandar el primero); sin hook de rechazo, tras un Esc el estado puede quedar en permiso hasta que Danilo escriba o llegue otro evento; tamaño, 6 archivos de producción (regla 1 a 3); un `post_tool` paralelo de la misma herramienta libera el permiso antes de tiempo (haría falta `tool_use_id`, que Rust no emite). caracteres compuestos con tecla muerta o IME pueden no disparar `onKey`; no afecta responder un permiso (Enter, números, Esc sí); con permiso, la tarjeta muestra la última acción anterior, no la herramienta que pide permiso. El arreglo tocó también la terminal (`usePty`/`Terminal`: señal `onInput` desde `onKey` y `paste`, no desde `onData`).

## Fase 4: revisar y decidir

### T4.1 Cambios del worktree (Rust)
- Objetivo: listar archivos cambiados y sus dos versiones.
- Archivos: `src-tauri/src/git/changes.rs`.
- Detalle: `git diff --numstat <base>...HEAD` más los no commiteados; versión base con `git show <base>:<ruta>`.
- Seguridad: ruta validada dentro del worktree.
- Tests: en un repo temporal: archivo nuevo, modificado, borrado; ruta con `..` rechazada.
- Estado: partida en dos (T4.1a y T4.1b hechas).
- Partida en dos:

#### T4.1a Listar los cambios del worktree (Rust)
- Archivos: `src-tauri/src/git/mod.rs`, `src-tauri/src/git/changes.rs`, registro en `lib.rs` (y `projects::{git_command, run, git, canonical, same_path, check_shape}` pasan a `pub(crate)`, sin cambiar su comportamiento).
- Detalle: comando `changes_list(path, slug)`. Re-valida el proyecto y el slug, verifica el worktree `<raíz>/.claude/worktrees/<slug>` contra `git worktree list --porcelain -z`, calcula la base (`merge-base` del HEAD del repo y el del worktree) y devuelve `{base, files[{path,status,additions,deletions,binary}], truncated}` (tope de 2000). Cambios = `diff --numstat` y `--name-status` contra la base (commiteado y no commiteado) más `ls-files --others` (sin seguimiento: líneas si es texto y pesa hasta 1 MB, binario si hay NUL en los primeros 8 KB). Errores con `kind`: `project`, `slug`, `no_worktree`, `git_error`, `git_missing`.
- Estado: hecha, auditada (cambios pedidos y aplicados por amend: parsers de `-z` sin desfase, rutas de `worktree list` filtradas con `check_shape` y por nombre antes de canonicalizar, junction en `.claude` rechazada, repos anidados ignorados, `GIT_NO_LAZY_FETCH=1`). Re-auditoría: aprobada con anotaciones.
- Anotaciones de la auditoría (pendientes):
  - Media (el frenado de escrituras quedó en T4.3c3; la lectura `git diff` sigue sin frenar): `git diff <base>` contra el árbol de trabajo ejecuta los filtros `clean`/`process` definidos en la config del repo (git-lfs, git-crypt). Para que sea un programa arbitrario hace falta escribir `.git/config`, y Claude Code igual corre `git status` ahí. Mitigación posible: `--attr-source=<árbol vacío>` (git 2.40 o más) con `-c core.attributesFile=NUL`.
  - Baja: carreras entre verificar y usar (el worktree o una carpeta intermedia de un archivo sin seguimiento cambiados por una junction después de verificar). Solo se filtra una lista de rutas o un conteo de líneas, y solo al front local.
  - Baja: los tests leen la config global real de git del usuario.
  - Baja: tamaño, 4 archivos (dos son de 1 o 2 líneas).
  - Baja: `no_escribe_en_el_repo` no detecta si se quita `--no-optional-locks`, porque diff-index no refresca el índice igual.
  - Baja: `junction_en_claude_no_vale` pasa en verde si no se puede crear la junction.

#### T4.1b Las dos versiones de un archivo (Rust)
- Archivos: `src-tauri/src/git/versions.rs` (nuevo), ajustes en `changes.rs` (`locate`, `list_at`, error `file`) y registro en `lib.rs`/`git/mod.rs`.
- Detalle: versión base con `git ls-tree -z` + `git cat-file` por sha (no `git show`) y versión actual del worktree, con la ruta validada dentro del worktree (`..` rechazada, canonicalizada).
- Estado: hecha (auditada). `git/versions.rs`: comando `changes_file(path, slug, file)` que devuelve `{base, current}` con `Version` = `text | binary | too_large | missing`. `file` debe ser una de las rutas de `gather` (lista completa, sin tope y sin leer el disco) (mismas validaciones que `changes_list`, compartidas en `locate`); error nuevo `kind: "file"`. Base por `ls-tree -z` + `cat-file` por sha; actual del disco con la carpeta contenedora canonicalizada dentro del worktree. Tope de 1 MB, BOM UTF-8 quitado.
- Auditoría: 4de3d6a aprobada con anotaciones; arreglos por amend (nombres que Windows normaliza rechazados en `valid_rel`: terminan en `.` o espacio, `~<dígito>` y reservados con o sin extensión, reusando `is_reserved`; canónico completo igual a la ruta pedida; apertura con `FILE_FLAG_OPEN_REPARSE_POINT` y revalidación sobre el handle; `gather` separado del conteo de líneas).
- Anotaciones de la auditoría (pendientes):
  - Baja: enlaces duros (`mklink /H`) dentro del worktree hacia un archivo de afuera pasan las verificaciones (haría falta `nNumberOfLinks`); el contenido solo va al front local y el agente ya podía leerlo.
  - Baja: LFS: la base muestra el puntero (`cat-file` no aplica smudge); a tener en cuenta en T4.2.
  - Baja: `junction_intermedia_hacia_afuera` pasa en verde si no se puede crear la junction; `symlink_final_hacia_afuera` está `#[ignore]` (necesita permiso para crear symlinks) y no se corrió.
  - Baja: tamaño, 4 archivos (dos de una línea).
  - Baja: una junction en una carpeta intermedia, cambiada entre `canonical` y `open`, permite leer afuera (solo va al front local).
  - Baja (para la prueba real): con OneDrive "archivos a petición", `FILE_FLAG_OPEN_REPARSE_POINT` no baja el archivo y da `File`. Si pasa, quitar el flag cuando el tag no sea de enlace, o devolver `binary`.
  - Baja: falsos positivos de `valid_rel` (`backup~1.txt`, `v~2.md` no se pueden ver).
- Re-auditoría: aprobada con anotaciones.

### T4.2 Lista de archivos y diff Monaco
- Objetivo: ver los cambios como en el prototipo.
- Archivos: `src/features/changes/ChangesList.tsx`, `src/features/diff/DiffView.tsx`.
- Detalle: Monaco cargado desde el bundle local (`loader.config({ monaco })`); tema con tokens de `DESIGN.md`; J/K para moverse.
- Tests: seleccionar archivo cambia el diff; atajos ignorados dentro de inputs.
- Estado: partida en dos (T4.2a y T4.2b hechas).
- Partida en dos:

#### T4.2a Monaco local, CSP y `DiffView`
- Archivos: `src/features/diff/{DiffView.tsx,monaco.ts,languages.ts}`, `src/features/changes/changesApi.ts` (solo tipos), `package.json` (`monaco-editor` 0.58.0 y `@monaco-editor/react` 4.7.0, exactos), CSP en `tauri.conf.json`.
- Detalle: `setupMonaco` (una vez): `loader.config({ monaco })` con el Monaco del bundle, un solo worker (`editor.worker?worker`) y el tema `orquesta` con tokens de `DESIGN.md` leídos en runtime. `DiffView` ({path, base, current}): `DiffEditor` de solo lectura, en línea bajo 700 px; `missing` = texto vacío; `binary`/`too_large` muestran un aviso sin montar Monaco. CSP: se suma solo `worker-src 'self'`.
- Estado: hecha, auditada (aprobada con anotaciones; arreglos por amend: `links: false` y `hover` apagado, `listo` al final del setup, tests de `token()`, json/toml a `plaintext`). Re-auditoría aprobada. Resaltado monarch solo de css/html/js/ts/md/py/rs/yaml; json y toml quedan como texto plano.
- Anotaciones de la auditoría (pendientes):
  - Baja: `npm audit` high en `dompurify` 3.4.17 (GHSA-qm7q-q8h9-jg8q, GHSA-hrxw-jjj6-2g2j): NO APLICA. Monaco usa una copia propia (`esm/vs/base/browser/dompurify`) y nunca activa `SAFE_FOR_TEMPLATES`, que exigen las dos. Un `overrides` no cambia esa copia. Se resuelve subiendo Monaco cuando traiga DOMPurify 3.5 o superior. Importa para T7.1.
  - Baja: `monaco.test.ts` mockea los módulos, así que una ruta de import mal escrita solo la detecta el build.
  - Baja: tamaño, 4 archivos de `src`.

#### T4.2b Lista de archivos y armado
- Archivos: `src/features/changes/changesApi.ts` (cliente de `changes_list`/`changes_file`), `src/features/changes/ChangesList.tsx`, `src/App.tsx`.
- Detalle: `changesApi.ts` (cliente `changes_list`/`changes_file` con validador de forma y mensajes fijos por `kind`), `useChanges.ts` (carga con descarte de respuestas viejas por `key`; refresca al montar, con `post_tool`/`stop` de la tarea con debounce de 500 ms, al terminar y con "Actualizar"; la versión se relee siempre que se relee la lista), `ChangesList.tsx` (listbox, J/K ignorados en inputs, con Ctrl/Alt/Meta y con un diálogo abierto) y `App.tsx` (`DiffView` con `React.lazy`/`Suspense`: Monaco sale del chunk principal).
- Estado: hecha, auditada (aprobada con anotaciones; arreglos por amend: `DiffBoundary` (error boundary) alrededor del diff con reseteo por archivo, `.monaco-editor` y `.xterm` en los atajos J/K, tope de 3 s en el debounce, "Cargando diff…" mientras llegan las versiones y test de carrera de versiones).
- Anotaciones de la auditoría (pendientes):
  - Baja: tamaño, unas 390 líneas de TS en 4 archivos.
  - Baja: el test de lista vieja pasa con una sola de las dos defensas borrada.
  - Baja: si falla la carga del chunk lazy, `React.lazy` guarda la promesa rechazada toda la sesión y el fallo queda contenido en el panel (el `DiffBoundary` se resetea por archivo y por lectura nueva, pero el chunk no se vuelve a pedir). Es aceptable.
  - Media (resuelta en el segundo arreglo): resetear el `DiffBoundary` con `key={archivo}:{lecturas}` desmontaba Monaco en cada refresco; ahora la `key` es el archivo y `resetKey={lecturas}` solo levanta un fallo (`getDerivedStateFromProps`).
  - Pendiente de decisión de Danilo: mientras el worktree no existe y la tarea está viva, mostrar "Preparando el worktree…" en vez del error.

### T4.3 Rechazar, aplicar y descartar
- Objetivo: cerrar el ciclo.
- Archivos: `src-tauri/src/git/actions.rs`, `src/features/changes/DecisionBar.tsx`.
- Detalle: rechazar archivo = restaurarlo a la base; "Aplicar a main" = merge de la rama del worktree con confirmación; "Descartar" = borrar worktree y rama con confirmación.
- Seguridad: ninguna acción destructiva sin confirmación en la UI y validación en Rust.
- Tests: en repo temporal, cada acción deja el estado esperado; conflicto de merge informado sin romper nada.
- Estado: partida en ocho (T4.3a a T4.3d4 hechas).
- Ver también: `9b1438b` (T4.3: el worktree sin `.git` no se trata como tarea) y su seguimiento en T4.5 (el `.git` tiene que apuntar a su propia entrada de administración).
- Partida en ocho:

#### T4.3a Rechazar un archivo (Rust)
- Archivos: `src-tauri/src/git/actions.rs` (nuevo), `Busy` en `ChangesError`, `valid_rel` a `pub(super)`, `Hooks::worktree_busy` en `hooks/mod.rs` y registro en `lib.rs`.
- Detalle: comando `changes_reject(path, slug, file)` -> `Ok(())` o error con `kind` (`project|slug|no_worktree|file|busy|git_error|git_missing`). Orden: `valid_rel`, `locate` (mismas validaciones que `changes_list`), tarea viva = `busy`, `file` dentro de la lista de `gather`. Si está en la base como blob: `restore --source=<base> --staged --worktree`; si no: `rm --cached -f --ignore-unmatch` y se borra del disco. Todo con `--literal-pathspecs` (los `[` o `?` del nombre no son comodines) y `core.hooksPath` a `<app_data>\empty-hooks` verificada vacía (mismo patrón que `project_init`). Antes de escribir, `safe_path`: el ancestro existente más cercano canonicalizado tiene que ser el esperado dentro del worktree y, si el archivo existe, ser un archivo común (ni enlace ni carpeta). Un enlace o submódulo en la base da `file`.
- "Tarea viva": el registro de `Hooks` (task_id -> worktree) se llena en `task_start` y se vacía cuando la sesión del PTY termina (`TaskCleanup` en `on_end`); `worktree_busy` lo consulta. Sin servidor de hooks no hay tareas, así que no hay nada vivo.
- Estado: hecha, auditada (arreglos por amend: test de comodines que prueba `--literal-pathspecs` en `rm` y en `restore`, test de enlace y submódulo en la base, `git_error` si falla el borrado tras sacar del índice (reintentar lo completa), `safe_path` exige que el ancestro sea carpeta).
- Anotaciones de la auditoría (pendientes):
  - Media (resuelto en T4.3c3: `changes_reject` frena con `git_programs`): `restore` ejecuta los filtros smudge/process de la config (LFS, o un filtro plantado por el agente en `.git/config` más `.gitattributes`); igual que el checkout de `claude --worktree`. La alternativa es escribir el blob con `cat-file`, pero se pierde autocrlf.
  - Baja (para T4.3d): casos de archivo contra carpeta que no se pueden rechazar (`sub` archivo sin seguimiento contra carpeta `sub/` en la base, `rm` sin `-r`; carpeta `x/` contra archivo `x`) y las carpetas vacías que quedan tras borrar.
  - Baja: `worktree_busy` no ve un `claude` lanzado a mano desde una terminal cmd, ni procesos de fondo que dejó el agente. Para T4.4 y "continuar tarea", todo relanzamiento sobre el slug tiene que pasar por `set_worktree`.
  - Baja: tamaño, el commit toca 6 archivos (4 son de 1 o 2 líneas de registro).

#### T4.3b Descartar el worktree y la rama de una tarea (Rust)
- Archivos: `src-tauri/src/git/actions.rs` (`changes_discard(path, slug)`), `Branch` en `ChangesError` y `root` en `Located` (`changes.rs`), registro en `lib.rs`.
- Detalle: errores con `kind`: `project|slug|no_worktree|busy|branch|git_error|git_missing`. Orden: `validate` + slug, ubicación (`locate_dir` (sin merge-base: una rama huérfana también se descarta) + `check_location`: `.claude`, `worktrees` y el worktree son carpetas reales y la ruta canónica es la esperada), `busy`, rama exactamente `worktree-<slug>` (la de la entrada de `worktree list --porcelain -z`; HEAD suelto u otra rama = `branch`; el worktree principal no puede tener esa rama), `worktree unlock` solo si la entrada dice `locked`, la carpeta se borra con `std::fs::remove_dir_all`, `git worktree remove` sin `--force` con la carpeta ya ausente (solo borra la entrada administrativa de la tarea; no `prune`, que limpia las de todos los worktrees; se verifica que ya no esté), `branch -D worktree-<slug>`. Hooks aislados con `core.hooksPath=<app_data>\empty-hooks`.
- Por qué no `git worktree remove`: con git 2.48.1 en Windows `worktree remove --force` sigue las junctions de adentro del worktree y vacía el destino (se comprobó: una junction a una carpeta de afuera quedó sin sus archivos). `remove_dir_all` de Rust borra por handle sin seguir reparse points: la junction se quita como enlace. Importa para T4.3c: cualquier comando de git que borre o reescriba el worktree (`merge`, `checkout`, `clean`) puede seguir esas junctions.
- Reintentos: si el borrado falla a mitad (archivo abierto) es `git_error` y reintentar lo completa; también si la carpeta ya no existe pero la entrada sigue, o si solo quedó la rama `worktree-<slug>` sin uso y el slug lo entregó `task_start` en esta ejecución (`SlugRegistry::has`; si no, `branch` y no se toca: puede ser una rama hecha a mano; después de reiniciar la app esa rama se limpia a mano). Sin carpeta, sin entrada y sin rama = `no_worktree`.
- Estado: hecha, auditada (arreglos por amend: entradas UNC de `worktree list` no se canonicalizan, `worktree remove` sin `--force` en vez de `prune`, rama sobrante solo si el slug es de esta ejecución, `locate_dir` sin base, tests de bloqueado con carpeta borrada y de solo lectura).
- Notas: se probó que git 2.48.1 en Windows acepta `worktree remove` sin `--force` con la carpeta ausente, también tras `unlock` de una entrada bloqueada.
- Riesgo aceptado: carrera microscópica entre `check_location` y `remove_dir_all` (un enlace puesto en medio); requiere un proceso local que ya podría borrar por su cuenta, y la tarea no está viva.

#### T4.3c1 Aplicar a la rama actual una tarea con commits (Rust)
- Archivos: `src-tauri/src/git/actions.rs` (`changes_apply(path, slug)` -> `{cleaned}`; `inspect` y `teardown` compartidos con `changes_discard`), kinds nuevos en `ChangesError` (`changes.rs`), registro en `lib.rs`.
- Detalle: errores con `kind`: `project|slug|no_worktree|busy|branch|detached|in_progress|dirty|uncommitted|empty|conflict|git_error|git_missing|links|would_overwrite|git_identity|root_dirty_after_error` (`in_progress` incluye `sequencer`). Sin tocar nada si falla una validación: `inspect` (proyecto, slug, ubicación, `busy`, rama exacta `worktree-<slug>`), raíz en una rama (si no, `detached`; si es la de la tarea, `branch`), sin MERGE_HEAD/CHERRY_PICK_HEAD/REVERT_HEAD/`rebase-merge`/`rebase-apply` (`rev-parse --git-path`, `in_progress`), sin cambios en archivos con seguimiento (`status --porcelain -z --untracked-files=no`, `dirty`; lo sin seguimiento no cuenta porque `.claude/worktrees/` aparece así), worktree sin cambios sin commitear (`uncommitted`, temporal hasta T4.3c2) y con commits respecto de la base (`empty`). Merge `--no-ff --no-edit -m "Merge worktree-<slug> (tarea Orquesta)"` con hooks aislados y sin editor; si falla con MERGE_HEAD, `merge --abort` y `conflict`. Después `teardown` con `branch -d` (solo si está mergeada); si la limpieza falla no es un error: `cleaned: false` y se puede descartar después.
- Chequeo previo de rutas (`check_merge_paths`): antes del merge se compara lo que traería la rama con la raíz; si una ruta atraviesa un reparse point de la raíz (`links`) o pisaría un archivo existente sin seguimiento (`would_overwrite`) se corta sin tocar nada. Si el merge falla, `after_failed_merge` vuelve atrás: `merge --abort` solo si el MERGE_HEAD es el de nuestra rama, `reset --merge` al HEAD de antes si no hubo MERGE_HEAD; si la raíz no queda como estaba, `root_dirty_after_error`.
- Estado: hecha (auditada).
- Notas:
  - Además de los filtros smudge/process, `merge` y `commit` ejecutan programas configurados en git (merge drivers vía `.gitattributes` + `merge.<x>.driver`, y `gpg.program` si `commit.gpgsign`). El agente puede plantarlos en `.git/config`, que es compartido. Resuelto en T4.3c3 (`git_programs` frena antes de escribir).
  - Hallazgo: con git 2.48.1 en Windows, `git add -A` sigue una junction de adentro del worktree y mete el contenido de afuera en el índice (comprobado). Por eso T4.3c2 no usa `add -A` a ciegas.
  - Carreras aceptables: entre los chequeos y el merge el agente o Danilo podrían cambiar la raíz o el worktree; se acepta porque es una app personal y `after_failed_merge` deja la raíz como estaba o avisa con `root_dirty_after_error`.
  - LFS y firma: si el repo usa git-lfs o `commit.gpgsign`, git corre programas externos durante el merge; si fallan, el merge falla y se vuelve atrás (los programas de la config local los frena T4.3c3; los de la config global, como LFS o la firma, no).
  - Falsos positivos de `would_overwrite`: la rama agrega el archivo `a` y HEAD tiene la carpeta `a/`; o `Foo.txt` contra `foo.txt` (el disco no distingue mayúsculas). Es seguro, pero el texto de T4.3d no debe culpar a "un archivo tuyo". También se corta con `would_overwrite` si un componente intermedio de la ruta es un archivo (git lo borraría para crear la carpeta) y con `links` si alguna ruta no pasa `valid_rel` (`\`, `..`).
  - Más falsos positivos (seguros, no se pierde nada, pero bloquean con un mensaje que no corresponde; el texto de T4.3d tiene que contemplarlos): (1) `valid_rel` rechaza nombres legítimos con `~` + dígito (`backup~1.txt`, `chunk~2.js`) y salen como `links`; alcanzaría un validador más chico (sin barra invertida, `:`, NUL, `.`, `..`, vacíos) porque el recorrido con `symlink_metadata` ya resuelve los nombres cortos 8.3; queda para revisar, pero NO hay que achicar `valid_rel` para dejar pasar `~1`: abriría el bypass de `CLAUDE~1` (nombre corto de `.claude`), que hoy frena `valid_rel` y `claude_paths` como segunda barrera. (2) Si la tarea convierte un archivo con seguimiento en carpeta (borra `a` y agrega `a/x`) sale `would_overwrite` aunque git lo haría bien; arreglo posible: dejar pasar el componente si está entre los borrados de la diff y en HEAD.
  - Si git falla DESPUÉS de crear el commit de merge (HEAD avanzó, raíz limpia, `HEAD^2 == sha de la rama`), hoy da `root_dirty_after_error` aunque el merge quedó bien: aviso fuerte y falso; se revisa en T4.3d.
  - Varios ancestros comunes: `check_merge_paths` usa una sola merge-base; con historia cruzada ort usa una base virtual y las rutas podrían no coincidir. Improbable en este flujo.
  - Experimento (git 2.48.1.windows.1): sin el chequeo `links`, `git merge --no-ff --no-edit <rama>` desde la raíz con una junction `x` -> `fuera` y una rama que agrega `x/algo.txt` SÍ escribió `fuera/algo.txt`. El chequeo `links` es necesario.

#### T4.3c2 Commit automático del worktree al aplicar (Rust)
- Detalle: si el worktree tiene cambios (incluidos archivos sin seguimiento) se commitean antes del merge y reemplaza el `uncommitted` de T4.3c1. Se commitea la lista completa de cambios sin commitear del worktree (`pending_paths`: `diff --name-only HEAD` + `ls-files --others --exclude-standard`, sin tope; `gather` ya devuelve todo, el tope lo pone `list_at` solo para la pantalla, y el JSON al front no cambió). Se usa lo pendiente respecto de HEAD y no la lista de `gather` (que es respecto de la base e incluye lo ya commiteado: `add` fallaría con un borrado ya commiteado). Antes, se verifica que ninguna ruta de la lista atraviese un reparse point (`symlink_metadata` por componente desde la raíz del worktree); si alguna lo hace, kind `links` sin tocar nada (no se excluye en silencio: un archivo fuera del commit lo borraría la limpieza posterior). Las junctions ignoradas (node_modules) no aparecen en `gather`. Staging explícito `git add -A --literal-pathspecs --pathspec-from-file=- --pathspec-file-nul` por stdin con esas rutas (entran también los borrados); cinturón: `diff --cached --name-only -z <HEAD>` tiene que coincidir exactamente con la lista, si no `git reset -q` (solo el índice del worktree; también deshace lo que el agente hubiera dejado en el índice) y `links`. El commit va sin `-a` ni pathspec, con hooks aislados y la identidad de la config del usuario (sin identidad: `git_identity`, verificada antes de stagear).
- Con `links`, Danilo tiene que quitar el enlace a mano o descartar la tarea; `changes_reject` tampoco puede rechazar archivos bajo un enlace (lo frena `safe_path`), y es correcto. Los commits que el agente haya hecho él mismo en la rama podrían incluir contenido de afuera: Danilo lo ve en la lista de cambios antes de aplicar.
- Orden: las validaciones de la raíz que no tocan nada (identidad, rama, `in_progress`, `dirty`) van antes del commit en el worktree. `empty` y `check_merge_paths` (`would_overwrite`, `links` de la raíz) corren después, porque dependen del commit nuevo: si fallan, el worktree queda con un commit más y sin cambios (Danilo ve lo mismo en la lista); lo mismo si el merge falla. Si el commit falla (firma, hook), `reset -q` y el error; los archivos del worktree no se tocan nunca. `uncommitted` se devuelve en dos capas: (a) antes de tocar nada, si hay un repo anidado sin seguimiento (`sub/` en `ls-files --others`; si no, la limpieza lo borraría en silencio); (b) después del commit, si `status --porcelain -z` no queda vacío (algo que no entró); en ese caso el worktree queda con el commit nuevo. La capa (b) es defensa de reserva: no hay un test realista que la aísle de (a). Un submódulo sucio hoy sale como `git_error` por el cinturón (tras `reset -q`), no como `uncommitted`: entra en `pending` por `diff HEAD`, pero `add` no cambia su sha. Mejora posible: excluir de `pending` los gitlinks (modo 160000) cuyo índice coincide con HEAD, para que (b) los reporte como `uncommitted`. El cinturón que no coincide es `git_error` (`links` queda solo para `check_components`).
- Estado: hecha (auditada).
- Notas:
  - El `reset -q` tras un fallo descarta el índice que el agente había armado (p. ej. un `add -p` parcial distinto del disco); los archivos no se tocan; aceptable.
  - `valid_rel` con `~1` también afecta al worktree (ver T4.3c1; no achicarlo, ver ahí).
  - Si `claude` deja `.claude/settings.local.json` (u otro archivo bajo `.claude/`) sin seguimiento en el worktree, entra en `pending`, se commitea y llega a la rama de la raíz. Danilo lo ve en la lista; queda como decisión de producto para T4.3d.
  - Los tests aíslan la config del sistema; `core.autocrlf=true` (default de Git para Windows) no está probado con la capa (b).
  - Sin tests todavía: ruta no UTF-8 (`git_error`), `add -N` (intent-to-add) y archivo stageado y borrado del disco; submódulo sucio (capa (b)) tampoco tiene test propio.

#### T4.3c3 Frenos antes de escribir: programas configurados en git y cambios en `.claude/` (Rust)
- Archivos: `src-tauri/src/git/guard.rs` (nuevo, con sus tests), `changes.rs` (kinds `git_programs { keys }` y `claude_dir { paths }`), `actions.rs` (solo las llamadas).
- Detalle (decisiones de Danilo, opción B en ambas):
  - `git_programs`: `check_programs` lee solo la config LOCAL (`git config --local --null --name-only --get-regexp .`; y `--worktree` si `extensions.worktreeConfig`) y devuelve los NOMBRES de clave que hacen que git ejecute programas, nunca los valores: `filter.*.clean|smudge|process`, `merge.*.driver`, `gpg.program`, `gpg.*.program`, `gpg.*.defaultKeyCommand` (la firma por ssh corre ese programa), `lfs.extension.*.clean|smudge`, `lfs.customtransfer.*.path` y `lfs.standalonetransferagent` (git-lfs lee de la config local y corre programas), `submodule.recurse` (merge y restore entrarían a submódulos con una config que no se revisa), `core.worktree` (redirige el árbol de trabajo), `core.fsmonitor|sshCommand|askPass|editor|pager`, `sequence.editor`, `diff.external`, `diff.*.textconv|command`, `credential.helper`, `credential.*.helper`, `include.path` y `includeIf.*.path` (con `--local` git no sigue los includes, que podrían traer cualquier cosa). La config global y la del sistema no se miran (ahí viven LFS y la firma de Danilo). Lista ordenada y sin repetir. Se llama dentro de `locate` (raíz y worktree), así que frena antes de cualquier git sobre el árbol de trabajo: `changes_list`, `changes_file`, `changes_reject` y el `inspect` de `changes_apply`. `changes_discard` no se bloquea: `teardown` solo usa `worktree unlock/remove`, `branch -D` y `remove_dir_all`, que no ejecutan filtros; Danilo siempre puede descartar.
  - `claude_dir`: en `changes_apply`, antes de commitear, si alguna ruta que entraría al merge (lo pendiente del worktree más lo que el agente ya commiteó respecto de la base) tiene `.claude` como primer componente (sin distinguir mayúsculas, o el nombre corto 8.3 `CLAUDE~<dígitos>`), se frena con la lista de rutas (ordenadas, tope 20). La app nunca toca `.claude/`: Danilo lo resuelve a mano o descarta.
  - Orden en apply: inspect (con `git_programs` dentro de `locate`), identidad, rama, `in_progress`, `dirty`, `pending_paths` (repo anidado), `claude_dir`, hooks, `commit_pending`, status, `empty`, `check_merge_paths`, merge.
- Estado: hecha (auditada).
- Notas:
  - El reconocimiento de `CLAUDE~<dígitos>` en `claude_paths` es una segunda barrera parcial: Windows genera nombres con hash (`CL3F2A~1`) cuando hay nombres parecidos y esos no se reconocen; la barrera principal es `valid_rel` (rechaza `~` + dígito).
  - T4.3d tiene que explicar `git_programs` en la lista de cambios (p. ej. un `git lfs install --local` legítimo) y ofrecer descartar.
  - Los tests de firma que fallaba con `gpg.program` inexistente ahora usan `gpg.format=ssh` con una `user.signingkey` que no existe (`gpg.program` lo frena `git_programs`).
  - Los tests no pueden simular la config global: `git_command` borra todas las variables `GIT_*` (incluida `GIT_CONFIG_GLOBAL`). Lo que la deja afuera es `--local`.
  - Claude Code suele ignorar `.claude/settings.local.json` con el ignore global de git del usuario; ese archivo no entra en `pending` y no dispara `claude_dir` (se pierde con la limpieza, como cualquier ignorado).
  - `git_programs` bloquea aunque el programa sea inofensivo (por ejemplo un filtro de LFS en la config local): Danilo tiene que moverlo a la config global o descartar. El texto de T4.3d debe explicarlo.
  - Listar cambios y leer versiones (T4.1) ahora también frenan con `git_programs`: el `diff` contra el árbol de trabajo ejecutaría `clean`/`process` y las extensiones de LFS. `changes_discard` usa `locate_dir` y no se bloquea.
  - Carreras: el agente podría cambiar `.git/config` entre el chequeo y el merge (requiere otro proceso, porque la tarea no está `busy`); aceptable, igual que en T4.3c1.
  - Tamaño: 4 archivos de código (Baja; mismo precedente que T4.1 y T4.3a).
  - Claves revisadas que no importan para los comandos de la app: red (`remote.*`, `http.*`, `uploadpack.*`, `core.gitProxy`, `core.alternateRefsCommand`), `mergetool.*`/`difftool.*`/`pager.<cmd>` (solo se usan con esos comandos o con una terminal), `gc.*`/`maintenance.*` (comandos internos) y las que la app ya pisa con `-c` (`core.hooksPath`, `core.fsmonitor`).
  - Lo pendiente de `pending_paths` y `claude_dir` se calcula antes del commit; si algo cambia entre medio, vale la nota de carreras de T4.3c1.

#### T4.3d1 Clientes y mensajes de las acciones (pantalla)
- Archivos: `src/features/changes/changesApi.ts` (+ tests).
- Detalle: `changesReject`, `changesDiscard` y `changesApply` (devuelve `{cleaned}`, validado con `esApplied`). `changesErrorMessage(e, accion)` cubre todos los `kind` de `ChangesError` con texto fijo; `git_error` y el genérico dependen de la acción (`listar|rechazar|aplicar|descartar`). `git_programs { keys }` y `claude_dir { paths }` muestran la lista (tope 20, caracteres de control y bidi reemplazados por `?`, 200 caracteres por ítem); si llegan mal formadas el mensaje sale sin lista. `would_overwrite` y `links` hablan en términos neutros y dicen que no se tocó nada.
- Estado: hecha

#### T4.3d2 Barra de decisión (pantalla)
- Archivos: `src/features/changes/DecisionBar.tsx` (nuevo), `App.tsx`, `App.css`.
- Detalle: botones Rechazar archivo (el seleccionado), Aplicar y Descartar, los tres con confirmación en un diálogo que dice qué va a pasar. Una sola acción a la vez (ref síncrona + botones deshabilitados). Después de cada acción se refresca la lista. `cleaned: false` avisa que el merge se hizo y que se puede descartar después (queda solo Descartar). Tras aplicar o descartar con éxito la barra queda cerrada. El botón pasó a "Aplicar a la rama actual" (el merge va a la rama de la raíz, no siempre `main`). Los mensajes de `git_programs` aparecen en la lista de cambios (vía `useChanges`) y Descartar sigue disponible.
- Estado: hecha (sin prueba visual ni con `claude` real).

#### T4.3d3 Arreglos de la barra de decisión (pantalla)
- Archivos: `DecisionBar.tsx`, `App.tsx` (más `changesApi.ts` y `App.css`, líneas sueltas).
- Detalle (anotaciones de la auditoría de T4.3d1/T4.3d2 y dudas de Danilo):
  - M1: `App` guarda "hay una acción en curso" (estado + ref síncrona). Mientras dure no se cambia de proyecto (`confirmarCambio` devuelve `false` antes de tocar nada y `abrirProyecto` no cambia) ni se arranca otra tarea (`TeamPanel` recibe `tareaViva || accion`). `DecisionBar` avisa `onEnCurso(false)` en el `finally` aunque ya no esté montada.
  - B4: test con dos confirmaciones en el mismo `act` (solo la ref `corriendo` las frena). Probado con mutación.
  - M2: tests de foco (Cancelar al abrir, Enter ahí no ejecuta, Tab atrapado, foco vuelve al botón que abrió, foco a la zona de la barra tras confirmar) y de cambio de tarea con una promesa pendiente.
  - B5 y duda 3: con la tarea viva los tres botones están apagados y se lee "La tarea sigue corriendo" (Rust con `busy` es la segunda barrera).
  - Duda 1: tras aplicar o descartar bien, `Task.decision` pasa a `aplicada`/`descartada`: el título dice "Tarea aplicada/descartada" y se oculta la lista (no se muestra el error `no_worktree`). Con `cleaned: false` se mantiene el aviso y el botón Descartar.
  - B6: `git_error` al rechazar dice "Si sigue fallando, resolvelo a mano".
  - B7: `root_dirty_after_error` con estilo fuerte (`--bad`, borde grueso) y sin Aplicar ni Rechazar hasta un "Actualizar" manual de la lista (contador `refrescoManual`; los refrescos automáticos no cuentan); Descartar queda.
  - B8: `limpio` corta por puntos de código (200, con "…") y reemplaza también U+200B a U+200F, U+061C, U+FEFF, U+2028 y U+2029.
  - B9: tras confirmar el foco va a la zona de la barra (`tabIndex=-1`); la región viva (`role=status`, `aria-live` asertivo en errores) está siempre montada.
  - Duda 2 de Danilo: no se agrega Descartar dentro del mensaje de la lista.
- Estado: hecha

#### T4.3d4 Rama destino visible y verificada
- Archivos: Rust (`changes.rs`, `actions.rs`, un ajuste en los tests de `guard.rs`) y pantalla (`changesApi.ts`, `DecisionBar.tsx`, `App.tsx`).
- Detalle: `changes_list` devuelve `root_branch` (rama actual de la raíz, `null` con HEAD suelto). `changes_apply` recibe `branch` (la que vio Danilo) y, antes de tocar nada, verifica que sea exactamente la rama actual; si no, kind `branch_changed`. Pantalla: el diálogo de Aplicar dice "Aplicar la tarea a <rama>", sin rama (HEAD suelto) Aplicar queda apagado con el motivo, y `branch_changed` se explica y refresca.
- Rust: justo antes del `merge` se repite la verificación de rama y de HEAD (`still_on`); si cambió, `branch_changed` sin tocar la raíz (puede quedar el commit automático en el worktree, como con `empty`). Queda la ventana de milisegundos entre esa lectura y el `merge`. La rama de `changes_list` es solo para mostrar: si no se puede leer, sale `null`. Una sola función de lectura (`current_branch`).
- Pantalla: `esChanges` valida `root_branch` (texto o `null`); el diálogo de Aplicar dice "Aplicar la tarea a <rama>" (con `limpio`) y `changesApply` manda `root_branch` tal cual, nunca el texto limpiado; `branch_changed` tiene mensaje; con HEAD suelto Aplicar queda apagado con el motivo. Descartar tras un apply con `cleaned: false` deja la tarea como aplicada. El contador de "Actualizar" se lee al terminar la acción (y "Actualizar" se apaga mientras corre). "Nueva tarea" y el clic en un proyecto reciente explican "Hay una acción en curso".
- Notas:
  - Ningún test falla si se borra la llamada a `still_on` en `apply_task`: haría falta un punto de inyección `#[cfg(test)]`. Aceptado como segunda barrera de una carrera documentada.
  - El test `si_no_se_puede_leer_la_rama_la_lista_sale_sin_ella` asume que la carpeta temporal no está dentro de un repo (no se puede usar `GIT_CEILING_DIRECTORIES` porque `git_command` limpia las variables `GIT_*`).
  - Excepción consciente de tamaño: la pantalla de T4.3d4 toca 7 archivos de código (unas 90 líneas) porque hay que pasar props por la cadena (`useChanges`, `App`, barra, panel, lista); partirlo dejaba Aplicar roto a mitad de camino. Además mezcló los arreglos de la auditoría de T4.3d3 (B1 a B5); la próxima vez van en su propio commit.
  - Mejora posible (visto en la prueba visual): si un refresco de la lista falla con `git_programs`, se sigue viendo la lista vieja arriba del mensaje y Aplicar queda habilitado con la rama anterior (Rust igual lo frena). Con `git_programs` convendría ocultar la lista vieja.
  - Prueba visual: a 390 px la fila de botones de la barra desbordaba 38 px (columna de decisión de 300 px fija y botones sin `flex-wrap`); se arregló con `flex-wrap` y `min-width: 0`. Tras aplicar o descartar el diff muestra "Sin cambios para mostrar.".
  - Aplicar queda apagado con motivo si `root_branch` no se pudo leer, es `null` (HEAD suelto) o mide más de 255 bytes (Rust lo rechazaría siempre).
- Estado: hecha (auditada)

### T4.4 Tareas en paralelo
- Objetivo: que varios agentes `desarrolla` trabajen a la vez, cada uno en su tarea y su worktree (decisión de Danilo, 2026-12-14). Se parte en T4.4a a T4.4h (lote 9, rama `feat/lote-9-paralelo`).
- Estado: partida en ocho (T4.4a a T4.4h hechas).
- Decisiones de Danilo (2026-12-16):
  - Hasta 3 tareas vivas a la vez por app, tope aplicado en Rust.
  - Cambio de tarea con pestañas arriba del centro (prompt corto, punto de estado, color del agente).
  - Una terminal por tarea, todas montadas; solo la seleccionada visible.
  - "Audita": uno por tarea, pero se implementa en la fase 5 (T5.1); T4.4 deja el registro de ocupación listo.
  - Las tareas no se persisten por ahora (persistir la lista queda como tarea futura).
  - Cambiar de proyecto con tareas vivas: confirmación y se cierran todas (como hoy).
  - Aplicar, descartar o rechazar una tarea mientras otra corre en el mismo proyecto: permitido, con lock por proyecto en Rust; en pantalla una sola acción a la vez para toda la app.

#### T4.4a Lock por proyecto en las acciones (Rust)
- Archivos: `src-tauri/src/git/actions.rs`, `src-tauri/src/git/changes.rs` (kind), `src-tauri/src/lib.rs` (`.manage`).
- Detalle: `ProjectLocks` (conjunto de claves tomadas: `.git` común canónico en minúsculas) tomado sin esperar (`try_acquire`) en `changes_apply`, `changes_discard` y `changes_reject` después de validar el proyecto y antes de cualquier lectura o git de la acción; si está tomado, kind nuevo `project_busy` sin tocar nada. `changes_list` y `changes_file` no lo toman (solo leen). Sin lock, dos `apply_task` sobre la misma raíz se cruzan: si el merge de B falla por el `index.lock` de A y HEAD todavía no se movió, `after_failed_merge` de B hace `reset -q --merge <head_before>` y puede pisar el merge de A a medio escribir; `teardown` (`worktree remove`, `branch -D`) puede cruzarse con un merge por `packed-refs.lock`. `busy` solo mira el worktree de esa tarea. La clave es el `.git` común del repo (`git_common_dir`, en minúsculas), no la carpeta de trabajo: dos carpetas pueden compartir `.git` y lo que se pisa son los refs y `packed-refs`.
- Notas:
  - El lock es por proceso: no excluye a otra instancia de Orquesta ni a un `git merge` manual de Danilo. La raíz queda cubierta en parte por `still_on`, `in_progress` y `after_failed_merge`. Single-instance o un lock en el `.git` común sería una decisión de arquitectura.
  - Escrituras sin lock aceptadas: `task_start` (`info/exclude`; `worktree add` crea un ref suelto y no toma `packed-refs.lock`) y el agente de otra tarea viva (`gc --auto` puede correr `pack-refs` y chocar con `branch -d`, que da `cleaned: false` y se reintenta, o con el merge, que cae en `after_failed_merge`).
  - Los pánicos que el lock tolera (envenenado, guard que suelta) valen sin `panic = "abort"` (dev y test); en release un pánico cierra la app.
- Tests: misma raíz anidada (apply, discard y reject frenados y el repo intacto), a mano, proyectos distintos libres, capitalización, lock envenenado, pánico en la acción suelta la clave, JSON `project_busy`.
- Estado: hecha (auditada)

#### T4.4b Registro de tareas vivas y agente ocupado (Rust)
- Archivos: `src-tauri/src/hooks/mod.rs`, `src-tauri/src/agents/mod.rs`.
- Detalle: el registro de `hooks/mod.rs` (antes `task_id` a worktree) guarda por tarea `worktree` (se completa en `set_worktree`), `root` y `dev_id`; `reserve_task` chequea (`MemberBusy` por proyecto + id, luego `TooManyTasks` con tope `MAX_LIVE_TASKS` = 3) y da de alta bajo un mismo lock, solo en memoria; `release_task` y `end_task` la dan de baja (idempotentes); `member_busy` y `live_count` para T5.1 (T4.4g calcula los ocupados en el front). En `start_task`, antes de token, settings, slug y proceso: `TaskError::MemberBusy` y `TaskError::TooManyTasks` (JSON `member_busy`, `too_many_tasks`). Si falla `begin_task` se libera con `release_task`; después lo libera `TaskCleanup`.
- Estado: hecha (auditada)

#### T4.4c Mensajes nuevos (pantalla)
- Archivos: `src/features/tasks/tasksApi.ts` (`member_busy`, `too_many_tasks`), `src/features/changes/changesApi.ts` (`project_busy`).
- Estado: hecha

#### T4.4d Estado de varias tareas en App (pantalla)
- Archivos: `src/features/tasks/useTasks.ts` nuevo, `App.tsx`.
- Detalle: lista de tareas, seleccionada, arrancar agrega, cambiar por key, `algunaViva`, ocupados. La vista todavía muestra solo la seleccionada.
- Estado: hecha

#### T4.4e Terminales por tarea siempre montadas (pantalla)
- Archivos: `App.tsx`, `usePty.ts` (no mandar resize con tamaño 0; ajustar al volverse visible), `Terminal.tsx` (sin cambios: ocultar se hace desde `App` con `hidden`).
- Estado: hecha

#### T4.4f Pestañas de tareas (pantalla)
- Archivos: `src/features/tasks/TaskTabs.tsx` nuevo, `App.tsx`, `App.css`. Además `TeamPanel.tsx` (una línea: `onArrancar` pasa el color del agente, que la pestaña guarda en la tarea) y `useTasks.ts` (campo `color`).
- Estado: hecha

#### T4.4g Estado en vivo de varios agentes y "Nueva tarea" con tareas vivas (pantalla)
- Archivos: `useAgentEvents.ts` (mapa taskId a estado), `TeamPanel.tsx`, `NewTaskDialog.tsx` (agentes ocupados deshabilitados). Si no entra, se parte en g1/g2. Entró en un solo commit: `useAgentEvents(tareas)` devuelve `estadoDe(taskId)` y `alEscribir(taskId)` con un solo oyente mientras haya alguna tarea viva; `TeamPanel` recibe `vivas`, `ocupados` y `vivos` (por agente) en vez de `tareaViva`/`vivo`.
- Arreglos de la auditoría: (B1) `App` pasa `estados={porPestana}` a `TaskTabs`. (B2) con una acción en curso las pestañas se deshabilitan y `elegirPestana` no hace nada; lo que la barra tiene que recordar por tarea (`sinLimpiar`, `raizEn` y el contador `manual` de "Actualizar") vive en `Task` y la barra lo recibe por `inicial` y lo informa con `onRecordar`; `decision` bloquea los tres botones.
- Estado: hecha (auditada)

#### T4.4h Cerrar pestañas y errores de arranque en "Nueva tarea" (pantalla)
- Archivos: `src/features/tasks/TaskTabs.tsx` (✕), `useTasks.ts` (`cerrar`), `App.tsx` (`cerrarPestana`, `rechazo`), `TeamPanel.tsx` y `NewTaskDialog.tsx` (error en el diálogo), `useAgentEvents.ts` (limpieza), `App.css`.
- Detalle (decisiones de Danilo, 2026-12-18):
  - ✕ solo en pestañas de tareas no vivas (terminadas, cortadas, aplicadas, descartadas, rechazadas o con error); nunca en una que corre ni con una acción en curso. Cerrar quita la tarea de la lista y desmonta su terminal. Si era la seleccionada pasa a la vecina (la siguiente, si no la anterior) o a ninguna.
  - `useAgentEvents` olvida el estado de los `taskId` que ya no están en la lista (cerrar una pestaña o `cerrarTodas`).
  - Si `task_start` falla con `member_busy` o `too_many_tasks`, la tarea se quita (no queda pestaña) y "Nueva tarea" se abre con el prompt, el agente y el mensaje fijo de `tasksApi.ts`; se puede elegir otro agente o cancelar. Los demás errores de arranque siguen como antes (pestaña en error y `borrador`).
- Estado: hecha (auditada); arreglos de la auditoría: rechazo sin abrir el diálogo durante una acción ni con la edición de un miembro abierta, rechazo tardío descartado tras cambiar de proyecto, diálogo remontado con el prompt rechazado, nota fija de `sin_limpiar` en la barra; arreglos de la auditoría de los ajustes (test de selección tras rechazo en App, scroll limitado a la fila de pestañas).
- Prueba visual (2026-12-18): build de producción con `invoke` simulado, 1920 y 390: dos y tres tareas, estado en vivo por pestaña, ✕ en la terminada, rechazo `member_busy` con el diálogo y el prompt, tope de 3 con Nueva tarea deshabilitada; sin scroll horizontal de la página. Ajustes: en la fila de un agente ocupado, "ocupado" va junto al nombre y el modelo queda a la derecha como en las demás; tras un rechazo de arranque vuelve a quedar seleccionada la pestaña que estaba antes de arrancar (si existe; ✕ sigue con la vecina); la pestaña seleccionada se lleva a la vista moviendo solo el scroll de la fila (como `nearest`, sin animación).

#### Después de T4.4
- El punto de estado no distingue "terminó bien" de "se cortó" (las dos son `terminada`).
- Se pierden los primeros eventos de hook de una tarea hasta que llega su `taskId` y el `listen` asíncrono se suscribe. Arreglo posible: escuchar mientras haya alguna `corriendo` y guardar un rato los eventos de ids desconocidos.
- Justo después de cambiar de proyecto con 3 tareas vivas, Rust puede devolver `too_many_tasks` un momento, porque libera los cupos cuando muere cada PTY (el mensaje es correcto). Si molesta en la prueba real: reintentar o pedir `live_count`.
- Una acción en curso bloquea "Nueva tarea" en toda la app: decisión de Danilo, se mantiene.
- Persistir las tareas en `tasks.json` (Rust, con auditoría): hoy se pierden al cerrar la app.
- "Audita" por tarea: T5.1 (un auditor por tarea, usando el registro de ocupación de T4.4b).
- Si llega un rechazo (`member_busy`/`too_many_tasks`) con "Nueva tarea" abierto y texto escrito, el diálogo se remonta con el prompt rechazado y lo escrito se pierde; dos rechazos seguidos: el segundo pisa al primero. Arreglo posible: no remontar si hay texto y mostrar solo el error, o encolar rechazos.
- Tests de `agents` lentos: `los_ids_de_tarea_son_unicos` y `al_terminar_la_tarea_se_libera_el_agente_y_el_cupo` esperan hasta 10 s a que termine el `claude` falso. Si aparecen fallos intermitentes, cerrar la terminal en vez de esperar.
- Tras un `member_busy`, el diálogo "Nueva tarea" preselecciona el mismo agente (el rechazado, si sigue ocupado queda deshabilitado y se elige el primero libre; aceptado).

## Fase 5: auditoría

### Fase 5: decisiones (lote 10, rama `feat/lote-10-auditoria`)
- Motivo del cambio respecto del plan original: según la documentación de Claude Code, `--permission-mode plan` no es una barrera dura. Al terminar, aceptar el plan (o Shift+Tab en ese aviso) saca a la sesión del modo plan y empieza a editar; y un comando de shell durante el plan puede modificar archivos. `--tools` quita herramientas del contexto del modelo, y las reglas deny valen en todos los modos.
- Decisiones de Danilo (2026-12-18, "todo lo recomendado"):
  1. El auditor corre en una terminal interactiva (como quien desarrolla) con `--model <modelo> --permission-mode plan --tools "Read,Grep,Glob"`, con el proceso parado dentro del worktree de la tarea (sin `--worktree`: al reusar un nombre, `claude` puede resetear el worktree si está limpio).
  2. Sin `git`: Rust genera el diff de la tarea contra su base en un archivo temporal fuera del proyecto (carpeta de datos de la app, una por auditoría, tope de tamaño) y lo habilita con `--add-dir <carpeta>`; el prompt fijo de auditoría dice qué leer. El archivo se borra al terminar la auditoría o al cerrar la tarea. Nunca se loguea su contenido.
  3. Botón "Auditar" en la barra de decisión, habilitado solo con la tarea de desarrollo terminada (su proceso salió) y sin decidir.
  4. Si el equipo tiene un solo "audita", se usa ese; si hay varios, se elige en un menú chico.
  5. El auditor no cuenta para el tope de 3 tareas vivas, pero queda ocupado (`member_busy`) hasta que termine.
  6. Mientras audita, Rust bloquea aplicar, descartar y rechazar sobre esa tarea (`worktree_busy` incluye al auditor).
  7. Se puede volver a auditar: la nueva auditoría reemplaza las observaciones. No se persisten (como las tareas).
  8. Observaciones: severidad (`alta`, `media`, `baja`), archivo, línea y texto; clic abre el diff en esa línea. Si el bloque JSON no es válido o falta: "Ver en la terminal".
  - El texto final sale del campo `last_assistant_message` del hook `Stop` (documentado; no hace falta leer el transcript).
- Pendiente con el `claude` real: que `claude` arranque con todos los flags del auditor (`--restricted`, `--setting-sources user`, `--strict-mcp-config`, `--tools`, `--add-dir`). Además: que `--tools "Read,Grep,Glob"` deje al auditor sin Edit, Write ni Bash (pedirle que edite y ver que no puede), que aceptar el plan no edite, que `--add-dir` le deje leer el diff y que el `Stop` traiga `last_assistant_message`. Y que con `--setting-sources user` los hooks pasados por `--settings` sigan llegando, y que un `.claude/settings.json` del worktree con un hook `SessionStart` NO corra. Y que con `--restricted` el auditor no pueda leer archivos fuera del worktree y de la carpeta del diff, y que los hooks de `--settings` sigan llegando.

### T5.1a Comando del auditor (Rust)
- Archivos: `src-tauri/src/agents/command.rs` (y tests).
- Detalle: `build_args` para `audita`: `--model`, `--permission-mode plan`, `--tools "Read,Grep,Glob"`, `--add-dir <carpeta del diff>`, `--settings`, `--` y el prompt fijo de auditoría (en Rust, no viene del front; pide un bloque JSON final con `observaciones: [{archivo, linea, severidad, texto}]`). Sin `--worktree`. El de desarrolla no cambia.
- Tests: el comando del auditor lleva exactamente un `--permission-mode plan`, un `--tools` con exactamente `Read,Grep,Glob`, un `--add-dir`, y nunca Edit, Write, Bash, `--dangerously-skip-permissions` ni `bypassPermissions`; ruta de `--add-dir` fuera del proyecto; prompt fijo.
- Estado: hecha (auditada). Anotación MEDIA para Danilo: `--tools` no saca las herramientas MCP (`mcp__*`) del repo del cliente ni del usuario; propuesta `--strict-mcp-config` sin `--mcp-config`.

### T5.1b Diff de la tarea en un archivo temporal (Rust)
- Archivos: `src-tauri/src/agents/audit.rs` nuevo (y `git/` si hace falta reusar la lectura de cambios).
- Detalle: genera el diff del worktree contra la base de la tarea (con el `git` instalado, como en `git/changes.rs`) en `<datos de la app>/audits/<task_id>/cambios.diff`, con tope de tamaño (si se pasa, se corta con aviso dentro del archivo); crea y borra la carpeta; nombres creados por la app, nunca del front.
- Tests: diff con archivos agregados, modificados, borrados y binarios; tope; borrar dos veces; carpeta fuera del proyecto; task_id que la app no creó.
- Estado: hecha (auditada); arreglos de la auditoría: re-chequeo de programas antes de git, diff sin escribir blobs (add -N + árbol contra base), tiempo máximo, limpieza en error; arreglos de la re-auditoría: hooksPath vacío en todo git del diff, Job Object, stdin con plazo, sin carpetas en los agregados, aviso de nombres no UTF-8
- Limpieza del cierre (hecha, commit de Fase 5): junctions o symlinks a carpetas entre los agregados no entran (test con `mklink /J`); test de que un `core.hooksPath` local del cliente no le gana al `-c`; strings con `\n`; `status --porcelain` con assert. NO se hace: carrera mínima entre lanzar git y asignarlo al Job Object (arreglo posible: CREATE_SUSPENDED o PROC_THREAD_ATTRIBUTE_JOB_LIST).
- Anotaciones de la auditoría de 8432eb3 (aceptadas, sin código): `is_reserved` ampliado hace que archivos `com0.c`, `lpt0.txt` o `conin$` den `links` al aplicar (mensaje engañoso; raro) y un slug `com0` viejo ya no se descarta; el commit de limpieza juntó Rust de varias tareas (aceptado solo para la limpieza). Resuelto en `T4.3: el worktree sin .git no se trata como tarea`: `locate` exige `<wt>/.git` como archivo (si no, `no_worktree`; solo queda Descartar), el `worktree unlock` va después de borrar la carpeta y un `.git` que es carpeta o enlace se quita sin seguirlo.

### T5.1c Lanzar el auditor y ocupación (Rust)
- Archivos: `src-tauri/src/agents/audit_run.rs` nuevo, `src-tauri/src/hooks/mod.rs`, retoques en `lib.rs`, `agents/mod.rs` (y `git/actions.rs` para el lock).
- Detalle: comando `audit_start(task_id, audit_id)`: valida que la tarea exista, que su desarrollo terminó, que no esté decidida y que el miembro sea `audita`; reserva al auditor (ocupado, sin contar para el tope de 3); genera el diff (T5.1b), arma el comando (T5.1a) y abre la PTY con cwd en el worktree canónico; al salir libera la reserva y borra el diff. `worktree_busy` cuenta al auditor, así que aplicar, descartar y rechazar dan el error de ocupado mientras audita. Errores nuevos con `kind` (`not_finished`, `not_auditor`, `member_busy`, ...).
- Tests: auditar antes de terminar, tarea decidida, miembro que no es `audita`, auditor ocupado, aplicar mientras audita, liberación al salir y al fallar, re-auditar.
- De la auditoría de T5.1a (d045b50, aprobada con anotaciones): `diff_dir` se canonicaliza y tiene que ser exactamente `<datos de la app>/audits/<task_id>` (task_id creado por la app, nombre `[a-z0-9-]`), sin junction ni symlink; se pasa a `build_audit_args` sin el prefijo `\\?\` (test con `\\?\C:\...`). Sacar los `#[allow(dead_code)]` de T5.1a y el bucle de un solo elemento del test `desarrolla_nunca_lleva_flags_prohibidos_y_pide_permiso_por_defecto`. Errores propios del auditor con `kind` (hoy mapean a `TaskError::Member`).
- De la re-auditoría de T5.1b: `prepare_diff` ahora recibe `hooks_dir` (`<datos>/empty-hooks`). El diff lee y hashea todos los archivos versionados (el índice de read-tree no tiene stat) y pasa por filtros globales (LFS puede escribir en `.git/lfs/objects`); en repos grandes puede dar `git_timeout`: medir en la prueba real y, si pasa, avisar en el mensaje.
- Estado: hecha; configuración del worktree fuera del auditor (`--setting-sources user`, `--strict-mcp-config`); `--restricted` (aprobado por Danilo, 2026-12-18); arreglos de la auditoría (re-auditada, aprobada con anotaciones): lock de proyecto en audit_start. Comando `audit_start(path, slug, audit_id, rows, cols, on_event)` en `agents/audit_run.rs` (respuesta `{pty_id, task_id}` con `task_id` `a-N`); registro de vivos con rol (`reserve_audit` en `hooks/mod.rs`; el tope de 3 y `live_count` cuentan solo desarrollos, `worktree_busy` cuenta ambos). Errores con `kind`: `member`, `not_auditor`, `not_finished`, `task_gone`, `member_busy`, `audit_busy`, `claude_missing`, `too_many_terminals`, `pty`, `hooks`, `git`, `diff`, `interrupted`, `slug`, `project`. Se ubica el worktree dos veces (una para reservar, otra justo antes de `prepare_diff`) y se exige que sea el mismo. Arreglos de la auditoría: `audit_start` toma el lock del proyecto (el de aplicar/descartar/rechazar, `lock_project`) solo para ubicar y reservar; si está tomado, `project_busy`. Un worktree sin su `.git` (aplicado con la limpieza a medias) da `task_gone`. Pendiente: tope propio de auditorías (B3), medir en la prueba real.
- Resuelto en e15c3b8 (A1, auditoría de f679c18): con cwd en el worktree el auditor cargaba `.claude/settings*.json` y `.mcp.json` que pudo escribir quien desarrolla; ahora corre con `--setting-sources user` y `--strict-mcp-config` (aprobado por Danilo, 2026-12-18). Auditoría de e15c3b8: aprobada con anotaciones.
- Limpieza del cierre (hecha, commit de Fase 5): `teardown` borra primero `<worktree>/.git` y después la carpeta (un fallo a mitad deja siempre la carpeta sin `.git`, así `audit_start` da `task_gone`); test con archivo trabado antes de `.git` en el orden de recorrido (`.claude/` no sirve: aplicar lo rechaza); literales con `\n`. NO se hace: tope propio de auditorías (B3) y `projects::validate` doble en `start_audit` (inofensivo).

### T5.2a Observaciones desde el hook Stop (Rust)
- Archivos: `src-tauri/src/agents/findings.rs` nuevo, `src-tauri/src/hooks/server.rs` (tomar `last_assistant_message` solo para auditorías, con tope de tamaño).
- Detalle: extraer el último bloque ```json del texto, validar (lista de hasta N observaciones; `severidad` en lista cerrada; `archivo` relativo, sin `..`, dentro del worktree; `linea` entero positivo; `texto` con tope) y emitir un evento `audit-findings` con `{task_id, estado: "ok" | "invalido", observaciones}`. El texto crudo nunca va al front ni a logs.
- Tests: JSON válido, inválido, vacío, sin bloque, varios bloques (gana el último), severidad desconocida, ruta absoluta o con `..`, campos de más, topes; JSON exacto del evento.
- Estado: hecha (auditada); lector tolerante (pendiente de auditoría). Validación de `archivo` solo sintáctica (el auditor puede comentar archivos borrados por la tarea); T5.2b debe canonicalizar dentro del worktree al abrir el diff. `linea` null o ausente = sin línea.
- Limpieza del cierre (hecha, commit de Fase 5): `is_reserved` cubre `COM0`, `LPT0`, `COM¹ COM² COM³`, `LPT¹ LPT² LPT³`, `CONIN$` y `CONOUT$` sin distinguir mayúsculas (`com0` deja de ser slug válido); un error de sintaxis JSON en cualquier parte del bloque (anidamiento > 128, `1e400`, surrogate suelto) da `invalido`, documentado y con test; el test del token de auditoría sin registro comprueba que el texto no sale en lo emitido.
- Lector tolerante (decisión de Danilo, 2026-12-18): cada observación se valida por separado; las válidas se muestran y las inválidas se descartan y se cuentan en `descartadas: u32` del evento (`{task_id, estado, observaciones, descartadas}`). Campos desconocidos se ignoran (no se copian). `severidad` acepta mayúsculas; `texto` permite `\t` además de `\n`. Más de 200: se leen las primeras 200 y el resto suma a `descartadas` (un solo contador). `estado` es `ok` si hubo un bloque JSON con la forma `{"observaciones":[...]}` (aunque haya descartadas) e `invalido` si falta el bloque, no parsea, no tiene esa forma o hay un ````json` abierto sin cerrar después del último cerrado. `clean_path` rechaza nombres reservados de Windows y componentes que terminan en punto o espacio. Test de token de auditoría sin registro (no emite y el texto se descarta).
- Anotaciones de la auditoría de 433d641 (aprobada; para la limpieza del cierre): `clean_path` acepta nombres reservados (`CON`, `nul.txt`) y componentes que terminan en punto o espacio (reusar `is_reserved`); un ````json` abierto sin cerrar después del último cerrado debería dar `invalido`; falta test de token de auditoría con registro vacío; Archivos reales: `findings.rs`, `hooks/server.rs`, `hooks/mod.rs`, `lib.rs` y retoques en `agents/mod.rs`, `audit_run.rs`. (Hechas en el lector tolerante: nombres reservados, punto o espacio final, bloque sin cerrar y el test del registro vacío.)

### T5.2b Botón Auditar, terminal y panel de observaciones (pantalla)
- Archivos: `src/features/audit/auditApi.ts`, `src/features/audit/FindingsPanel.tsx`, `DecisionBar.tsx`/`App.tsx` (botón y segunda terminal). Si no entra, se parte en b1/b2.
- Detalle: botón "Auditar" (menú si hay varios auditores), la segunda terminal de la tarea muestra al auditor, panel con observaciones por severidad; clic abre el diff en archivo y línea; "Ver en la terminal" si es inválido; aplicar/descartar/rechazar deshabilitados mientras audita.
- Ruta de una observación (de la auditoría de T5.2a): `archivo` se usa SOLO como clave contra la lista de cambios del worktree (`changes_list`) y para abrir el diff por el comando Rust existente de `git/versions.rs` (que ya valida con `is_reserved`, `canonical` y `same_path`). Prohibido armar rutas en TS o sumar un comando que lea con esa ruta sin esa validación. Si el archivo no está en la lista de cambios, la observación se muestra sin enlace.
- Si `descartadas > 0`, el panel muestra "N observaciones descartadas, ver en la terminal" (con `estado: ok` y la lista de las válidas).
- Si la auditoría termina sin evento `audit-findings` (p. ej. el `Stop` llegó cuando ya se había cerrado), el panel muestra "Ver en la terminal".
- Partición (solo pantalla, de corrido): b1 `auditApi.ts` (comando, mensajes por kind, validación de `audit-findings`) y estado de auditoría por tarea en `useTasks.ts` (hecha); b2 botón y menú en `DecisionBar.tsx` con aplicar/descartar/rechazar apagados mientras audita (y el equipo hacia `App` por `TeamPanel.tsx`); b3 segunda terminal por tarea en `App.tsx` y estado "Auditando…" en el riel; b4 `FindingsPanel.tsx`, el evento `audit-findings` y el salto al diff.
- Estado: hecha (auditada); limpieza del cierre: terminar al responder pty_close, auditStop en auditApi, confirmación con informe inválido, fin en la terminal del auditor, test intermitente. Antes: arreglos de la auditoría (re-auditados): pestaña no cerrable con auditor, topes en code points, salto con fin de línea mezclado y consumido una vez, aviso de cómo terminar, tests de carreras, punto de la pestaña al auditar; salto en archivos CRLF (regresión de la re-auditoría de eb902d2). Decidido por Danilo (2026-12-18): un `audit-findings` inválido que llega con un informe ok ya recibido no lo pisa: se conservan las observaciones y se avisa "La última respuesta del auditor no trae un informe; ver en la terminal."; un ok nuevo reemplaza al anterior y limpia el aviso; re-auditar empieza de cero. Terminar auditoría (botón en la barra, `pty_close` de la terminal del auditor; confirma si aún no hay informe) y "Auditando…" en el riel para el auditor trabajando (hechos). (Antes: b1 a b5, pendiente de auditoría de los que tocan lógica: `useTasks`, `useAuditFindings`, `auditApi`). b4 = `FindingsPanel.tsx` y `useAuditFindings.ts` (el salto a la línea de `DiffView.tsx` entró por error en b4); b5 = conexión en `App.tsx` y tests del salto. El texto de la observación se limpia de caracteres de control; el estado en vivo del auditor en el riel dice "Auditando…" cuando trabaja (los demás estados, los textos de siempre). Prueba visual (2026-12-18): build de producción con invoke simulado, 1920 y 390: auditar, Auditando… en el riel, observaciones por severidad, clic salta al archivo, archivo fuera de los cambios sin enlace, descartadas, Terminar auditoría habilita aplicar y la terminal muestra el fin. Ajustes: panel de auditoría a todo el ancho a 390, barra de etapas según el estado (Desarrollo, Auditoría, Tu revisión; las previas quedan completadas, `aria-current="step"` en la activa); un `Exit` tras cerrar la terminal desde afuera no repite el aviso de fin; si `auditStop` falla se avisa que el auditor puede seguir ocupado. Pendiente con el `claude` real: que el `Stop` del auditor llegue con `a-N` y el salto a la línea se vea bien en Monaco (prueba visual de Danilo).

### T4.5 El worktree atado a su propio repo (Rust)
- Objetivo: que un worktree cuyo `.git` fue reescrito (`gitdir: <raíz>/.git` o el de otro worktree) no se trate como tarea, para que Aplicar y Rechazar no operen sobre el índice ni la rama de la raíz (MEDIA de la auditoría de 9b1438b).
- Archivos: `src-tauri/src/git/changes.rs` (`check_bound`), `src-tauri/src/projects/mod.rs` (`git_command`), `src-tauri/src/agents/audit_run.rs` (quita un chequeo duplicado); tests en `git/actions.rs` y `git/changes.rs`.
- Detalle: `locate`, después de exigir `.git` como archivo, llama a `check_bound`: `rev-parse --path-format=absolute --git-dir` en el worktree tiene que dar una carpeta cuyo padre es `<git-common-dir>/worktrees` y cuyo archivo `gitdir` vuelve (canonicalizado) a `<wt>/.git`; si no, `no_worktree` (la carpeta deja de ser una tarea y solo queda Descartar; no se agregó un kind nuevo, así el front no cambia). `locate_dir` (Descartar) no se toca: todos sus git corren en la raíz. `git_command` fija `GIT_CEILING_DIRECTORIES=<raíz>\.claude\worktrees` cuando el directorio es `.claude/worktrees/<x>`: sin `.git`, git falla en vez de subir a la raíz (un único lugar, cubre lecturas, escrituras y auditor). Se quitó el `.git` redundante de `audit_run.rs`. Tests: el `junction` de los tests ahora falla si `mklink` falla.
- Tests: `.git` hacia la raíz, hacia otro worktree y hacia una carpeta inventada: `no_worktree`, listar/aplicar/rechazar sin tocar la raíz (HEAD, estado y ramas iguales) y Descartar funciona; techo de `GIT_CEILING_DIRECTORIES` con `.git` borrado; Descartar con un archivo abierto (`share_mode(0)`) falla, deja la entrada `locked` y el reintento completa (falla si se revierte el orden unlock/remove).
- Estado: hecha (auditada); arreglos de la auditoría: rutas relativas de worktree, commondir verificado
- Anotaciones de la re-auditoría de 9910de1 (aprobada): el test `commondir_hacia_otro_repo_no_es_tarea` debería usar un `otro` con commits y la rama `worktree-tarea` (hoy distingue solo por el tipo de error); los tests de rutas relativas exigen git ≥ 2.48 (fallan en vez de saltearse); la segunda llamada a `rev-parse` convierte `GitMissing` en `NoWorktree` (cosmético). Tests intermitentes de desmontaje arreglados en c849f38.

### Después de la fase 5 (anotaciones de la auditoría de 9b1438b, aprobada)
- HECHO en T4.5. MEDIA (anterior al lote 10, tarea propia, recomendada antes de la prueba real): `locate` solo exige que `<wt>/.git` sea un archivo, no adónde apunta su `gitdir:`. Si quien desarrolla lo reescribe como `gitdir: <raíz>/.git`, Aplicar (`commit_pending`) y Rechazar (`restore`, `rm --cached`) operan sobre el repo principal y pueden commitear en la rama de la raíz. Arreglo: comparar `rev-parse --path-format=absolute --git-dir` del worktree con `<git-common-dir>/worktrees/<id>`, o correr esos git con `GIT_DIR`/`GIT_WORK_TREE` explícitos.
- HECHO en T4.5. BAJA: `GIT_CEILING_DIRECTORIES=<raíz>\.claude\worktrees` en los git que corren en el worktree, para que sin `.git` fallen en vez de subir a la raíz (cubre la carrera de `changes_list`/`changes_file` sin lock).
- HECHO en T4.5. BAJA: test que falle si se revierte el orden unlock/remove de `teardown` (archivo abierto sin `FILE_SHARE_DELETE`); `assert!` en el helper `junction` de los tests (hoy un `mklink` fallido saltea el test en verde); chequeo de `.git` duplicado en `audit_run.rs` (ya lo hace `locate`); en T4.3 remitir a 9b1438b.

### Anotaciones de la auditoría de 6dec1a1 (T4.5, aprobada con anotaciones)
- HECHO en el arreglo. MEDIA: con `worktree.useRelativePaths` (git 2.48+) el `gitdir` de la carpeta de administración es relativo: `check_bound` lo resuelve contra esa carpeta. BAJA: además se compara `rev-parse --git-common-dir` del worktree con el de la raíz (un `commondir` reescrito hacia otro repo no es tarea).
- BAJA, documentada: una ruta de proyecto con `;` rompe el techo `GIT_CEILING_DIRECTORIES` en Windows (`;` es el separador de la variable). `locate` sigue exigiendo `.git`, así que el techo es una segunda barrera.
- Endurecimiento futuro: correr los git de escritura del worktree con `--git-dir=<carpeta de administración validada>` y `--work-tree=<wt>` explícitos (cierra la ventana entre el chequeo y el uso), y un kind propio `worktree_tampered` con mensaje en el front cuando se toque esa pantalla.

## Fase 6: voz y pulido

### T6.1 Transcripción local con Whisper
- Objetivo: dictar el prompt sin que el audio salga de la PC.
- Archivos: `src-tauri/src/voice/mod.rs`.
- Detalle: captura con `cpal`, transcripción con `whisper-rs` (whisper.cpp), español. Modelo descargado una vez a la carpeta de datos.
- Decisiones de Danilo (2026-12-19): crates `cpal` =0.18.2 (Apache-2.0) y `whisper-rs` =0.16.0 (Unlicense), solo CPU (sin features de GPU). Modelo `ggml-small-q5_1.bin` (~190 MB): lo descarga Danilo una vez a la carpeta de datos y la app verifica su SHA-256 antes de cargarlo (la app no descarga nada). El test con audio real es `#[ignore]` y se corre local; el CI corre solo los tests sin modelo. Compilar necesita CMake (`winget install Kitware.CMake`, lo instala Danilo; el CI `windows-latest` ya lo trae). Va en el lote 12, después de T6.3 y T6.4.
- Seguridad: el audio vive en memoria y se descarta; nunca a disco ni a logs.
- Tests: sin micrófono devuelve error claro; audio de prueba transcribe texto esperado.
- Estado: pendiente

### T6.2 Botón de micrófono
- Archivos: `src/features/voice/MicButton.tsx`, ajuste en `NewTaskDialog.tsx`.
- Detalle: igual al prototipo (onda mientras escucha, tocar para cortar).
- Estado: pendiente

### T6.3 Aceptar o rechazar por bloque (hunk)
- Detalle: decisiones por hunk como en el prototipo; "Aplicar a main" solo con todo decidido.
- Decisiones de Danilo (2026-12-19):
  - Rechazar un bloque lo revierte en el worktree (`git apply -R` de un parche con ese solo hunk), sin vuelta atrás, igual que "Rechazar archivo". `apply_task` y el merge `--no-ff` de la rama no cambian.
  - Sin diálogo al rechazar un bloque: aviso en pantalla.
  - Archivos nuevos, sin seguimiento, borrados y binarios son un solo bloque (todo o nada); su rechazo reutiliza `reject_file`.
  - "Todo decidido" = cada bloque aceptado o rechazado y al menos uno aceptado (como el prototipo), con "Aceptar todo el archivo".
  - Las decisiones viven en memoria (sin formato persistido); al cerrar la app se pierden.
  - Si el diff cambia, un aceptado se conserva solo si su `id` sigue presente; el resto vuelve a "sin decidir".
  - Bloques de git con 3 líneas de contexto (`-U3`). El `id` sale de la ruta, el `old_start` de la cabecera `@@` (coordenada de la base) y las líneas del hunk, más su ordinal entre hunks idénticos; sin `new_*` ni `fn`; nunca un índice solo. El front manda `(file, hunk_id)` y Rust regenera el diff y busca el id; si no está, error `hunk` y no toca nada.
- Partición:
  - T6.3a (Rust): comando `changes_hunks`, solo lectura, mismas validaciones que `changes_file`; devuelve `[{id, old_start, old_lines, new_start, new_lines, fn?}]` o `whole: true`. Topes de hunks y tamaño. Archivos: `git/hunks.rs` (nuevo), `git/mod.rs`, `lib.rs`. Estado: hecho
    - Auditoría (be7539d, aprobado con anotaciones). Para T6.3b: armar la cabecera del parche solo con `diff --git`, `---` y `+++` (sin `old mode`/`new mode`/`index`: revertir un bloque no debe revertir un `chmod`), con test de cambio de modo + contenido; el test `archivo_de_mas_de_1_mb_es_too_large_sin_correr_diff` debe llamar con `u64::MAX` para que solo lo frene el pre-chequeo. Para T6.3c: `fn` llega como `null` (no ausente) y `too_large` necesita mensaje en `changesApi.ts`; con `too_large` el archivo se decide entero. Opcional: el pre-chequeo de tamaño podría usar `cat-file -s` y `metadata().len()` en vez de leer los contenidos (hoy hasta ~2 MB extra por llamada, acotado).
  - T6.3b (Rust): comando `changes_reject_hunk`, mismo orden de chequeos que `reject_file` (`valid_rel`, `locate`, `busy`, `gather`, `safe_path`, hooks vacíos, `with_project`), `apply -R --check` y luego `apply -R` por stdin con `write_git_in`; kind nuevo `hunk`. Un archivo de un solo bloque (nuevo, sin seguimiento, borrado, binario o solo de modo) da `hunk` sin tocar nada: para esos el front usa `changes_reject`. Con `core.autocrlf=true` un archivo LF puede quedar entero en CRLF, igual que con `restore`. Tests: CRLF con `core.autocrlf`, archivo staged a medias, hunk ya commiteado en la rama, rutas con `[`/`?`, hunks idénticos repetidos. Estado: hecho
    - Auditoría (048f6da, aprobado con anotaciones). Baja: `-c apply.ignoreWhitespace=no` es una protección sin test que falle si se quita (el parche sale del disco dentro del lock y encaja exacto igual); se podría sacar el armado de argumentos a una función y testearlo. Para T6.3c: con `--check` fallido el error es `hunk` aunque la causa sea otra, así que el texto dice "El bloque ya no está o no se pudo revertir. Recargá la lista.". Si T6.3 suma más Rust, mover el rechazo a `git/hunk_reject.rs`.
  - T6.3c (pantalla): clientes `changesHunks`/`changesRejectHunk`, validador, mensaje del kind `hunk`, `useChanges` relee los hunks con la lista. Estado: hecho
  - T6.3d (pantalla): tarjetas por bloque con Aceptar/Rechazar e "Ir al bloque", decoraciones en Monaco, decisiones en memoria por tarea. Estado: hecho
  - T6.3e (pantalla): "Aplicar" habilitado solo con todo decidido, resumen "N por decidir", marcas por archivo en la lista; el resumen en un componente aparte (DecisionBar ya tiene 456 líneas). Estado: hecho
    - Auditoría de T6.3c-e (2e4af33, 1f6ed0f, 59ab641; arreglos f81473b; aprobado con anotaciones). Anotables: (1) Baja: si el archivo abierto cambia de huella y la lectura nueva de sus bloques falla, puede seguir contando como "todo aceptado"; arreglo: que los bloques lleven el número de lectura de la lista y conciliar solo si coincide. (2) La huella (`status|additions|deletions|binary`) no detecta una edición que deje los mismos conteos. (3) Baja: las marcas de Monaco pueden verse corridas un instante entre la lectura de versiones y la de bloques. (4) Baja: un archivo cuyos bloques fallan (error que no es `too_large`) bloquea "Aplicar" hasta rechazarlo o recargar; falla a salvo. (5) Desvío de la regla de tamaño: T6.3d tocó 6 archivos y ~660 líneas; debió partirse (decisiones puras; decoraciones; tarjetas + cableado + CSS).
    - Decisiones de Danilo (lo recomendado): para aplicar hay que abrir cada archivo (también nuevos y borrados); sin contador de rechazados por ahora; atajos `A`/`R` por bloque para después de T6.4.
- Anotado: tras rechazar bloques, el informe de auditoría (T5.2) cita líneas del diff anterior; mostrar "la auditoría es anterior a tus cambios" queda para después.
- Estado: hecho

### T6.4 Avatares, logo y animaciones
- Detalle: iniciales por agente (la foto queda para después: pide formato persistido y Rust), logo de `design/logo/` (texto del logotipo pasado a trazos), pulso solo mientras trabaja, `prefers-reduced-motion`.
- Hecho: `Avatar.tsx` (iniciales y contraste WCAG) en el equipo y en "Nueva tarea"; lockup SVG en la cabecera; pulso único en `.dot.trabajando` y anillo fijo con movimiento reducido.
- Anotado: usar `orquesta-appicon.svg` para los íconos de Tauri queda para T7.1.
- Estado: hecho

## Fase 7: cierre

- Cierre del lote 11 (prueba visual con build de producción e `invoke` simulado): en 1920 se ven bien las tarjetas por bloque, las decoraciones de Monaco (verde al aceptar), el aviso de rechazo, "Todo decidido" que habilita Aplicar, las iniciales y el logo en trazos. Anotables: (1) en 390×844 la región "Cambios" queda en ~36 px de alto (la fila es `minmax(0, 1fr)` y las terminales se llevan 240 px), así que tarjetas y diff no se pueden usar en angosto; venía de antes, pero con las tarjetas es peor: darle un mínimo a esa fila o apilar con scroll en `@media (max-width: 640px)`. (2) El aviso "Bloque N rechazado" sigue visible al pasar a otro archivo de la misma tarea (se limpia por tarea, no por archivo). (3) En el panel del equipo el avatar y el punto de estado van uno al lado del otro: revisar si el punto puede ir como anillo del avatar. (4) Falta `favicon.ico` (404 en la consola).

### T7.1 Revisión de seguridad e instalador
- Objetivo: revisar CSP, capabilities, validaciones de rutas y comandos, servidor de hooks, logs; `npm audit` y `cargo audit` en verde; generar el instalador y probarlo con un repo descartable.
- Estado: pendiente
