use crate::incrustadas::{Cierre, Imagen, cierre};
use std::ops::Range;

const ESPACIOS: &[u8] = b"\0\t\n\x0c\r ";
// Se pregunta por cada byte de cada contenido.
const REGULARES: [bool; 256] = regulares();
// Cuántas veces lo que mide un contenido se puede leer buscando dónde acaban sus imágenes.
const VUELTAS: usize = 16;

/// Los trozos de un contenido o de un objeto: palabras, nombres con su `/`, textos enteros y los
/// `<<`, `>>`, `[` y `]`. Se salta los comentarios y las imágenes incrustadas.
pub struct Trozos<'a> {
    datos: &'a [u8],
    lugar: usize,
    /// Dónde empezó la descripción de la imagen incrustada.
    descripcion: Option<usize>,
    /// La última que se vio, si se entiende lo que dice de sí misma, y dónde acaba.
    pub imagen: Option<Imagen>,
    pub cierre: Option<Cierre>,
    por_mirar: usize,
    /// Si acaba a medio texto o a media imagen.
    pub a_medias: bool,
    /// Si acaba en un `<` sin su `>` o en un comentario sin su salto.
    sin_cerrar: Option<Fin>,
}

/// Cómo acaba un contenido, que en una hoja puede seguir en otro.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fin {
    Cerrado,
    /// Lo que siga en el mismo renglón también es comentario.
    EnComentario,
    /// A medio texto o a media imagen.
    AMedias,
}

impl<'a> Trozos<'a> {
    pub fn de(datos: &'a [u8]) -> Self {
        Self {
            datos,
            lugar: 0,
            descripcion: None,
            imagen: None,
            cierre: None,
            por_mirar: datos.len().saturating_mul(VUELTAS),
            a_medias: false,
            sin_cerrar: None,
        }
    }

    /// Cómo acabó, después del último trozo.
    pub fn fin(&self) -> Fin {
        if self.a_medias || self.descripcion.is_some() {
            return Fin::AMedias;
        }
        self.sin_cerrar.unwrap_or(Fin::Cerrado)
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
                b'%' => {
                    let sigue = desde_el(cola, es_salto);
                    if sigue.is_empty() {
                        self.sin_cerrar = Some(Fin::EnComentario);
                    }
                    (false, sigue)
                }
                b'(' => match tras_texto(cola) {
                    Some(sigue) => (true, sigue),
                    None => return self.cortar(),
                },
                b'<' | b'>' if cola.first() == Some(&byte) => (true, &cola[1..]),
                b'<' => {
                    let fin = desde_el(cola, |byte| byte == b'>');
                    if fin.is_empty() {
                        self.sin_cerrar = Some(Fin::AMedias);
                    }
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
                b"BI" => self.descripcion = Some(self.lugar),
                b"ID" => {
                    let descripcion = self.descripcion.take();
                    self.imagen =
                        descripcion.and_then(|desde| Imagen::leer(&self.datos[desde..inicio]));
                    let imagen = self.imagen.as_ref();
                    self.cierre = cierre(imagen, self.datos, self.lugar, &mut self.por_mirar);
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

/// Dónde están los comentarios de lo que hay entre dos trozos, sin el salto que los acaba.
pub fn comentarios(contenido: &[u8], entre: Range<usize>) -> impl Iterator<Item = Range<usize>> {
    let mut desde = entre.start;
    std::iter::from_fn(move || {
        let resto = &contenido[desde..entre.end];
        let inicio = desde + resto.iter().position(|&byte| byte == b'%')?;
        desde = entre.end - desde_el(&contenido[inicio..entre.end], es_salto).len();
        Some(inicio..desde)
    })
}

pub fn es_salto(byte: u8) -> bool {
    matches!(byte, b'\n' | b'\r')
}

/// Lo que puede ir en una palabra o un nombre.
pub fn es_regular(byte: u8) -> bool {
    REGULARES[usize::from(byte)]
}

const fn regulares() -> [bool; 256] {
    let ajenos = b"\0\t\n\x0c\r ()<>[]{}/%";
    let mut regulares = [true; 256];
    let mut i = 0;
    while i < ajenos.len() {
        regulares[ajenos[i] as usize] = false;
        i += 1;
    }
    regulares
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
