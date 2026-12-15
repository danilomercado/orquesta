//! Ayuda para los tests de T2.4b. Imprime el directorio de trabajo y cada
//! argumento recibido (sin el nombre del programa) como `[[<hex UTF-8>]]`, uno
//! por línea, y sale. El hex evita que la terminal (ConPTY) altere comillas o
//! saltos de línea.

use std::io::Write;

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

fn main() {
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut out = format!("[[{}]]\n", hex(&cwd.to_string_lossy()));
    for arg in std::env::args_os().skip(1) {
        out.push_str(&format!("[[{}]]\n", hex(&arg.to_string_lossy())));
    }
    // Solo si se pide: valor de cada variable de ARGV_ECHO_VARS (lista separada
    // por comas), como `NOMBRE=valor`, o `NOMBRE-` si no está definida.
    for name in std::env::var("ARGV_ECHO_VARS")
        .unwrap_or_default()
        .split(',')
    {
        if name.is_empty() {
            continue;
        }
        let line = match std::env::var(name) {
            Ok(v) => format!("{name}={v}"),
            Err(_) => format!("{name}-"),
        };
        out.push_str(&format!("[[{}]]\n", hex(&line)));
    }
    out.push_str("FIN\n");
    let mut so = std::io::stdout();
    let _ = so.write_all(out.as_bytes());
    let _ = so.flush();
    // ConPTY necesita un instante para volcar la salida antes del cierre.
    std::thread::sleep(std::time::Duration::from_millis(300));
}
