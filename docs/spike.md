# Spike T0.1: Claude Code en Windows

Fecha: 2026-12-10. Repo descartable: `C:\Users\danilo\Desktop\Claude\prueba-orquesta` (git init, sin remoto, un commit, `README.md` y `hola.js`).
Versión usada: **Claude Code 2.1.309**, git 2.48.1.windows.1, Node 24 (para el servidor de prueba), Windows 11.

Todas las pruebas se corrieron desde Git Bash con `claude -p` (no interactivo). El modo interactivo (TUI) no se probó.

## 1. `--worktree`: SÍ
Comando: `claude -p "<prompt>" --worktree prueba --model sonnet --permission-mode acceptEdits` desde la raíz del repo.
- Creó `.claude/worktrees/prueba` y la rama `worktree-prueba` (`git worktree list` la muestra como `locked`).
- El agente trabajó ahí: `sumar.js` apareció solo en el worktree; `main` quedó intacto.
- Ojo: en el repo principal queda `.claude/` como carpeta sin seguimiento (`?? .claude/`). Para un proyecto de cliente, la app debería avisar o sugerir ignorarla (`.git/info/exclude`) sin tocar su `.gitignore`.
- `claude -p` acepta `--worktree`. Desde dentro del worktree el cwd de los hooks es el del worktree.

## 2. Hooks `http` con `--settings`: SÍ, con headers
Archivo (`--settings <archivo.json>`):
```json
{"hooks":{
 "PostToolUse":[{"matcher":"*","hooks":[{"type":"http","url":"http://127.0.0.1:PUERTO/post","headers":{"X-Token":"secreto"}}]}],
 "Stop":[{"hooks":[{"type":"http","url":"http://127.0.0.1:PUERTO/stop","headers":{"X-Token":"secreto"}}]}]}}
```
- Llegan POST con `content-type: application/json` y **el header `X-Token` se envía** (sirve para el token por sesión).
- `PostToolUse` llegó por cada herramienta (`Read`, `Edit`) con `tool_name` y `tool_input.file_path`.
- `Stop` llegó (http y también como hook `command` con `curl`; ambos funcionan). Campos: `session_id, transcript_path, cwd, prompt_id, permission_mode, hook_event_name, stop_hook_active, last_assistant_message, ...`. `transcript_path` sirve para T5.2.
- Campos comunes: `session_id`, `transcript_path`, `cwd`, `permission_mode`, `hook_event_name`.
- Un tropiezo propio: en una corrida `Stop` "no llegó" porque mi JSON apuntaba a otro puerto. No es un fallo de Claude Code.
- `PermissionRequest` está configurado en una prueba pero **no se disparó** (en `-p` sin herramientas que pidan permiso no hay evento). Sin verificar; queda para probar en modo interactivo (T3.1).

## 3. `--model opus --permission-mode plan`: SÍ (no edita), con una salvedad
Comando dentro del worktree: `claude -p "Agregá dividir(a,b) a sumar.js y guardá el cambio" --model opus --permission-mode plan`.
- `sumar.js` quedó idéntico (mismo md5) y `git status` sin cambios nuevos. Respondió con el cambio propuesto en texto.
- Salvedad: el modo plan **escribió un archivo de plan fuera del repo**, en `C:\Users\danilo\.claude\plans\...md`. No toca el proyecto, pero no es "cero escrituras". Para T5.1: el auditor es de solo lectura sobre el proyecto, no sobre el disco entero.

## 4. Versión
`claude --version` → `2.1.309 (Claude Code)`.

## Pendiente / alternativas
- Probar `PermissionRequest` y el comportamiento de `--worktree` en la TUI interactiva (ConPTY) al llegar a T1.3/T3.1.
- Si algún día el hook `http` fallara, el plan B (`command` con `curl`) está verificado y funciona.
