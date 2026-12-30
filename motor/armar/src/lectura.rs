use lopdf::{Dictionary, Document, Object, Stream, dictionary};
use std::borrow::Cow;
use std::io::Read;

const TOPE_DECODIFICADO: usize = 64 << 20;
const TOPE_DE_PADRES: usize = 256;

pub fn resolver<'a>(documento: &'a Document, valor: &'a Object) -> &'a Object {
    documento
        .dereference(valor)
        .map_or(&Object::Null, |(_, objeto)| objeto)
}

pub fn lista<'a>(documento: &'a Document, de: &'a Dictionary, clave: &[u8]) -> &'a [Object] {
    de.get(clave)
        .ok()
        .and_then(|valor| resolver(documento, valor).as_array().ok())
        .map_or(&[], Vec::as_slice)
}

pub fn diccionario(objeto: &Object) -> Option<&Dictionary> {
    match objeto {
        Object::Dictionary(diccionario) => Some(diccionario),
        Object::Stream(flujo) => Some(&flujo.dict),
        _ => None,
    }
}

pub fn hijo<'a>(
    documento: &'a Document,
    de: &'a Dictionary,
    clave: &[u8],
) -> Option<&'a Dictionary> {
    diccionario(resolver(documento, de.get(clave).ok()?))
}

pub fn nombre<'a>(documento: &'a Document, de: &'a Dictionary, clave: &[u8]) -> Option<&'a [u8]> {
    resolver(documento, de.get(clave).ok()?).as_name().ok()
}

pub fn numero(documento: &Document, valor: &Object) -> Option<f64> {
    resolver(documento, valor)
        .as_float_f64()
        .ok()
        .filter(|numero| numero.is_finite())
}

/// `[izquierda, abajo, derecha, arriba]`, solo si es un rectángulo con área.
pub fn caja(documento: &Document, valor: Option<&Object>) -> Option<[f64; 4]> {
    let lados = resolver(documento, valor?)
        .as_array()
        .ok()?
        .iter()
        .map(|lado| numero(documento, lado))
        .collect::<Option<Vec<f64>>>()?;
    let &[x1, y1, x2, y2] = lados.as_slice() else {
        return None;
    };
    con_area([x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)])
}

pub fn con_area(caja: [f64; 4]) -> Option<[f64; 4]> {
    (caja[2] > caja[0] && caja[3] > caja[1]).then_some(caja)
}

/// El valor de `clave` en `desde` o en el más cercano de sus padres que la tenga.
pub fn heredado<'a>(
    documento: &'a Document,
    desde: &'a Dictionary,
    clave: &[u8],
) -> Option<&'a Object> {
    let mut nodo = desde;
    for _ in 0..TOPE_DE_PADRES {
        if let Ok(valor) = nodo.get(clave) {
            return Some(valor);
        }
        nodo = resolver(documento, nodo.get(b"Parent").ok()?)
            .as_dict()
            .ok()?;
    }
    None
}

/// Visita los objetos y todo lo que traen escrito dentro, sin seguir referencias.
pub fn recorrer<'a>(
    objetos: impl IntoIterator<Item = &'a Object>,
    mut visitar: impl FnMut(&'a Object),
) {
    let mut pendientes: Vec<&Object> = objetos.into_iter().collect();
    while let Some(objeto) = pendientes.pop() {
        visitar(objeto);
        match objeto {
            Object::Array(partes) => pendientes.extend(partes),
            Object::Dictionary(de) => pendientes.extend(de.iter().map(|(_, valor)| valor)),
            Object::Stream(flujo) => pendientes.extend(flujo.dict.iter().map(|(_, valor)| valor)),
            _ => {}
        }
    }
}

pub fn filtros(documento: &Document, flujo: &Stream) -> Option<Vec<Vec<u8>>> {
    let Ok(filtro) = flujo.dict.get(b"Filter") else {
        return Some(Vec::new());
    };
    let partes = match resolver(documento, filtro) {
        Object::Array(partes) => partes.as_slice(),
        Object::Null => &[],
        uno => std::slice::from_ref(uno),
    };
    partes
        .iter()
        .map(|parte| {
            let filtro = resolver(documento, parte).as_name().ok()?;
            Some(filtro.to_vec())
        })
        .collect()
}

pub fn parametros(documento: &Document, flujo: &Stream) -> Object {
    let Ok(valor) = flujo.dict.get(b"DecodeParms") else {
        return Object::Null;
    };
    match resolver(documento, valor) {
        Object::Array(partes) => partes
            .iter()
            .map(|parte| resolver(documento, parte).clone())
            .collect::<Vec<_>>()
            .into(),
        uno => uno.clone(),
    }
}

/// El contenido después de aplicar solo los primeros `cuantos` filtros.
pub fn decodificar<'a>(
    documento: &Document,
    flujo: &'a Stream,
    cuantos: usize,
) -> Option<Cow<'a, [u8]>> {
    if cuantos == 0 {
        return Some(Cow::Borrowed(&flujo.content));
    }
    let primeros: Vec<Object> = filtros(documento, flujo)?
        .into_iter()
        .take(cuantos)
        .map(Object::Name)
        .collect();
    let envoltura = dictionary! {
        "Filter" => primeros,
        "DecodeParms" => parametros(documento, flujo),
    };
    Stream::new(envoltura, flujo.content.clone())
        .decompressed_content_with_limit(TOPE_DECODIFICADO)
        .ok()
        .map(Cow::Owned)
}

/// El contenido sin ningún filtro; `None` si no se puede leer. lopdf también contesta vacío
/// cuando no entendió los bytes: eso no es haberlo leído.
pub fn completo<'a>(documento: &Document, flujo: &'a Stream) -> Option<Cow<'a, [u8]>> {
    let filtros = filtros(documento, flujo)?;
    let leido = decodificar(documento, flujo, filtros.len())?;
    if leido.is_empty() && !flujo.content.is_empty() {
        for (cuantos, filtro) in filtros.iter().enumerate() {
            let antes = decodificar(documento, flujo, cuantos)?;
            if antes.is_empty() {
                break;
            }
            if decodificar(documento, flujo, cuantos + 1)?.is_empty() && !es_vacio(filtro, &antes) {
                return None;
            }
        }
    }
    Some(leido)
}

/// Si `datos` es como escribe ese filtro que no hay nada.
fn es_vacio(filtro: &[u8], datos: &[u8]) -> bool {
    match filtro {
        b"FlateDecode" | b"Fl" => {
            let mut lector = flate2::read::ZlibDecoder::new(datos);
            matches!(lector.read_to_end(&mut Vec::new()), Ok(0))
        }
        b"ASCII85Decode" | b"A85" => datos.trim_ascii_start().starts_with(b"~>"),
        b"ASCIIHexDecode" | b"AHx" => datos.trim_ascii_start().starts_with(b">"),
        // «Borrar la tabla» y «fin», o solo «fin», en códigos de nueve bits.
        b"LZWDecode" | b"LZW" => matches!(datos, [0x80, 0x40, ..] | [0x80, 0x80, ..]),
        b"RunLengthDecode" | b"RL" => datos.starts_with(&[128]),
        _ => false,
    }
}

pub fn contiene(datos: &[u8], buscado: &[u8]) -> bool {
    buscar(datos, buscado).is_some()
}

pub fn buscar(datos: &[u8], buscado: &[u8]) -> Option<usize> {
    let &[primero, segundo, ..] = buscado else {
        return None;
    };
    let mut desde = 0;
    while let Some(inicio) = par(datos, desde, |a, b| (a == primero) & (b == segundo)) {
        if datos[inicio..].starts_with(buscado) {
            return Some(inicio);
        }
        desde = inicio + 1;
    }
    None
}

/// Dónde está, a partir de `desde`, el primer par de bytes seguidos que cumple. Descarta bloques
/// enteros, de largo fijo y sin saltos, para que el compilador los revise de a varios bytes: hay
/// imágenes de cientos de MB.
pub fn par(datos: &[u8], desde: usize, cumple: impl Fn(u8, u8) -> bool) -> Option<usize> {
    const BLOQUE: usize = 64;
    let primeros = datos.get(desde..datos.len().checked_sub(1)?)?;
    let segundos = &datos[desde + 1..];
    let cumplen = |(&a, &b): (&u8, &u8)| cumple(a, b);
    let bloques = primeros.as_chunks::<BLOQUE>().0.iter();
    let sin_nada = bloques
        .zip(segundos.as_chunks::<BLOQUE>().0)
        .take_while(|(unos, otros)| {
            let pares = unos.iter().zip(otros.iter());
            !pares.fold(false, |hay, par| hay | cumplen(par))
        });
    let lejos = BLOQUE * sin_nada.count();
    let mut resto = primeros[lejos..].iter().zip(&segundos[lejos..]);
    Some(desde + lejos + resto.position(cumplen)?)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn encuentra_lo_buscado_en_cualquier_lugar_y_sin_pasarse() {
        for largo in [2, 5, 63, 64, 65, 66, 130, 200] {
            for lugar in 0..=largo - 2 {
                let mut datos = vec![b'E'; largo];
                datos[lugar + 1] = b'x';
                assert_eq!(buscar(&datos, b"Ex"), Some(lugar), "{largo} {lugar}");
                assert_eq!(buscar(&datos[..lugar + 1], b"Ex"), None);
                assert_eq!(buscar(&datos, b"xEE").is_some(), lugar + 4 <= largo);
            }
        }
        assert_eq!(buscar(b"", b"Ex"), None);
        assert_eq!(buscar(b"E", b"Ex"), None);
    }
}
