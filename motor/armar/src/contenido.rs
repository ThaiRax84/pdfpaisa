use crate::incrustadas::{Certeza, Imagen};
use crate::lectura::par;
use crate::limpieza::FlujoLimpio;
use crate::palabras::{Fin, Trozos, comentarios, en_blanco, es_operador, es_regular};
use crate::visores::{COLORES, ESTADOS, FORMAS, LETRAS, PROPIEDADES, SOMBRAS, TRAMAS};
use lopdf::Stream;
use std::ops::Range;

/// Si puede haber algo que limpiarle a un contenido: comentarios, imágenes o parte de una. La mayoría
/// no trae nada y se sabe sin separar sus palabras.
pub fn por_limpiar(contenido: &[u8]) -> bool {
    if !contenido.contains(&b'%') && !puede_traer_imagenes(contenido) {
        return false;
    }
    let mut visto = 0;
    let mut trozos = Trozos::de(contenido);
    let trae_algo = trozos.by_ref().any(|trozo| {
        let entre = &contenido[visto..trozo.start];
        visto = trozo.end;
        entre.contains(&b'%') || matches!(&contenido[trozo], b"BI" | b"ID")
    });
    trae_algo || contenido[visto..].contains(&b'%') || trozos.fin() != Fin::Cerrado
}

fn puede_traer_imagenes(contenido: &[u8]) -> bool {
    let entre_otras = |lugar: usize| {
        let antes = lugar.checked_sub(1).map(|antes| contenido[antes]);
        let pegadas = [antes, contenido.get(lugar + 2).copied()];
        !pegadas.into_iter().flatten().any(es_regular)
    };
    let abre = |a, b| ((a == b'B') & (b == b'I')) | ((a == b'I') & (b == b'D'));
    let mut desde = 0;
    while let Some(lugar) = par(contenido, desde, abre) {
        if entre_otras(lugar) {
            return true;
        }
        desde = lugar + 1;
    }
    false
}

/// Pasa a `con` cada operación de un contenido y lo escrito desde la anterior. `None` si el contenido
/// acaba a medias o si `con` no entiende alguna.
pub fn operaciones(
    contenido: &[u8],
    mut con: impl FnMut(&[u8], &[u8]) -> Option<()>,
) -> Option<()> {
    let mut desde = 0;
    let mut trozos = Trozos::de(contenido);
    while let Some(trozo) = trozos.next() {
        let palabra = &contenido[trozo.clone()];
        if !es_operador(palabra) {
            continue;
        }
        let escrito = &contenido[desde..trozo.end];
        // Lo que sigue no lleva delante los datos de la imagen.
        desde = match palabra {
            b"ID" => trozos.cierre.as_ref()?.sigue,
            _ => trozo.end,
        };
        con(palabra, escrito)?;
    }
    (!trozos.a_medias).then_some(())
}

/// En qué categoría de los recursos busca una operación los nombres que lleva delante.
pub fn categoria_de(operador: &[u8]) -> Option<usize> {
    Some(match operador {
        b"cs" | b"CS" | b"ID" => COLORES,
        b"gs" => ESTADOS,
        b"Tf" => LETRAS,
        b"scn" | b"SCN" => TRAMAS,
        b"BDC" | b"DP" => PROPIEDADES,
        b"sh" => SOMBRAS,
        b"Do" => FORMAS,
        _ => return None,
    })
}

/// Un contenido que ya se miró.
pub struct Limpio {
    /// Falta si no hubo nada que cambiarle.
    pub nuevo: Option<Vec<u8>>,
    pub dudas: bool,
    pub fin: Fin,
}

/// El contenido sin sus comentarios, que ningún visor muestra, y con cada imagen que trae dentro
/// pasada por `limpiar`, como cualquier otra. `None` si no se sabe qué es imagen y qué no: entonces no
/// se puede tocar nada.
pub fn limpio(
    contenido: &[u8],
    mut limpiar: impl FnMut(&Stream) -> Option<Option<FlujoLimpio>>,
) -> Option<Limpio> {
    let mut cambios = Vec::new();
    let mut dudas = false;
    let mut abierta = None;
    let mut visto = 0;
    let mut trozos = Trozos::de(contenido);
    while let Some(trozo) = trozos.next() {
        quitar_comentarios(contenido, visto..trozo.start, &mut cambios);
        visto = trozo.end;
        match &contenido[trozo.clone()] {
            b"BI" => {
                abierta.is_none().then_some(())?;
                abierta = Some(trozo.start);
            }
            b"ID" => {
                let inicio = abierta.take()?;
                let cierre = trozos.cierre.take()?;
                visto = cierre.sigue;
                (cierre.certeza != Certeza::Ninguna).then_some(())?;
                let datos = &contenido[cierre.datos.clone()];
                let imagen = trozos.imagen.take();
                // Quien toma como dato el segundo byte de un salto verá distinta la que se escriba.
                let con_otro_dato = cierre.datos.start - trozo.end > 1
                    && imagen.as_ref().is_some_and(Imagen::empieza_justo);
                let limpia = imagen.and_then(|imagen| imagen.limpia(datos, &mut limpiar));
                dudas |= cierre.certeza == Certeza::SegunSusDatos || limpia.is_none();
                if let Some(Some(nueva)) = limpia {
                    dudas |= con_otro_dato;
                    // La descripción se escribe de nuevo, ya sin comentarios.
                    while cambios.pop_if(|(donde, _)| donde.start > inicio).is_some() {}
                    cambios.push((inicio..cierre.sigue, nueva));
                } else if !en_blanco(&contenido[cierre.datos.end..cierre.sigue - 2]) {
                    cambios.push((cierre.datos.end..cierre.sigue, b"\nEI".to_vec()));
                }
            }
            // El de una imagen que se cerró antes.
            palabra if es_operador(palabra) && palabra.ends_with(b"EI") => return None,
            _ => {}
        }
    }
    let fin = trozos.fin();
    (fin != Fin::AMedias).then_some(())?;
    quitar_comentarios(contenido, visto..contenido.len(), &mut cambios);
    Some(Limpio {
        nuevo: (!cambios.is_empty()).then(|| con_cambios(contenido, &cambios)),
        dudas,
        fin,
    })
}

type Cambio = (Range<usize>, Vec<u8>);

fn quitar_comentarios(contenido: &[u8], entre: Range<usize>, cambios: &mut Vec<Cambio>) {
    cambios.extend(comentarios(contenido, entre).map(|donde| (donde, Vec::new())));
}

fn con_cambios(contenido: &[u8], cambios: &[Cambio]) -> Vec<u8> {
    let mut nuevo = Vec::with_capacity(contenido.len());
    let mut copiado = 0;
    for (donde, en_su_lugar) in cambios {
        nuevo.extend_from_slice(&contenido[copiado..donde.start]);
        nuevo.extend_from_slice(en_su_lugar);
        copiado = donde.end;
    }
    nuevo.extend_from_slice(&contenido[copiado..]);
    nuevo
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn quita_los_comentarios_y_nada_mas() {
        let casos: [(&[u8], Option<&[u8]>); 14] = [
            (b"q % SECRETO\nQ", Some(b"q \nQ")),
            (b"q%SECRETO\r\nQ % S", Some(b"q\r\nQ ")),
            (b"%S\r%S\n%%S%S", Some(b"\r\n")),
            (b"(a)%S(\nTj", Some(b"(a)\nTj")),
            (b"[(a)% S ]\n-9]TJ", Some(b"[(a)\n-9]TJ")),
            (b"/Im% S\nDo", Some(b"/Im\nDo")),
            (b"/Span <</A 1% S >>\n>>BDC", Some(b"/Span <</A 1\n>>BDC")),
            (
                b"BI /W 1 % S\n/H 1 /BPC 8 /CS /G ID % EI % S\n Q",
                Some(b"BI /W 1 \n/H 1 /BPC 8 /CS /G ID % EI \n Q"),
            ),
            // Lo que sobra en la imagen y un comentario en su descripción.
            (
                b"BI /W 1 % S\n/H 1 /BPC 8 /CS /G ID xS\nEI",
                Some(b"BI /W 1 \n/H 1 /BPC 8 /CS /G ID x\nEI"),
            ),
            (b"(10 % \\) % (%) ) Tj", None),
            (b"<41 % 42> Tj", None),
            (b"BI /W 4 /H 1 /BPC 8 /CS /G ID % %x\nEI Q", None),
            (b"BI /CS /Cs1 ID % %\nEI Q", None),
            (b"q Q", None),
        ];
        for (contenido, esperado) in casos {
            let hecho = limpio(contenido, |_| Some(None)).unwrap();
            let escrito = String::from_utf8_lossy(contenido);
            assert_eq!(hecho.nuevo.as_deref(), esperado, "{escrito}");
            assert!(!hecho.dudas, "{escrito}");
        }
    }

    #[test]
    fn solo_se_mira_lo_que_puede_traer_algo() {
        for contenido in [
            &b"q % S"[..],
            b"% S\nQ",
            b"BI",
            b"q BI/W 1",
            b"\nID x EI",
            b"(100%",
        ] {
            assert!(por_limpiar(contenido));
        }
        for contenido in [
            &b""[..],
            b"q Q",
            b"/MIDI Do",
            b"(BIEN) Tj (IDEA) Tj EI",
            b"BID",
        ] {
            assert!(!por_limpiar(contenido));
        }
    }

    #[test]
    fn dice_como_acaba() {
        let fin = |contenido: &[u8]| limpio(contenido, |_| Some(None)).map(|limpio| limpio.fin);
        assert_eq!(fin(b"q % S\n"), Some(Fin::Cerrado));
        assert_eq!(fin(b"q % S"), Some(Fin::EnComentario));
        for partido in [
            &b"(a % S"[..],
            b"<41 % S",
            b"BI /W 1 % S\n",
            b"BI /W 1 ID % S",
        ] {
            assert_eq!(fin(partido), None);
        }
    }

    #[test]
    fn muchas_imagenes_sin_final_no_cuestan_cada_una_el_contenido_entero() {
        let contenido = b"BI /F /RL /W 1 /H 1 ID \x01xx EI\n".repeat(20_000);
        let inicio = std::time::Instant::now();
        assert!(limpio(&contenido, |_| Some(None)).is_none());
        assert!(inicio.elapsed().as_secs() < 5);
    }

    #[test]
    fn un_ei_suelto_delata_a_la_imagen_que_se_cerro_antes() {
        let mirar = |contenido: &[u8]| limpio(contenido, |_| Some(None)).map(|limpio| limpio.dudas);
        let falsa = b"BI /CS /Cs1 ID x EI BI /W 1 /H 1 /IM true ID x EI Q y\nEI Q";
        assert_eq!(mirar(falsa), None);
        assert_eq!(
            mirar(b"BI /CS /Cs1 ID x EI Q (EI) Tj [/EI] TJ"),
            Some(false)
        );
    }
}
