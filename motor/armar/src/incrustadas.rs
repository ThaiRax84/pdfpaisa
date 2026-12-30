use crate::limpieza::FlujoLimpio;
use crate::palabras::{Trozos, en_blanco};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Object, Stream};
use std::collections::BTreeSet;

// Cómo puede decir su filtro una imagen que va dentro del contenido.
const FILTROS: [&[u8]; 16] = [
    b"A85",
    b"AHx",
    b"ASCII85Decode",
    b"ASCIIHexDecode",
    b"CCF",
    b"CCITTFaxDecode",
    b"DCT",
    b"DCTDecode",
    b"Fl",
    b"FlateDecode",
    b"JBIG2Decode",
    b"JPXDecode",
    b"LZW",
    b"LZWDecode",
    b"RL",
    b"RunLengthDecode",
];
// Las claves que aquí se pueden abreviar y las que dicen cuánto miden los datos.
const FILTRO: [&[u8]; 2] = [b"F", b"Filter"];
const PARAMETROS: [&[u8]; 2] = [b"DP", b"DecodeParms"];
const LARGO: [&[u8]; 2] = [b"L", b"Length"];

/// Si un contenido que usa esos nombres puede traer una imagen comprimida.
pub fn puede_traer(nombres: &BTreeSet<Vec<u8>>) -> bool {
    FILTROS.iter().any(|&filtro| nombres.contains(filtro))
}

/// El contenido con cada imagen que trae dentro pasada por `limpiar`, como cualquier otra:
/// `Some(None)` si no cambió ninguna y `None` si alguna no se entiende.
pub fn limpias(
    contenido: &[u8],
    mut limpiar: impl FnMut(&Stream) -> Option<Option<FlujoLimpio>>,
) -> Option<Option<Vec<u8>>> {
    let mut limpio = Vec::new();
    let mut copiado = 0;
    let mut abierta = None;
    let mut trozos = Trozos::de(contenido);
    while let Some(trozo) = trozos.next() {
        match &contenido[trozo.clone()] {
            b"BI" => {
                abierta.is_none().then_some(())?;
                abierta = Some(trozo.start);
            }
            b"ID" => {
                let inicio = abierta.take()?;
                let datos = sin_bordes(&contenido[trozo.end..trozos.lugar()])?;
                let imagen = Imagen::leer(&contenido[inicio + 2..trozo.start], datos)?;
                if let Some(nueva) = imagen.limpia(&mut limpiar)? {
                    limpio.extend_from_slice(&contenido[copiado..inicio]);
                    limpio.extend(nueva);
                    copiado = trozos.lugar();
                }
            }
            _ => {}
        }
    }
    // Puede seguir en otro contenido de la misma hoja.
    (abierta.is_none() && !trozos.a_medias).then_some(())?;
    if copiado == 0 {
        return Some(None);
    }
    limpio.extend_from_slice(&contenido[copiado..]);
    Some(Some(limpio))
}

/// Lo que sigue a `ID` sin el espacio que lo separa ni el `EI` que lo cierra.
fn sin_bordes(datos: &[u8]) -> Option<&[u8]> {
    let datos = datos.strip_suffix(b"EI")?;
    let sin_renglon = datos.strip_prefix(b"\r\n");
    sin_renglon.or_else(|| datos.get(1..))
}

struct Imagen {
    /// Con su filtro y sus parámetros en las claves de siempre.
    flujo: Stream,
}

impl Imagen {
    fn leer(descripcion: &[u8], datos: &[u8]) -> Option<Self> {
        let suelta = [b"<<", descripcion, b"\n>> x"].concat();
        let mut operaciones = Content::decode_strict(&suelta).ok()?.operations;
        let [Operation { operands, .. }] = operaciones.as_mut_slice() else {
            return None;
        };
        let [Object::Dictionary(de)] = operands.as_mut_slice() else {
            return None;
        };
        let mut de = std::mem::take(de);
        for ([corta, larga], normal) in [(FILTRO, "Filter"), (PARAMETROS, "DecodeParms")] {
            if let Some(valor) = de.remove(corta) {
                (!de.has(larga)).then_some(())?;
                de.set(normal, valor);
            }
        }
        for clave in LARGO {
            de.remove(clave);
        }
        Some(Self {
            flujo: Stream::new(de, datos.to_vec()),
        })
    }

    /// Escrita de nuevo si cambió.
    fn limpia(
        mut self,
        limpiar: impl FnOnce(&Stream) -> Option<Option<FlujoLimpio>>,
    ) -> Option<Option<Vec<u8>>> {
        if !self.flujo.dict.has(b"Filter") {
            return Some(None);
        }
        let Some(limpio) = limpiar(&self.flujo)? else {
            return Some(None);
        };
        let igual = self.flujo.content.strip_prefix(limpio.contenido.as_slice());
        if igual.is_some_and(en_blanco) {
            return Some(None);
        }
        limpio.poner_en(&mut self.flujo);
        let mut de = Dictionary::new();
        for (clave, valor) in &self.flujo.dict {
            let clave = match clave.as_slice() {
                b"Filter" => b"F",
                b"DecodeParms" => &b"DP"[..],
                clave => clave,
            };
            if !valor.is_null() {
                de.set(clave, valor.clone());
            }
        }
        let imagen = Stream::new(de, self.flujo.content);
        let operaciones = vec![Operation::new("BI", vec![imagen.into()])];
        let escrita = Content {
            operations: operaciones,
        }
        .encode();
        escrita.ok().map(Some)
    }
}
