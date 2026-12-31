use crate::lectura::par;
use crate::limpieza::FlujoLimpio;
use crate::palabras::{en_blanco, es_regular};
use crate::sobras::{donde_acaban, largo_de_suma};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Object, Stream};
use std::ops::Range;

// Las claves que aquí se pueden abreviar. Si vienen las dos, cada visor le hace caso a una.
const ANCHO: [&[u8]; 2] = [b"W", b"Width"];
const ALTO: [&[u8]; 2] = [b"H", b"Height"];
const BITS: [&[u8]; 2] = [b"BPC", b"BitsPerComponent"];
const COLOR: [&[u8]; 2] = [b"CS", b"ColorSpace"];
const MASCARA: [&[u8]; 2] = [b"IM", b"ImageMask"];
const FILTRO: [&[u8]; 2] = [b"F", b"Filter"];
const PARAMETROS: [&[u8]; 2] = [b"DP", b"DecodeParms"];
const LARGO: [&[u8]; 2] = [b"L", b"Length"];
// Lo que se mira después de un `EI` para saber si ahí sigue texto o todavía es imagen.
const TRAS_LA_IMAGEN: usize = 10;

/// Dónde acaba una imagen que va dentro de un contenido.
#[derive(Debug, PartialEq)]
pub struct Cierre {
    /// Sus datos, sin el espacio que los separa del `ID`.
    pub datos: Range<usize>,
    /// Lo que sigue a su `EI`.
    pub sigue: usize,
    pub certeza: Certeza,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Certeza {
    /// Todos los visores la cierran ahí.
    Toda,
    /// Lo dicen sus datos, pero traen dentro un `EI` en el que otros visores la cierran.
    SegunSusDatos,
    /// Podría cerrar en otro lugar.
    Ninguna,
}

/// Dónde acaba `imagen`, que empieza en `contenido[desde..]`, justo después de su `ID`. Lo dicen sus
/// datos y no el texto que sigue: pueden traer un `EI` puesto a propósito. `por_mirar` baja con lo que
/// se busca en vano, para que muchas imágenes sin final no cuesten el contenido entero cada una.
pub fn cierre(
    imagen: Option<&Imagen>,
    contenido: &[u8],
    desde: usize,
    por_mirar: &mut usize,
) -> Option<Cierre> {
    let cola = &contenido[desde..];
    let filtro = imagen.and_then(Imagen::filtro);
    // Un salto de dos bytes separa como uno solo; hay visores que toman el segundo como dato.
    let inicios: &[usize] = match cola {
        [b'\r', b'\n', ..] => &[2, 1],
        [byte, ..] if en_blanco(&[*byte]) => &[1],
        _ => &[0],
    };
    // Solo ASCII85 puede escribir `EI` entre texto; termina con `~>`.
    let en_letras = matches!(filtro, Some(b"A85" | b"ASCII85Decode"));
    let primero = if en_letras {
        par(cola, 0, |a, b| (a == b'~') & (b == b'>'))? + 2
    } else {
        0
    };
    let hecho = |datos: Range<usize>, ei: usize, certeza| {
        Some(Cierre {
            datos: desde + datos.start..desde + datos.end,
            sigue: desde + ei + 2,
            certeza,
        })
    };

    let mut segun_sus_datos = None;
    for &inicio in inicios {
        let Some(imagen) = imagen else { break };
        let datos = &cola[inicio.min(cola.len())..];
        let Some(fin) = imagen.fin(datos, por_mirar) else {
            continue;
        };
        let suma = filtro.map_or(0, largo_de_suma);
        // Sin su suma también se ve.
        for fin in [fin + suma, fin].map(|fin| inicio + fin) {
            if let Some(ei) = ei_pegado(cola, fin) {
                let el_de_siempre = buscar_ei(&cola[..(ei + 3).min(cola.len())], cola, primero);
                let certeza = if el_de_siempre == Some(ei) {
                    Certeza::Toda
                } else {
                    Certeza::SegunSusDatos
                };
                return hecho(inicio..fin, ei, certeza);
            }
        }
        segun_sus_datos.get_or_insert((inicio, inicio + fin));
    }

    let ei = buscar_ei(cola, cola, primero)?;
    let Some((inicio, fin)) = segun_sus_datos else {
        let inicio = inicios[0].min(ei);
        let caben = imagen.is_none_or(|imagen| imagen.caben_en(ei - inicio));
        let otro = buscar_ei(cola, cola, ei + 1);
        let de_esta = otro.is_some_and(|otro| !abre_otra(&cola[ei + 2..otro]));
        let certeza = if !caben || de_esta || *por_mirar == 0 {
            Certeza::Ninguna
        } else {
            Certeza::Toda
        };
        return hecho(inicio..ei, ei, certeza);
    };
    // Algo sobra entre los datos y el `EI`, o están cortados y ese final es de otra cosa.
    let hasta = cola.len().min(fin.saturating_add(*por_mirar));
    let suyo = ei_suelto(&cola[..hasta], fin);
    *por_mirar -= suyo.unwrap_or(hasta) - fin;
    let suyo = suyo.filter(|&suyo| !abre_otra(&cola[fin.min(ei)..suyo]));
    let separado = suyo.is_some_and(|suyo| en_blanco(&cola[suyo - 1..suyo]));
    let certeza = match suyo {
        Some(suyo) if suyo == ei && separado => Certeza::Toda,
        // Pegado a lo que sobra, para otros visores es parte de esa palabra.
        Some(suyo) if suyo == ei => Certeza::SegunSusDatos,
        // Quien cierra en el de adentro se queda con este `EI` suelto.
        Some(_) if ei < fin && separado => Certeza::SegunSusDatos,
        _ => return hecho(inicio..ei, ei, Certeza::Ninguna),
    };
    let ei = suyo?;
    // Lo que sobra tras un filtro se quita al limpiarlo.
    let fin = if filtro.is_some() { ei } else { fin };
    hecho(inicio..fin, ei, certeza)
}

/// El `EI` que va en `desde`, o después de puro espacio.
fn ei_pegado(cola: &[u8], desde: usize) -> Option<usize> {
    let resto = cola.get(desde..)?;
    let ei = desde + resto.iter().position(|&byte| !en_blanco(&[byte]))?;
    let sigue = cola[ei..].strip_prefix(b"EI")?;
    let acaba = sigue.first().is_none_or(|&byte| !es_regular(byte));
    acaba.then_some(ei)
}

/// El primer `EI` a partir de `desde` que no es el principio de otra palabra.
fn ei_suelto(cola: &[u8], mut desde: usize) -> Option<usize> {
    loop {
        let ei = par(cola, desde, |a, b| (a == b'E') & (b == b'I'))?;
        if cola.get(ei + 2).is_none_or(|&byte| !es_regular(byte)) {
            return Some(ei);
        }
        desde = ei + 1;
    }
}

/// Dónde está en `donde`, el principio de `cola`, el primer `EI` seguido de texto. Entre los bytes de
/// la imagen puede haber uno por azar, pero casi nunca seguido de texto.
fn buscar_ei(donde: &[u8], cola: &[u8], mut desde: usize) -> Option<usize> {
    loop {
        let ei = par(donde, desde, |a, b| (a == b'E') & (b == b'I'))?;
        if sigue_texto(&cola[ei + 2..]) {
            return Some(ei);
        }
        desde = ei + 1;
    }
}

fn sigue_texto(cola: &[u8]) -> bool {
    let espacio = |byte: u8| matches!(byte, b'\t' | b'\n' | 0x0c | b'\r' | b' ');
    // Hay programas que ponen un cero suelto entre las palabras.
    let suelto = |lugar: usize| cola[lugar] == 0 && cola.get(lugar + 1) != Some(&0);
    let texto =
        |lugar: usize| espacio(cola[lugar]) || cola[lugar].is_ascii_graphic() || suelto(lugar);
    cola.first().is_none_or(|&byte| espacio(byte)) && (0..cola.len().min(TRAS_LA_IMAGEN)).all(texto)
}

/// Si ahí empieza otra imagen, que tiene su propio `EI`.
fn abre_otra(entre: &[u8]) -> bool {
    let mut palabras = entre.split(|&byte| !es_regular(byte));
    palabras.any(|palabra| palabra == b"BI")
}

/// Lo que dice de sí misma una imagen que va dentro de un contenido.
pub struct Imagen {
    de: Dictionary,
}

impl Imagen {
    pub fn leer(descripcion: &[u8]) -> Option<Self> {
        let suelta = [b"<<", descripcion, b"\n>> x"].concat();
        let mut operaciones = Content::decode_strict(&suelta).ok()?.operations;
        let [Operation { operands, .. }] = operaciones.as_mut_slice() else {
            return None;
        };
        let [Object::Dictionary(de)] = operands.as_mut_slice() else {
            return None;
        };
        let de = std::mem::take(de);
        let repetida = |claves: [&[u8]; 2]| claves.iter().all(|clave| de.has(clave));
        (!repetida(FILTRO) && !repetida(PARAMETROS)).then_some(Self { de })
    }

    fn valor(&self, [corta, larga]: [&[u8]; 2]) -> Option<&Object> {
        match (self.de.get(corta).ok(), self.de.get(larga).ok()) {
            (Some(_), Some(_)) => None,
            (corta, larga) => corta.or(larga),
        }
    }

    fn entero(&self, claves: [&[u8]; 2]) -> Option<usize> {
        usize::try_from(self.valor(claves)?.as_i64().ok()?).ok()
    }

    /// El primero de sus filtros.
    fn filtro(&self) -> Option<&[u8]> {
        let filtro = match self.valor(FILTRO)? {
            Object::Array(filtros) => filtros.first()?,
            uno => uno,
        };
        filtro.as_name().ok()
    }

    /// Si a su primer filtro le estorba un salto antes de los datos.
    pub fn empieza_justo(&self) -> bool {
        let lo_saltan: [&[u8]; 6] = [
            b"DCT",
            b"DCTDecode",
            b"AHx",
            b"ASCIIHexDecode",
            b"A85",
            b"ASCII85Decode",
        ];
        self.filtro()
            .is_some_and(|filtro| !lo_saltan.contains(&filtro))
    }

    /// Los de su primer filtro.
    fn parametros(&self) -> Option<&Dictionary> {
        let suyos = match self.valor(PARAMETROS)? {
            Object::Array(partes) => partes.first()?,
            uno => uno,
        };
        suyos.as_dict().ok()
    }

    /// Dónde acaban sus datos, si se sabe.
    fn fin(&self, datos: &[u8], por_mirar: &mut usize) -> Option<usize> {
        let Some(filtro) = self.filtro() else {
            let mide = self.sin_filtro().then(|| self.renglones(self.bits()?))??;
            return (mide <= datos.len()).then_some(mide);
        };
        let mut tope = datos.len().min(*por_mirar);
        if matches!(filtro, b"CCF" | b"CCITTFaxDecode") {
            // Muchos no traen su cierre, y ni el peor ocupa tanto como esto.
            tope = tope.min(self.renglones(1)?.saturating_mul(8).saturating_add(64));
        }
        let fin = donde_acaban(filtro, self.parametros(), &datos[..tope]);
        *por_mirar -= fin.unwrap_or(tope);
        fin
    }

    /// Si unos datos sin filtro pueden medir `largo`: aunque no se sepa su color, llevan por lo menos
    /// un valor por punto.
    fn caben_en(&self, largo: usize) -> bool {
        let bits = self.bits().or_else(|| self.entero(BITS));
        let bits = bits.filter(|_| self.sin_filtro());
        let minimo = bits.and_then(|bits| self.renglones(bits));
        minimo.is_none_or(|minimo| minimo <= largo)
    }

    fn sin_filtro(&self) -> bool {
        match self.valor(FILTRO) {
            None => FILTRO.iter().all(|clave| !self.de.has(clave)),
            Some(Object::Array(filtros)) => filtros.is_empty(),
            Some(otro) => otro.is_null(),
        }
    }

    /// Los de cada punto; `None` si su color solo se sabe en los recursos.
    fn bits(&self) -> Option<usize> {
        if matches!(self.valor(MASCARA), Some(Object::Boolean(true))) {
            return Some(1);
        }
        let (nombre, en_lista) = match self.valor(COLOR)? {
            Object::Array(partes) => (partes.first()?.as_name().ok()?, true),
            uno => (uno.as_name().ok()?, false),
        };
        let colores = match (nombre, en_lista) {
            (b"G" | b"DeviceGray", _) | (b"I" | b"Indexed", true) => 1,
            (b"RGB" | b"DeviceRGB", _) => 3,
            (b"CMYK" | b"DeviceCMYK", _) => 4,
            _ => return None,
        };
        self.entero(BITS)?.checked_mul(colores)
    }

    fn renglones(&self, bits: usize) -> Option<usize> {
        let renglon = self.entero(ANCHO)?.checked_mul(bits)?.div_ceil(8);
        renglon.checked_mul(self.entero(ALTO)?)
    }

    /// Escrita de nuevo con sus `datos` limpios: `Some(None)` si no cambió y `None` si no se entiende.
    pub fn limpia(
        mut self,
        datos: &[u8],
        limpiar: impl FnOnce(&Stream) -> Option<Option<FlujoLimpio>>,
    ) -> Option<Option<Vec<u8>>> {
        for ([corta, larga], normal) in [(FILTRO, "Filter"), (PARAMETROS, "DecodeParms")] {
            if let Some(valor) = self.de.remove(corta).or_else(|| self.de.remove(larga)) {
                self.de.set(normal, valor);
            }
        }
        for clave in LARGO {
            self.de.remove(clave);
        }
        if !self.de.has(b"Filter") {
            return Some(None);
        }
        let mut flujo = Stream::new(self.de, datos.to_vec());
        let Some(limpio) = limpiar(&flujo)? else {
            return Some(None);
        };
        let igual = flujo.content.strip_prefix(limpio.contenido.as_slice());
        if igual.is_some_and(en_blanco) {
            return Some(None);
        }
        limpio.poner_en(&mut flujo);
        let mut de = Dictionary::new();
        for (clave, valor) in &flujo.dict {
            let clave = match clave.as_slice() {
                b"Filter" => b"F",
                b"DecodeParms" => &b"DP"[..],
                clave => clave,
            };
            if !valor.is_null() {
                de.set(clave, valor.clone());
            }
        }
        let imagen = Stream::new(de, flujo.content);
        let escrita = Content {
            operations: vec![Operation::new("BI", vec![imagen.into()])],
        };
        escrita.encode().ok().map(Some)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use Certeza::{Ninguna, SegunSusDatos, Toda};
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

    // Un `EI` seguido de texto, como si ahí acabara la imagen.
    const FALSO: &[u8] = b"EI (SECRETO) Tj ";

    /// Los datos de la imagen que empieza en `resto`, lo que sigue a su `EI` y qué tan seguro es.
    fn cerrar<'a>(de: &str, resto: &'a [u8]) -> Option<(&'a [u8], &'a [u8], Certeza)> {
        let mut por_mirar = 16 * resto.len();
        let cierre = cierre(
            Imagen::leer(de.as_bytes()).as_ref(),
            resto,
            0,
            &mut por_mirar,
        )?;
        Some((&resto[cierre.datos], &resto[cierre.sigue..], cierre.certeza))
    }

    fn guardado(datos: &[u8]) -> Vec<u8> {
        let mut escritor = ZlibEncoder::new(Vec::new(), Compression::none());
        escritor.write_all(datos).unwrap();
        escritor.finish().unwrap()
    }

    #[test]
    fn el_final_lo_dicen_los_datos() {
        let flate = guardado(FALSO);
        let sin_suma = &flate[..flate.len() - 4];
        let jpg = [
            &b"\xFF\xD8\xFF\xFE\0\x12"[..],
            FALSO,
            b"\xFF\xDA\0\x02datos\xFF\xD9",
        ]
        .concat();
        let runlength = [&[15], FALSO, &[128]].concat();
        let casos: [(&str, &[u8]); 7] = [
            ("/W 16 /H 1 /BPC 8 /CS /G", FALSO),
            ("/F /Fl", &flate),
            ("/F /Fl", sin_suma),
            ("/Filter [/FlateDecode /DCTDecode]", &flate),
            ("/F /DCT", &jpg),
            ("/F /RL", &runlength),
            ("/F#69lter /RunLengthDecode", &runlength),
        ];
        for (de, datos) in casos {
            for espacio in [&b" "[..], b"\n", b"\r\n"] {
                for cierre in [&b"\nEI"[..], b"EI", b" \r\nEI"] {
                    let resto = [espacio, datos, cierre, b" Q (EI ) Tj"].concat();
                    let hecho = cerrar(de, &resto);
                    assert_eq!(hecho, Some((datos, &b" Q (EI ) Tj"[..], SegunSusDatos)));
                }
            }
        }
    }

    #[test]
    fn sin_un_final_falso_adentro_no_hay_dudas() {
        let flate = guardado(b"datos");
        let casos: [(&str, &[u8]); 12] = [
            ("/W 5 /H 1 /BPC 8 /CS /G", b"datos"),
            ("/Width 3 /H 2 /BPC 4 /ColorSpace /DeviceGray", b"dato"),
            ("/W 1 /H 1 /BPC 8 /CS /RGB", b"dat"),
            ("/W 1 /H 1 /BPC 8 /CS /CMYK", b"dato"),
            ("/W 9 /H 2 /IM true", b"dato"),
            ("/W 3 /H 1 /BPC 8 /CS [/I /RGB 1 <000000FFFFFF>]", b"dat"),
            ("/W 1 /H 1 /BPC 8 /CS /G /F []", b"d"),
            ("/F /Fl", &flate),
            ("/F /AHx", b"64 61>"),
            ("/F /A85", b"EI EI EI~>"),
            // Un salto y un punto del mismo valor.
            ("/W 2 /H 1 /BPC 8 /CS /G", b"\n\n"),
            // No se sabe cuánto miden, pero no hay otro lugar.
            ("/W 5 /H 1 /BPC 8 /CS /Cs1", b"datos y mas\n"),
        ];
        for (de, datos) in casos {
            let resto = [b" ", datos, b"EI Q BI /W 1 ID x EI"].concat();
            let hecho = cerrar(de, &resto);
            let sigue = &b" Q BI /W 1 ID x EI"[..];
            assert_eq!(hecho, Some((datos, sigue, Toda)), "{de}");
        }
    }

    #[test]
    fn los_ceros_sueltos_entre_palabras_no_son_de_la_imagen() {
        let sigue = &b" \0Q \0q EI "[..];
        let resto = [b" d\nEI", sigue].concat();
        let hecho = cerrar("/W 1 /H 1 /BPC 8 /CS /G", &resto);
        assert_eq!(hecho, Some((&b"d"[..], sigue, Toda)));
        let hecho = cerrar("/CS /Cs1", b" d\nEI \0\0\xffEI Q");
        assert_eq!(hecho, Some((&b"d\nEI \0\0\xff"[..], &b" Q"[..], Toda)));
    }

    #[test]
    fn lo_que_sobra_no_es_de_la_imagen() {
        let gris = |ancho: usize, resto| cerrar(&format!("/W {ancho} /H 1 /BPC 8 /CS /G"), resto);
        let sigue = &b" Q"[..];
        let sobra = gris(5, b" datosSECRETO\nEI Q");
        assert_eq!(sobra, Some((&b"datos"[..], sigue, Toda)));
        let pegado = gris(5, b" datosSECRETOEI Q");
        assert_eq!(pegado, Some((&b"datos"[..], sigue, SegunSusDatos)));
        let con_falso = [b" ", FALSO, b"SECRETO\nEI Q"].concat();
        let sobra = gris(FALSO.len(), &con_falso);
        assert_eq!(sobra, Some((FALSO, sigue, SegunSusDatos)));
        // Lo que sobra tras un filtro se quita al limpiarlo; aquí basta con no acabar en lo falso.
        let flate = guardado(FALSO);
        let resto = [b" ", &flate[..], b"SECRETO\nEI Q"].concat();
        let (datos, hay, certeza) = cerrar("/F /Fl", &resto).unwrap();
        assert!(datos.starts_with(&flate) && datos.ends_with(b"SECRETO\n"));
        assert_eq!((hay, certeza), (sigue, SegunSusDatos));
    }

    #[test]
    fn si_podria_cerrar_en_otro_lugar_se_dice() {
        for (de, resto) in [
            // El color está en los recursos; las medidas se contradicen, o piden más de lo que hay
            // antes del `EI`.
            ("/W 16 /H 1 /BPC 8 /CS /Cs1", &b" EI (SECRETO) Tj EI Q"[..]),
            (
                "/W 16 /Width 2 /H 1 /BPC 8 /CS /G",
                b" EI (SECRETO) Tj EI Q",
            ),
            ("/W 9 /H 1 /BPC 8 /CS /G", b" datos\nEI Q (VISIBLE) Tj"),
            // Un color de los recursos no pide menos de un valor por punto.
            (
                "/W 9 /H 1 /BPC 8 /CS /Cs1",
                b" EI (SECRETO) Tj BI /W 1 ID x EI",
            ),
            // Otro final antes del que siempre se busca.
            (
                "/W 5 /H 1 /BPC 8 /CS /G",
                b" datosSECRETO EI(VISIBLE)Tj BI ID x EI Q",
            ),
            // Cortada: no llega, o el final al que llega es de otra imagen o está dentro de un texto.
            ("/W 3 /H 1 /BPC 8 /CS /RGB", b" datos EI"),
            ("/W 9 /H 1 /BPC 8 /CS /G", b" datos EI% S\nq BI ID x EI Q"),
            (
                "/W 9 /H 1 /BPC 8 /CS /G",
                b" datos EI (VISIBLE) Tj BI ID x EI Q",
            ),
            ("/W 9 /H 1 /BPC 8 /CS /G", b" datos EI (OTRO REI ) Tj Q"),
            ("/F /CCF", b" EI (SECRETO) Tj EI Q"),
        ] {
            let certeza = cerrar(de, resto).map(|(.., certeza)| certeza);
            assert_eq!(certeza, Some(Ninguna), "{de}");
        }
    }
}
