use crate::errores::{NO_ES_IMAGEN, Resultado};
use crate::lectura::par;

const INICIO: u8 = 0xD8;
const FIN: u8 = 0xD9;
pub const BARRIDO: u8 = 0xDA;
const APP0: u8 = 0xE0;
pub const APP1: u8 = 0xE1;
pub const APP2: u8 = 0xE2;
pub const APP14: u8 = 0xEE;
pub const FIRMA_DE_PERFIL: &[u8] = b"ICC_PROFILE\0";
pub const FIRMA_DE_ADOBE: &[u8] = b"Adobe";

// Firma, versión, unidades y densidad; lo que sigue es la miniatura.
const JFIF_SIN_MINIATURA: usize = 12;
// Firma, versión, dos banderas y cómo se guardaron los colores.
const LARGO_DE_ADOBE: usize = 12;

pub struct Segmento<'a> {
    pub codigo: u8,
    pub datos: &'a [u8],
    /// La imagen comprimida que sigue a un barrido; en los demás, nada.
    comprimido: &'a [u8],
}

pub struct Jpg<'a> {
    pub segmentos: Vec<Segmento<'a>>,
    /// Si trae su marca de final; sin ella los visores lo muestran igual.
    pub termina: bool,
}

/// Los segmentos hasta el fin de la imagen, según el largo que declara cada uno. Lo que venga
/// después del fin (otra foto, un video) no se toma. `None` si algo no cuadra.
pub fn leer(jpg: &[u8]) -> Option<Jpg<'_>> {
    let mut resto = jpg.strip_prefix(&[0xFF, INICIO])?;
    let mut segmentos = Vec::new();
    let mut hay_imagen = false;
    loop {
        let (codigo, cola) = marca(resto)?;
        match codigo {
            FIN if hay_imagen => return Some(Jpg::nuevo(segmentos, true)),
            0x00 | INICIO | FIN => return None,
            // No traen largo, y fuera de la imagen comprimida no dicen nada.
            0x01 | 0xD0..=0xD7 => {
                resto = cola;
                continue;
            }
            _ => {}
        }
        let largo = usize::from(u16::from_be_bytes(*cola.first_chunk()?));
        let datos = cola.get(2..largo)?;
        resto = &cola[largo..];
        let mut comprimido: &[u8] = &[];
        if codigo == BARRIDO {
            hay_imagen = true;
            (comprimido, resto) = resto.split_at(fin_de_comprimido(resto));
        }
        segmentos.push(Segmento {
            codigo,
            datos,
            comprimido,
        });
        if codigo == BARRIDO && resto.is_empty() {
            return Some(Jpg::nuevo(segmentos, false));
        }
    }
}

impl<'a> Jpg<'a> {
    fn nuevo(segmentos: Vec<Segmento<'a>>, termina: bool) -> Self {
        Self { segmentos, termina }
    }
}

/// El código de la marca con la que empieza `datos`; antes puede haber relleno de `FF`.
fn marca(datos: &[u8]) -> Option<(u8, &[u8])> {
    let datos = datos.strip_prefix(&[0xFF])?;
    let relleno = datos.iter().position(|&byte| byte != 0xFF)?;
    Some((datos[relleno], &datos[relleno + 1..]))
}

/// Dentro de la imagen comprimida, un `FF` solo va antes de `00`, de un reinicio o de más relleno;
/// si no, abre la marca que la cierra.
fn fin_de_comprimido(datos: &[u8]) -> usize {
    let es_marca = |a, b| (a == 0xFF) & (b != 0x00) & (b != 0xFF) & !(0xD0..=0xD7).contains(&b);
    par(datos, 0, es_marca).unwrap_or(datos.len())
}

/// El mismo JPG, sin recomprimir, con solo lo que hace falta para verlo.
pub fn jpg_sin_datos(jpg: &[u8]) -> Resultado<Vec<u8>> {
    let leido = leer(jpg).ok_or(NO_ES_IMAGEN)?;
    // Si creciera al ir llenándose, cada foto ocuparía el doble.
    let mut limpio = Vec::with_capacity(jpg.len());
    limpio.extend([0xFF, INICIO]);
    for segmento in &leido.segmentos {
        let Some(datos) = lo_que_se_ve(segmento.codigo, segmento.datos) else {
            continue;
        };
        let largo = u16::try_from(datos.len() + 2).map_err(|_| NO_ES_IMAGEN)?;
        limpio.extend([0xFF, segmento.codigo]);
        limpio.extend(largo.to_be_bytes());
        limpio.extend(datos);
        limpio.extend_from_slice(segmento.comprimido);
    }
    if leido.termina {
        limpio.extend([0xFF, FIN]);
    }
    Ok(limpio)
}

/// Lista de lo que se queda: cualquier otro segmento puede traer datos de la persona.
fn lo_que_se_ve(codigo: u8, datos: &[u8]) -> Option<Vec<u8>> {
    match codigo {
        // Marcos, tablas, barridos y medidas.
        0xC0..=0xCF | 0xDA..=0xDF => Some(datos.to_vec()),
        APP0 if datos.starts_with(b"JFIF\0") => {
            let mut encabezado = primeros(datos, JFIF_SIN_MINIATURA);
            if encabezado.len() == JFIF_SIN_MINIATURA {
                encabezado.extend([0, 0]);
            }
            Some(encabezado)
        }
        APP2 if datos.starts_with(FIRMA_DE_PERFIL) => Some(datos.to_vec()),
        APP14 if datos.starts_with(FIRMA_DE_ADOBE) => Some(primeros(datos, LARGO_DE_ADOBE)),
        _ => None,
    }
}

fn primeros(datos: &[u8], cuantos: usize) -> Vec<u8> {
    datos.iter().take(cuantos).copied().collect()
}
