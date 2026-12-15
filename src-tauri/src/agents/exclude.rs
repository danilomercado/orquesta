//! `.git/info/exclude`: lista de ignorados LOCAL del repo (no se commitea ni se
//! comparte, a diferencia de `.gitignore`). Ahí se agrega `.claude/worktrees/`
//! para que los worktrees de las tareas no ensucien el estado del proyecto.
//! Nunca se toca `.gitignore` ni `.claude/` del proyecto.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

const LINE: &[u8] = b".claude/worktrees/";

fn has_line(content: &[u8]) -> bool {
    content
        .split(|b| *b == b'\n')
        .any(|l| l.trim_ascii() == LINE)
}

/// Error si `p` existe y es un enlace de cualquier tipo (symlink, junction u
/// otro punto de reparse): escribir a través de él saldría de la carpeta `.git`.
fn reject_link(p: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    match std::fs::symlink_metadata(p) {
        Ok(m)
            if m.file_type().is_symlink()
                || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 =>
        {
            Err(std::io::Error::other("enlace en la ruta de exclude"))
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Agrega `.claude/worktrees/` a `<git_common_dir>/info/exclude` si no está
/// (línea igual, ignorando espacios y retornos de carro en los extremos). Crea `info/` si
/// falta, conserva el contenido tal cual (bytes, aunque no sea UTF-8) y escribe
/// de forma atómica: archivo temporal único en la misma carpeta + `sync_all` +
/// rename. Si `info` o `exclude` son enlaces, falla sin escribir. Si el rename
/// falla pero otro proceso ya dejó la línea, es éxito.
pub fn ensure_excluded(git_common_dir: &Path) -> std::io::Result<()> {
    static N: AtomicU32 = AtomicU32::new(0);
    let info = git_common_dir.join("info");
    reject_link(&info)?;
    std::fs::create_dir_all(&info)?;
    let file = info.join("exclude");
    reject_link(&file)?;
    let mut content = match std::fs::read(&file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    if has_line(&content) {
        return Ok(());
    }
    if !content.is_empty() && !content.ends_with(b"\n") {
        content.push(b'\n');
    }
    content.extend_from_slice(LINE);
    content.push(b'\n');
    let tmp = info.join(format!(
        "exclude.orquesta-{}-{}.tmp",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&content)?;
    f.sync_all()?;
    drop(f);
    if let Err(e) = std::fs::rename(&tmp, &file) {
        let _ = std::fs::remove_file(&tmp);
        // Quizá otro proceso ganó la carrera y ya la escribió.
        return match std::fs::read(&file) {
            Ok(b) if has_line(&b) => Ok(()),
            _ => Err(e),
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::testutil::TempDir;

    fn leer(t: &TempDir) -> String {
        std::fs::read_to_string(t.path().join("info").join("exclude")).unwrap()
    }

    fn escribir(t: &TempDir, s: &str) {
        std::fs::create_dir_all(t.path().join("info")).unwrap();
        std::fs::write(t.path().join("info").join("exclude"), s).unwrap();
    }

    #[test]
    fn sin_archivo_ni_carpeta_info_lo_crea() {
        let t = TempDir::new();
        ensure_excluded(t.path()).unwrap();
        assert_eq!(leer(&t), ".claude/worktrees/\n");
    }

    #[test]
    fn conserva_el_contenido_y_agrega_el_salto_que_falta() {
        let t = TempDir::new();
        escribir(&t, "# comentario\n*.log");
        ensure_excluded(t.path()).unwrap();
        assert_eq!(leer(&t), "# comentario\n*.log\n.claude/worktrees/\n");
        escribir(&t, "a\r\nb\n");
        ensure_excluded(t.path()).unwrap();
        assert_eq!(leer(&t), "a\r\nb\n.claude/worktrees/\n");
    }

    #[test]
    fn no_duplica_la_linea_aunque_tenga_espacios_o_crlf() {
        for previo in [
            ".claude/worktrees/\n",
            "x\n  .claude/worktrees/  \n",
            "x\r\n.claude/worktrees/\r\ny\r\n",
            "x\n.claude/worktrees/",
        ] {
            let t = TempDir::new();
            escribir(&t, previo);
            ensure_excluded(t.path()).unwrap();
            assert_eq!(leer(&t), previo, "no debía cambiar");
        }
    }

    #[test]
    fn una_linea_parecida_no_cuenta_como_presente() {
        let t = TempDir::new();
        escribir(
            &t,
            "# .claude/worktrees/\n.claude/worktrees\n!.claude/worktrees/\n",
        );
        ensure_excluded(t.path()).unwrap();
        assert!(leer(&t).ends_with("!.claude/worktrees/\n.claude/worktrees/\n"));
    }

    #[test]
    fn es_idempotente_y_no_deja_temporales() {
        let t = TempDir::new();
        escribir(&t, "a\n");
        ensure_excluded(t.path()).unwrap();
        ensure_excluded(t.path()).unwrap();
        assert_eq!(leer(&t), "a\n.claude/worktrees/\n");
        let n = std::fs::read_dir(t.path().join("info")).unwrap().count();
        assert_eq!(n, 1);
    }

    #[test]
    fn conserva_bytes_que_no_son_utf8() {
        let t = TempDir::new();
        std::fs::create_dir_all(t.path().join("info")).unwrap();
        std::fs::write(t.path().join("info").join("exclude"), b"\xff\xfe\n").unwrap();
        ensure_excluded(t.path()).unwrap();
        let b = std::fs::read(t.path().join("info").join("exclude")).unwrap();
        assert_eq!(b, b"\xff\xfe\n.claude/worktrees/\n");
    }

    #[test]
    fn un_enlace_en_info_o_en_exclude_se_rechaza_sin_escribir() {
        let t = TempDir::new();
        let destino = t.path().join("afuera");
        std::fs::create_dir_all(&destino).unwrap();
        let comun = t.path().join("comun");
        std::fs::create_dir_all(&comun).unwrap();
        // Junction (no pide privilegios): `info` -> `afuera`.
        let st = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(comun.join("info"))
            .arg(&destino)
            .output()
            .unwrap();
        if !st.status.success() {
            return; // sin forma fiable de crear el enlace en esta máquina
        }
        assert!(ensure_excluded(&comun).is_err());
        assert_eq!(std::fs::read_dir(&destino).unwrap().count(), 0);
        // `exclude` como symlink de archivo: se omite si no hay privilegios.
        let comun2 = t.path().join("comun2");
        std::fs::create_dir_all(comun2.join("info")).unwrap();
        let real = t.path().join("real.txt");
        std::fs::write(&real, "x\n").unwrap();
        if std::os::windows::fs::symlink_file(&real, comun2.join("info").join("exclude")).is_ok() {
            assert!(ensure_excluded(&comun2).is_err());
            assert_eq!(std::fs::read_to_string(&real).unwrap(), "x\n");
        }
    }
}
