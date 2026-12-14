//! Decodificación de UTF-8 que llega en bloques de cualquier tamaño.
//! Un carácter puede ocupar 1 a 4 bytes y un bloque puede cortarlo por la
//! mitad: esos bytes sobrantes se devuelven para anteponerlos al próximo bloque.

/// Decodifica `bytes`. Devuelve el texto y los bytes de un carácter cortado
/// al final (0 a 3 bytes). Cada secuencia inválida en el medio da un único
/// U+FFFD. Nunca se pierde ni se inventa un carácter por un corte.
pub fn split_utf8(bytes: &[u8]) -> (String, Vec<u8>) {
    let mut text = String::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                text.push_str(valid);
                break;
            }
            Err(e) => {
                let (valid, after) = rest.split_at(e.valid_up_to());
                text.push_str(std::str::from_utf8(valid).unwrap_or_default());
                match e.error_len() {
                    // Secuencia inválida completa: un solo reemplazo.
                    Some(n) => {
                        text.push('\u{FFFD}');
                        rest = &after[n..];
                    }
                    // El bloque termina a mitad de un carácter: se guarda.
                    None => return (text, after.to_vec()),
                }
            }
        }
    }
    (text, Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_completo() {
        assert_eq!(split_utf8(b"hola"), ("hola".to_string(), vec![]));
    }

    #[test]
    fn bloque_vacio() {
        assert_eq!(split_utf8(b""), (String::new(), vec![]));
    }

    #[test]
    fn enie_partida_entre_dos_bloques() {
        let n = "ñ".as_bytes(); // [0xC3, 0xB1]
        let (t1, pend) = split_utf8(&[b'a', n[0]]);
        assert_eq!((t1.as_str(), pend.as_slice()), ("a", &n[..1]));
        let mut siguiente = pend;
        siguiente.extend_from_slice(&[n[1], b'b']);
        assert_eq!(split_utf8(&siguiente), ("ñb".to_string(), vec![]));
    }

    #[test]
    fn byte_invalido_en_el_medio_da_un_solo_reemplazo() {
        assert_eq!(split_utf8(b"a\xFFb"), ("a\u{FFFD}b".to_string(), vec![]));
        assert_eq!(split_utf8(b"\xFF"), ("\u{FFFD}".to_string(), vec![]));
    }

    #[test]
    fn emoji_de_4_bytes_cortado_en_cada_posicion() {
        let e = "😀".as_bytes();
        assert_eq!(e.len(), 4);
        for corte in 1..4 {
            let (t, pend) = split_utf8(&[b"x", &e[..corte]].concat());
            assert_eq!(t, "x", "corte {corte}");
            assert_eq!(pend, &e[..corte], "corte {corte}");
            // Con el resto del carácter se reconstruye entero.
            let mut sig = pend;
            sig.extend_from_slice(&e[corte..]);
            assert_eq!(split_utf8(&sig), ("😀".to_string(), vec![]));
        }
    }

    #[test]
    fn invalido_y_cortado_en_el_mismo_bloque() {
        let e = "😀".as_bytes();
        let (t, pend) = split_utf8(&[b"a\xFFb", &e[..2]].concat());
        assert_eq!(t, "a\u{FFFD}b");
        assert_eq!(pend, &e[..2]);
    }

    #[test]
    fn el_pendiente_nunca_pasa_de_3_bytes() {
        // Cualquier corte de cualquier carácter y bytes sueltos.
        let cadena = "añ€😀\u{FFFD}z".as_bytes().to_vec();
        for fin in 0..=cadena.len() {
            let (_, pend) = split_utf8(&cadena[..fin]);
            assert!(pend.len() <= 3, "fin {fin}: {pend:?}");
        }
        for b in 0..=255u8 {
            let (_, pend) = split_utf8(&[b]);
            assert!(pend.len() <= 3);
        }
        let (_, pend) = split_utf8(&[0xF0, 0x9F, 0x98]);
        assert_eq!(pend.len(), 3);
    }

    #[test]
    fn un_lead_seguido_de_ascii_es_invalido_no_pendiente() {
        // 0xC3 seguido de 'a' no es un carácter cortado: es inválido.
        assert_eq!(split_utf8(&[0xC3, b'a']), ("\u{FFFD}a".to_string(), vec![]));
    }
}
