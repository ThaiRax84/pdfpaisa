use crate::incrustadas::{Cierre, cierre};
use std::ops::Range;

const ESPACIOS: &[u8] = b"\0\t\n\x0c\r ";
const DELIMITADORES: &[u8] = b"()<>[]{}/%";
// Cuántas veces lo que mide un contenido se puede leer buscando dónde acaban sus imágenes.
const VUELTAS: usize = 16;

/// Los trozos de un contenido o de un objeto: palabras, nombres con su `/`, textos enteros y los
/// `<<`, `>>`, `[` y `]`. Se salta los comentarios y las imágenes incrustadas.
pub struct Trozos<'a> {
    datos: &'a [u8],
    lugar: usize,
    /// Dónde empezó la descripción de la imagen incrustada.
    imagen: Option<usize>,
    /// Dónde acaba la última que se vio.
    pub cierre: Option<Cierre>,
    por_mirar: usize,
    /// Si acaba a medio texto o a media imagen.
    pub a_medias: bool,
}

impl<'a> Trozos<'a> {
    pub fn de(datos: &'a [u8]) -> Self {
        Self {
            datos,
            lugar: 0,
            imagen: None,
            cierre: None,
            por_mirar: datos.len().saturating_mul(VUELTAS),
            a_medias: false,
        }
    }

    fn cortar(&mut self) -> Option<Range<usize>> {
        self.a_medias = true;
        self.lugar = self.datos.len();
        None
    }
}

impl Iterator for Trozos<'_> {
    type Item = Range<usize>;

    fn next(&mut self) -> Option<Range<usize>> {
        loop {
            let inicio = self.lugar;
            let resto = &self.datos[inicio..];
            let (&byte, cola) = resto.split_first()?;
            let (es_trozo, sigue) = match byte {
                b'%' => (false, desde_el(cola, |byte| matches!(byte, b'\n' | b'\r'))),
                b'(' => match tras_texto(cola) {
                    Some(sigue) => (true, sigue),
                    None => return self.cortar(),
                },
                b'<' | b'>' if cola.first() == Some(&byte) => (true, &cola[1..]),
                b'<' => {
                    let fin = desde_el(cola, |byte| byte == b'>');
                    (true, fin.strip_prefix(b">").unwrap_or(fin))
                }
                b'[' | b']' => (true, cola),
                b'/' => (true, desde_el(cola, |byte| !es_regular(byte))),
                _ if es_regular(byte) => (true, desde_el(cola, |byte| !es_regular(byte))),
                _ => (false, cola),
            };
            self.lugar = self.datos.len() - sigue.len();
            if !es_trozo {
                continue;
            }
            match &self.datos[inicio..self.lugar] {
                b"BI" => self.imagen = Some(self.lugar),
                b"ID" => {
                    let descripcion = self.imagen.take().map(|desde| &self.datos[desde..inicio]);
                    self.cierre = cierre(descripcion, self.datos, self.lugar, &mut self.por_mirar);
                    let Some(cierre) = &self.cierre else {
                        return self.cortar();
                    };
                    self.lugar = cierre.sigue;
                }
                _ => {}
            }
            return Some(inicio..self.datos.len() - sigue.len());
        }
    }
}

/// Lo que puede ir en una palabra o un nombre.
pub fn es_regular(byte: u8) -> bool {
    !ESPACIOS.contains(&byte) && !DELIMITADORES.contains(&byte)
}

pub fn en_blanco(datos: &[u8]) -> bool {
    datos.iter().all(|byte| ESPACIOS.contains(byte))
}

/// Un nombre con sus `#XX` ya cambiados por el byte que dicen.
pub fn sin_escapes(escrito: &[u8]) -> Vec<u8> {
    let mut partes = escrito.split(|&byte| byte == b'#');
    let mut claro = partes.next().unwrap_or_default().to_vec();
    for parte in partes {
        let codigo = parte
            .get(..2)
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match codigo {
            Some(byte) => {
                claro.push(byte);
                claro.extend_from_slice(&parte[2..]);
            }
            None => {
                claro.push(b'#');
                claro.extend_from_slice(parte);
            }
        }
    }
    claro
}

/// Si un trozo de un contenido es una operación y no algo que se le da.
pub fn es_operador(trozo: &[u8]) -> bool {
    let empieza =
        |&byte: &u8| es_regular(byte) && !matches!(byte, b'0'..=b'9' | b'+' | b'-' | b'.');
    trozo.first().is_some_and(empieza) && !matches!(trozo, b"true" | b"false" | b"null")
}

fn desde_el(datos: &[u8], es: impl Fn(u8) -> bool) -> &[u8] {
    let fin = datos.iter().position(|&byte| es(byte));
    &datos[fin.unwrap_or(datos.len())..]
}

/// Lo que sigue al paréntesis que cierra un texto; adentro puede haber pares y escapes.
fn tras_texto(datos: &[u8]) -> Option<&[u8]> {
    let mut abiertos = 1_usize;
    let mut bytes = datos.iter();
    while abiertos > 0 {
        match bytes.next()? {
            b'\\' => {
                bytes.next()?;
            }
            b'(' => abiertos += 1,
            b')' => abiertos -= 1,
            _ => {}
        }
    }
    Some(bytes.as_slice())
}
