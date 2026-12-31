use crate::incrustadas::{Certeza, Imagen};
use crate::lectura::par;
use crate::limpieza::FlujoLimpio;
use crate::palabras::{Fin, Trozos, comentarios, en_blanco, es_operador, es_regular, sin_escapes};
use crate::tabla::{Hechura, Papel, cabe_en_el_contenido, papeles_en_el_contenido};
use crate::visores::{COLORES, ESTADOS, FORMAS, LETRAS, PROPIEDADES, SOMBRAS, TRAMAS};
use lopdf::Stream;
use std::ops::Range;

/// La mayoría no trae nada y se sabe sin separar sus palabras.
pub fn por_limpiar(contenido: &[u8]) -> bool {
    let abre = |a, b| (a == b'<') & (b == b'<');
    let sin_diccionarios = par(contenido, 0, abre).is_none();
    if sin_diccionarios && !contenido.contains(&b'%') && !puede_traer_imagenes(contenido) {
        return false;
    }
    let mut visto = 0;
    let mut escrito = Escrito::default();
    let mut trozos = Trozos::de(contenido);
    let trae_algo = trozos.by_ref().any(|trozo| {
        let entre = &contenido[visto..trozo.start];
        visto = trozo.end;
        entre.contains(&b'%')
            || matches!(&contenido[trozo.clone()], b"BI" | b"ID")
            || escrito.ver(contenido, &trozo).is_some()
    });
    trae_algo
        || escrito.desde().is_some()
        || contenido[visto..].contains(&b'%')
        || trozos.fin() != Fin::Cerrado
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

/// `None` si el contenido acaba a medias o si `con` no entiende alguna.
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

pub struct Limpio {
    /// Falta si no hubo nada que cambiarle.
    pub nuevo: Option<Vec<u8>>,
    pub dudas: bool,
    pub fin: Fin,
}

/// Los diccionarios abiertos de una marca o de la descripción de una imagen.
#[derive(Default)]
struct Escrito {
    abiertos: Vec<Abierto>,
}

struct Abierto {
    papel: Papel,
    desde: usize,
    clave: Option<Range<usize>>,
    /// Las listas y los diccionarios sin cerrar en el valor que se está leyendo, y cuánto lleva cada uno.
    dentro: Vec<(&'static [u8], usize)>,
    hechura: Hechura,
    /// Si el valor está mal escrito: cada visor sigue a su modo y puede tragarse lo que va después.
    enredado: bool,
    /// Las claves que se quedan. Son pocas: solo las de la tabla.
    salen: Vec<(Vec<u8>, Range<usize>)>,
}

impl Abierto {
    fn nuevo(papel: Papel, desde: usize) -> Self {
        Self {
            papel,
            desde,
            clave: None,
            dentro: Vec::new(),
            hechura: Hechura::default(),
            enredado: false,
            salen: Vec::new(),
        }
    }

    fn cierra(&self, palabra: &[u8]) -> bool {
        self.dentro.is_empty()
            && palabra
                == match self.papel {
                    Papel::Imagen => &b"ID"[..],
                    _ => b">>",
                }
    }

    fn anotar(&mut self, palabra: &[u8]) {
        let cierra = match palabra {
            b">>" => Some(&b"<<"[..]),
            b"]" => Some(&b"["[..]),
            _ => None,
        };
        if let Some(abre) = cierra {
            let abierto = self.dentro.pop();
            self.enredado |= abierto
                .is_none_or(|(suyo, lleva)| suyo != abre || (suyo == b"<<" && lleva % 2 == 1));
            return;
        }
        if let Some((abre, lleva)) = self.dentro.last_mut() {
            let va_una_clave = *abre == b"<<" && *lleva % 2 == 0;
            self.enredado |= va_una_clave && !palabra.starts_with(b"/");
            *lleva += 1;
        }
        let hechura = &mut self.hechura;
        let es_numero = |byte| b"+-.0123456789".contains(byte);
        match palabra {
            b"<<" => {
                hechura.diccionarios = true;
                self.dentro.push((b"<<", 0));
            }
            b"[" => {
                hechura.en_lista |= self.dentro.is_empty();
                self.dentro.push((b"[", 0));
            }
            b"true" | b"false" => hechura.logicos = true,
            // Un nulo vale en cualquier lugar.
            b"null" => {}
            [b'(', ..] => hechura.textos = true,
            [b'<', cifras @ .., _] => {
                hechura.textos = true;
                let es_cifra = |byte: &u8| byte.is_ascii_hexdigit() || en_blanco(&[*byte]);
                self.enredado |= !cifras.iter().all(es_cifra);
            }
            [b'/', ..] => hechura.nombres = true,
            _ if palabra.iter().all(es_numero) => hechura.numeros = true,
            _ => {
                hechura.palabras = true;
                self.enredado = true;
            }
        }
    }
}

/// Una parte que no sale.
struct Sobra {
    donde: Range<usize>,
    /// Si algún visor podría haberla leído.
    dudas: bool,
}

impl Escrito {
    fn ver(&mut self, contenido: &[u8], trozo: &Range<usize>) -> Option<Sobra> {
        let palabra = &contenido[trozo.clone()];
        let Some(abierto) = self.abiertos.last_mut() else {
            let papel = match palabra {
                b"<<" => Papel::Marca,
                b"BI" => Papel::Imagen,
                _ => return None,
            };
            self.abiertos.push(Abierto::nuevo(papel, trozo.start));
            return None;
        };
        if abierto.cierra(palabra) {
            let sin_valor = self.abiertos.pop().and_then(|abierto| abierto.clave);
            // El que lo tenía de valor sigue en su clave.
            let fuera = self.valor_visto(contenido, trozo.end);
            // A la que no tiene valor, hayro le da lo que la cierra.
            return match (fuera, sin_valor) {
                (Some(fuera), Some(_)) => Some(Sobra {
                    dudas: true,
                    ..fuera
                }),
                (None, Some(donde)) => Some(Sobra { donde, dudas: true }),
                (fuera, None) => fuera,
            };
        }
        let Some(clave) = &abierto.clave else {
            if palabra.starts_with(b"/") {
                abierto.clave = Some(trozo.clone());
                return None;
            }
            if matches!(palabra, b"<<" | b"[") {
                // Sale entero, para que lo que lo cierra no cierre otra cosa.
                abierto.clave = Some(trozo.clone());
                abierto.anotar(palabra);
                return None;
            }
            return Some(Sobra {
                donde: trozo.clone(),
                // Aquí iba una clave: cada visor sigue a su modo.
                dudas: true,
            });
        };
        let nombre = sin_escapes(&contenido[clave.start + 1..clave.end]);
        let papeles = papeles_en_el_contenido(abierto.papel, &nombre).unwrap_or(&[]);
        if palabra == b"<<" && papeles.contains(&Papel::Parametros) {
            abierto.hechura.diccionarios = true;
            let nuevo = Abierto::nuevo(Papel::Parametros, trozo.start);
            self.abiertos.push(nuevo);
            return None;
        }
        abierto.anotar(palabra);
        self.valor_visto(contenido, trozo.end)
    }

    /// Si con lo que se vio acaba el valor de la clave abierta, lo que no sale de ella.
    fn valor_visto(&mut self, contenido: &[u8], hasta: usize) -> Option<Sobra> {
        let abierto = self.abiertos.last_mut()?;
        if !abierto.dentro.is_empty() {
            return None;
        }
        let clave = abierto.clave.take()?;
        let nombre = sin_escapes(&contenido[clave.start + 1..clave.end]);
        let hechura = std::mem::take(&mut abierto.hechura);
        let enredado = std::mem::take(&mut abierto.enredado);
        let cabe = cabe_en_el_contenido(abierto.papel, &nombre, hechura);
        let donde = clave.start..hasta;
        if enredado || cabe != Some(true) {
            let sin_clave = contenido[clave.start] != b'/';
            return Some(Sobra {
                donde,
                dudas: cabe.is_some() || sin_clave || enredado,
            });
        }
        // De las repetidas vale la última.
        let repetida = abierto.salen.iter_mut().find(|(suya, _)| **suya == *nombre);
        if let Some((_, antes)) = repetida {
            return Some(Sobra {
                donde: std::mem::replace(antes, donde),
                dudas: true,
            });
        }
        abierto.salen.push((nombre.to_vec(), donde));
        None
    }

    fn desde(&self) -> Option<usize> {
        Some(self.abiertos.first()?.desde)
    }
}

/// Dónde empieza el diccionario que se queda sin cerrar: en una hoja, sigue en el contenido que va después.
/// `None` si no hay o si además algo no se entiende.
pub fn queda_abierto(contenido: &[u8]) -> Option<usize> {
    let mut escrito = Escrito::default();
    let mut trozos = Trozos::de(contenido);
    for trozo in trozos.by_ref() {
        escrito.ver(contenido, &trozo);
    }
    escrito.desde().filter(|_| trozos.fin() == Fin::Cerrado)
}

/// Ningún visor muestra los comentarios. `None` si no se sabe qué es imagen y qué no.
pub fn limpio(
    contenido: &[u8],
    mut limpiar: impl FnMut(&Stream) -> Option<Option<FlujoLimpio>>,
) -> Option<Limpio> {
    let mut cambios = Vec::new();
    let mut dudas = false;
    let mut abierta = None;
    let mut visto = 0;
    let mut escrito = Escrito::default();
    let mut trozos = Trozos::de(contenido);
    while let Some(trozo) = trozos.next() {
        quitar_comentarios(contenido, visto..trozo.start, &mut cambios);
        visto = trozo.end;
        if let Some(sobra) = escrito.ver(contenido, &trozo) {
            dudas |= sobra.dudas;
            let hasta = |lugar| cambios.partition_point(|(donde, _)| donde.start < lugar);
            let dentro = hasta(sobra.donde.start)..hasta(sobra.donde.end);
            // Un espacio, para que lo de antes y lo de después no se junten.
            cambios.splice(dentro, [(sobra.donde, b" ".to_vec())]);
        }
        match &contenido[trozo.clone()] {
            b"BI" => {
                // Dentro de otro diccionario no se sabe qué es imagen y qué no.
                let sola = abierta.is_none() && escrito.desde() == Some(trozo.start);
                sola.then_some(())?;
                abierta = Some(trozo.start);
            }
            b"ID" => {
                let inicio = abierta.take()?;
                let cierre = trozos.cierre.take()?;
                visto = cierre.sigue;
                (cierre.certeza != Certeza::Ninguna).then_some(())?;
                let datos = &contenido[cierre.datos.clone()];
                let imagen = trozos.imagen.take();
                let desde = inicio + b"BI".len();
                let suyos: Vec<Cambio> = cambios
                    .iter()
                    .filter(|(donde, _)| donde.start >= desde)
                    .map(|(donde, nuevo)| (donde.start - desde..donde.end - desde, nuevo.clone()))
                    .collect();
                // Quien toma como dato el segundo byte de un salto verá distinta la que se escriba.
                let con_otro_dato = cierre.datos.start - trozo.end > 1
                    && imagen.as_ref().is_some_and(Imagen::empieza_justo);
                // Si se escribe de nuevo, que sea ya sin lo que no sale.
                let imagen = match imagen {
                    Some(_) if !suyos.is_empty() => {
                        Imagen::leer(&con_cambios(&contenido[desde..trozo.start], &suyos))
                    }
                    imagen => imagen,
                };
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
    // Uno partido entre dos contenidos: no se sabe qué trae.
    (fin != Fin::AMedias && escrito.desde().is_none()).then_some(())?;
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
            (
                b"/Span <</MCID 1% S >>\n>>BDC",
                Some(b"/Span <</MCID 1\n>>BDC"),
            ),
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
    fn de_lo_escrito_en_el_contenido_solo_queda_lo_que_esta_en_la_tabla() {
        type Caso = (&'static [u8], Option<&'static [u8]>, bool);
        let casos: [Caso; 43] = [
            (b"/P <</MCID ] /T (S)>> BDC", Some(b"/P <<   >> BDC"), true),
            (b"/P <</MCID [null >> >> BDC", Some(b"/P <<  >> BDC"), true),
            (b"/P <</ActualText <zz>>> BDC", Some(b"/P << >> BDC"), true),
            // Mal escrito: hayro se traga lo que sigue, y ya limpio se vería.
            (b"/P <</T <Q>>> BDC", Some(b"/P << >> BDC"), true),
            (b"/P <</T ]>> BDC", Some(b"/P << >> BDC"), true),
            (b"/P <</T Q>> BDC", Some(b"/P << >> BDC"), true),
            (b"/P <</T [Q]>> BDC", Some(b"/P << >> BDC"), true),
            (b"/P <</T <</A>> >> BDC", Some(b"/P <<  >> BDC"), true),
            (b"/P <</T <<1 2>> >> BDC", Some(b"/P <<  >> BDC"), true),
            (
                b"BI /DP <</K>> /W 1 ID x\nEI",
                Some(b"BI /DP << >> /W 1 ID x\nEI"),
                true,
            ),
            (
                b"/P <</T [<</A [<53 4>] /B null>> true]>> BDC",
                Some(b"/P << >> BDC"),
                false,
            ),
            (
                b"/P <</MCID 0 <</A <<>>>> /T (S)>> BDC",
                Some(b"/P <</MCID 0    >> BDC".as_slice()),
                true,
            ),
            (
                b"/P <<[/A [(S)]] /MCID 0>> DP",
                Some(b"/P <<  /MCID 0>> DP"),
                true,
            ),
            (
                b"/P <</ActualText (S) /MCID 1 /Actual#54ext (a)>> BDC",
                Some(b"/P <<  /MCID 1 /Actual#54ext (a)>> BDC"),
                true,
            ),
            (
                b"/P <</MCID 1 /T (S) % S\n/MCID 2 /T (S) /MCID 3>> BDC",
                Some(b"/P <<    \n    /MCID 3>> BDC"),
                true,
            ),
            (
                b"BI /DP <</K 1 /S /S>> /W 1 /DP <</K 0>> ID x\nEI",
                Some(b"BI   /W 1 /DP <</K 0>> ID x\nEI"),
                true,
            ),
            (
                b"BI /W 1 /H 1 /BPC 8 /CS /G /F /Fl /DP << /T /S /Predictor 1 >> ID x\nEI",
                Some(b"BI /W 1 /H 1 /BPC 8 /CS /G /F /Fl /DP <<   /Predictor 1 >> ID x\nEI"),
                false,
            ),
            (
                b"BI /F [/AHx /Fl] /DP [null << /T [<</S 1>>] /K -1 /BlackIs1 true >>] ID x\nEI",
                Some(b"BI /F [/AHx /Fl] /DP [null <<   /K -1 /BlackIs1 true >>] ID x\nEI"),
                false,
            ),
            (
                b"BI /W 1 /DP << /K /S >> ID x\nEI",
                Some(b"BI /W 1 /DP <<   >> ID x\nEI"),
                true,
            ),
            (
                b"BI /W 1 /D [/S] ID x\nEI",
                Some(b"BI /W 1   ID x\nEI"),
                true,
            ),
            (
                b"BI /W 1 /IM (S) ID x\nEI",
                Some(b"BI /W 1   ID x\nEI"),
                true,
            ),
            (
                b"BI /IM true /I false /CS /Cs1 /Intent /P ID x\nEI",
                None,
                false,
            ),
            (b"/P <</MCID 0>>BDC", None, false),
            (b"/P <</MCID 0/ActualText(a)>>BDC", None, false),
            (b"/P <</ActualText <61> /MCID 0>> DP", None, false),
            (b"/P <<>>BDC", None, false),
            (
                b"/P <</T(S)/MCID 0>>BDC",
                Some(b"/P << /MCID 0>>BDC"),
                false,
            ),
            (
                b"/P <</MCID 0 /T <53>>>BDC",
                Some(b"/P <</MCID 0  >>BDC"),
                false,
            ),
            (
                b"/P <</MCI#44 0/#54 /S>>DP",
                Some(b"/P <</MCI#44 0 >>DP"),
                false,
            ),
            (
                b"/P <</A[/S(S)[<</MCID(S)>>]]/MCID 0>>BDC",
                Some(b"/P << /MCID 0>>BDC"),
                false,
            ),
            (b"/P <</A% S\n/S% S\n>>BDC", Some(b"/P << \n>>BDC"), false),
            (b"/P <</T>>BDC", Some(b"/P << >>BDC"), true),
            // Con otra forma no sale, y algún visor la podía leer.
            (b"/P <</MCID(S)>>BDC", Some(b"/P << >>BDC"), true),
            (b"/P <</MCID<53>>>BDC", Some(b"/P << >>BDC"), true),
            (b"/P <</MCID<</S 1>>>>BDC", Some(b"/P << >>BDC"), true),
            (b"/P <</ActualText/S>>BDC", Some(b"/P << >>BDC"), true),
            (b"/P <<(S)/MCID 0>>BDC", Some(b"/P << /MCID 0>>BDC"), true),
            (b"q (<</T(S)>>) Tj <3C3C> Tj Q", None, false),
            (
                b"BI /T (S) /W 1 /H 1 /BPC 8 /CS /G ID x\nEI",
                Some(b"BI   /W 1 /H 1 /BPC 8 /CS /G ID x\nEI"),
                false,
            ),
            (
                b"BI /W 1 /H 1 /BPC 8 /CS [/I /RGB 0 (abc)] /D [0 1] /L 1 ID x\nEI",
                None,
                false,
            ),
            (
                b"BI /W 1 /H 1 /BPC 8 /CS /G /Decode [(S)] ID x\nEI",
                Some(b"BI /W 1 /H 1 /BPC 8 /CS /G   ID x\nEI"),
                true,
            ),
            (
                b"BI /W 1 /H 1 /BPC 8 /CS /G /DP <</S(S)>> ID x\nEI",
                Some(b"BI /W 1 /H 1 /BPC 8 /CS /G /DP << >> ID x\nEI"),
                false,
            ),
            (b"q", None, false),
        ];
        for (contenido, esperado, dudas) in casos {
            let escrito = String::from_utf8_lossy(contenido);
            let hecho = limpio(contenido, |_| Some(None)).unwrap();
            let nuevo = hecho.nuevo.as_deref().map(String::from_utf8_lossy);
            assert_eq!(nuevo, esperado.map(String::from_utf8_lossy), "{escrito}");
            assert_eq!(hecho.dudas, dudas, "{escrito}");
            if esperado.is_some() {
                assert!(por_limpiar(contenido), "{escrito}");
            }
        }
        for enredado in [
            &b"/P << BI ID x\nEI >> BDC"[..],
            b"/P << /T BI ID x\nEI >> BDC",
            b"/P << /T BI >> BDC /W 1 ID x\nEI",
            b"/P << BI /W 1 >> ID x\nEI",
            b"1 0 0 rg << BI /W 4 /H 1 /BPC 8 /CS /G ID abcd\nEI",
            b"BI /W 1 /DP << ID x\nEI",
            b"BI /W 1 /DP << /K ID x\nEI",
            b"BI /W 1 /D [ ID x\nEI",
            b"BI /W 1 /DP [<< ID x\nEI",
        ] {
            let escrito = String::from_utf8_lossy(enredado);
            assert!(por_limpiar(enredado), "{escrito}");
            assert!(limpio(enredado, |_| Some(None)).is_none(), "{escrito}");
        }
        for partido in [&b"/P <</MCID 0"[..], b"/P <</T (S)", b"/P <</A [(S)"] {
            assert!(por_limpiar(partido));
            assert!(limpio(partido, |_| Some(None)).is_none());
        }
    }

    #[test]
    fn nada_de_lo_enredado_detiene_la_limpieza() {
        const PIEZAS: [&str; 24] = [
            "<<",
            ">>",
            "[",
            "]",
            "/MCID 1",
            "/MCID",
            "/T",
            "/ActualText (a)",
            "(S)",
            "<53>",
            "null",
            "true",
            "1",
            "/DP",
            "/DP <</K 1>>",
            "/W 1",
            "BDC",
            "BI",
            "ID",
            "ID x\nEI",
            "EI",
            "% S\n",
            "q",
            "Q",
        ];
        let mut azar = 7_u64;
        let mut limpios = 0;
        for _ in 0..60_000 {
            let mut contenido = Vec::new();
            for _ in 0..12 {
                azar = azar * 48_271 % 2_147_483_647;
                let cual = usize::try_from(azar).unwrap() % PIEZAS.len();
                contenido.extend_from_slice(PIEZAS[cual].as_bytes());
                contenido.push(b' ');
            }
            let escrito = String::from_utf8_lossy(&contenido);
            let _ = queda_abierto(&contenido);
            let hecho = limpio(&contenido, |_| Some(None));
            let Some(nuevo) = hecho.and_then(|hecho| hecho.nuevo) else {
                continue;
            };
            assert!(por_limpiar(&contenido), "{escrito}");
            // Ya limpio, no queda nada que quitar.
            let otra = limpio(&nuevo, |_| Some(None)).and_then(|otra| otra.nuevo);
            let otra = otra.as_deref().map(String::from_utf8_lossy);
            assert_eq!(otra, None, "{escrito}\n{}", String::from_utf8_lossy(&nuevo));
            limpios += 1;
        }
        assert!(limpios > 1_000, "{limpios}");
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
