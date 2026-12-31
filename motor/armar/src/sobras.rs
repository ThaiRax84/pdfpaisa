use crate::deflate::{Recorrido, recorrer};
use crate::jpg;
use crate::lectura::{buscar, completo, decodificar, filtros, parametros};
use crate::palabras::en_blanco;
use flate2::read::DeflateDecoder;
use lopdf::{Dictionary, Document, Object, Stream, dictionary};
use std::borrow::Cow;
use std::io::Read;

const CABEZA_DE_ZLIB: usize = 2;
const LARGO_DE_SUMA: usize = 4;
// Los códigos de LZW que no son datos: «borrar la tabla» y «fin».
const BORRAR: usize = 256;
const FIN_DE_LZW: usize = 257;
const FIN_DE_RUNLENGTH: u8 = 128;
// Un renglón de fax no puede traer tantos ceros seguidos: once o más y un uno cierran algo.
const CEROS_DE_UN_CIERRE: usize = 11;
// Los tipos de segmento de JBIG2 que hacen falta para ver la imagen.
const DE_LA_IMAGEN: [u8; 20] = [
    0, 4, 6, 7, 16, 20, 22, 23, 36, 38, 39, 40, 42, 43, 48, 49, 50, 51, 52, 53,
];
const COMENTARIO: u8 = 62;
const REGION_DIRECTA: u8 = 38;
const SIN_LARGO: usize = 0xFFFF_FFFF;
// Las medidas de una región, que van antes de su modo de codificar.
const DE_LA_REGION: usize = 17;

/// Lo que queda de un flujo: su contenido y desde cuál de sus filtros sigue puesto.
pub struct Limpio {
    pub contenido: Vec<u8>,
    pub desde: usize,
}

/// El flujo sin los bytes que siguen al final de sus datos, que ningún lector muestra: `Some(None)`
/// si no trae ninguno y `None` si no se pudo saber. Lo que sobra en un filtro de adentro solo se
/// quita soltando los de afuera.
pub fn sin_sobras(
    documento: &Document,
    flujo: &Stream,
    es_de_jbig2: bool,
) -> Option<Option<Limpio>> {
    let mut filtros = filtros(documento, flujo)?;
    if es_de_jbig2 {
        filtros.push(b"JBIG2Decode".to_vec());
    }
    let parametros = parametros(documento, flujo);
    let mut limpio = None;
    for (desde, filtro) in filtros.iter().enumerate() {
        let suyos = match &parametros {
            Object::Array(partes) => partes.get(desde).and_then(|parte| parte.as_dict().ok()),
            uno => uno.as_dict().ok(),
        };
        let datos = decodificar(documento, flujo, desde)?;
        let quedan = los_que_cuentan(filtro, suyos, &datos)?;
        let recortados = matches!(quedan, Cow::Borrowed(_));
        if !recortados || !en_blanco(&datos[quedan.len()..]) {
            limpio = Some(Limpio {
                contenido: quedan.into_owned(),
                desde,
            });
        }
    }
    Some(limpio)
}

/// Dónde acaban los datos que lee un filtro.
enum Final {
    /// Donde lo dicen ellos mismos.
    Dicho(usize),
    /// Donde se acabe todo: no lo dicen.
    SinDecir,
}

use Final::{Dicho, SinDecir};

/// Dónde acaban los datos con los que empieza `datos`, si lo dicen ellos mismos, aunque siga otra
/// cosa.
pub fn donde_acaban(filtro: &[u8], parametros: Option<&Dictionary>, datos: &[u8]) -> Option<usize> {
    match filtro {
        b"FlateDecode" | b"Fl" => match recorrer(datos.get(CABEZA_DE_ZLIB..)?)? {
            Recorrido::Entero { leidos } => Some(CABEZA_DE_ZLIB + leidos),
            Recorrido::Cortado => None,
        },
        b"DCTDecode" | b"DCT" => jpg::leer(datos)
            .filter(|jpg| jpg.termina)
            .map(|jpg| jpg.largo),
        _ => match final_de(filtro, parametros, datos)? {
            Dicho(fin) => Some(fin),
            SinDecir => None,
        },
    }
}

/// Lo que mide la suma que va detrás de los datos de un filtro.
pub fn largo_de_suma(filtro: &[u8]) -> usize {
    if es_flate(filtro) { LARGO_DE_SUMA } else { 0 }
}

fn es_flate(filtro: &[u8]) -> bool {
    matches!(filtro, b"FlateDecode" | b"Fl")
}

/// Los datos que lee un filtro; `None` si no se sabe dónde acaban.
fn los_que_cuentan<'a>(
    filtro: &[u8],
    parametros: Option<&Dictionary>,
    datos: &'a [u8],
) -> Option<Cow<'a, [u8]>> {
    match filtro {
        b"JBIG2Decode" => segmentos(datos),
        b"BrotliDecode" => fin_de_brotli(datos).map(|fin| Cow::Borrowed(&datos[..fin])),
        _ if es_flate(filtro) => inflados(datos),
        _ => Some(Cow::Borrowed(match final_de(filtro, parametros, datos)? {
            Dicho(fin) => &datos[..fin],
            SinDecir => datos,
        })),
    }
}

fn final_de(filtro: &[u8], parametros: Option<&Dictionary>, datos: &[u8]) -> Option<Final> {
    let entero = |clave: &[u8]| parametros?.get(clave).ok()?.as_i64().ok();
    match filtro {
        b"LZWDecode" | b"LZW" => fin_de_lzw(datos, entero(b"EarlyChange") != Some(0)),
        b"RunLengthDecode" | b"RL" => Some(fin_de_runlength(datos)),
        b"ASCIIHexDecode" | b"AHx" => fin_de_hexadecimal(datos),
        b"ASCII85Decode" | b"A85" => fin_de_ascii85(datos),
        b"CCITTFaxDecode" | b"CCF" => fin_de_fax(datos, entero(b"K").unwrap_or(0)).map(Dicho),
        _ => None,
    }
}

/// Comprobar la suma del final pide inflar todo, que tarda el doble que buscarlo: si después de los
/// datos va justo lo que mide, se deja.
fn inflados(datos: &[u8]) -> Option<Cow<'_, [u8]>> {
    if datos.len() <= CABEZA_DE_ZLIB {
        return Some(Cow::Borrowed(datos));
    }
    let Recorrido::Entero { leidos } = recorrer(&datos[CABEZA_DE_ZLIB..])? else {
        return Some(Cow::Borrowed(datos));
    };
    let (cuerpo, cola) = datos.split_at(CABEZA_DE_ZLIB + leidos);
    let (escrita, sobra) = cola.split_at(cola.len().min(LARGO_DE_SUMA));
    if escrita.is_empty() || escrita.len() == LARGO_DE_SUMA && en_blanco(sobra) {
        return Some(Cow::Borrowed(&datos[..cuerpo.len() + escrita.len()]));
    }
    // Con la suma equivocada los lectores muestran todo igual: se escribe la que es.
    let suma = suma(&cuerpo[CABEZA_DE_ZLIB..])?;
    Some(if escrita == suma {
        Cow::Borrowed(&datos[..cuerpo.len() + LARGO_DE_SUMA])
    } else {
        Cow::Owned([cuerpo, &suma].concat())
    })
}

/// La suma Adler-32 de lo que inflan `datos`.
fn suma(datos: &[u8]) -> Option<[u8; LARGO_DE_SUMA]> {
    const PRIMO: u32 = 65_521;
    // Los que caben sin que se desborde antes de sacar el resto.
    let mut hueco = [0; 5_552];
    let mut inflados = DeflateDecoder::new(datos);
    let (mut a, mut b) = (1_u32, 0);
    loop {
        let nuevos = inflados.read(&mut hueco).ok()?;
        if nuevos == 0 {
            return Some((b << 16 | a).to_be_bytes());
        }
        for &byte in &hueco[..nuevos] {
            a += u32::from(byte);
            b += a;
        }
        a %= PRIMO;
        b %= PRIMO;
    }
}

/// `temprano` si los códigos crecen uno antes de lo necesario.
fn fin_de_lzw(datos: &[u8], temprano: bool) -> Option<Final> {
    let mut siguiente = FIN_DE_LZW + 1;
    let mut es_el_primero = true;
    let (mut bits, mut cuantos) = (0_usize, 0);
    let mut lugar = 0;
    loop {
        let ancho = (siguiente + usize::from(temprano)).ilog2() + 1;
        let ancho = ancho.clamp(9, 12);
        while cuantos < ancho {
            let Some(&byte) = datos.get(lugar) else {
                return Some(SinDecir);
            };
            bits = (bits << 8 | usize::from(byte)) & 0xFF_FFFF;
            cuantos += 8;
            lugar += 1;
        }
        cuantos -= ancho;
        match bits >> cuantos & ((1 << ancho) - 1) {
            FIN_DE_LZW => return Some(Dicho(lugar)),
            BORRAR => {
                siguiente = FIN_DE_LZW + 1;
                es_el_primero = true;
            }
            codigo if es_el_primero => {
                es_el_primero = false;
                (codigo < BORRAR).then_some(())?;
            }
            codigo => {
                (codigo <= siguiente).then_some(())?;
                siguiente = (siguiente + 1).min(1 << 12);
            }
        }
    }
}

fn fin_de_runlength(datos: &[u8]) -> Final {
    let mut lugar = 0;
    while let Some(&largo) = datos.get(lugar) {
        lugar += match largo {
            FIN_DE_RUNLENGTH => return Dicho(lugar + 1),
            0..FIN_DE_RUNLENGTH => usize::from(largo) + 2,
            _ => 2,
        };
    }
    SinDecir
}

fn fin_de_hexadecimal(datos: &[u8]) -> Option<Final> {
    let ajeno = |byte: &u8| !byte.is_ascii_hexdigit() && !en_blanco(&[*byte]);
    match datos.iter().position(ajeno) {
        Some(lugar) => (datos[lugar] == b'>').then_some(Dicho(lugar + 1)),
        None => Some(SinDecir),
    }
}

fn fin_de_ascii85(datos: &[u8]) -> Option<Final> {
    let ajeno = |byte: &u8| !matches!(byte, b'!'..=b'u' | b'z') && !en_blanco(&[*byte]);
    let Some(lugar) = datos.iter().position(ajeno) else {
        return Some(SinDecir);
    };
    let cola = datos[lugar..].strip_prefix(b"~")?;
    match cola.iter().position(|&byte| !en_blanco(&[byte])) {
        Some(margen) => (cola[margen] == b'>').then_some(Dicho(lugar + margen + 2)),
        None => Some(SinDecir),
    }
}

/// lopdf no dice cuántos bytes leyó: si con uno menos falla, los leyó todos.
fn fin_de_brotli(datos: &[u8]) -> Option<usize> {
    let se_lee = |datos: &[u8]| {
        let flujo = Stream::new(dictionary! { "Filter" => "BrotliDecode" }, datos.to_vec());
        completo(&Document::new(), &flujo).is_some()
    };
    let (_, sin_uno) = datos.split_last()?;
    (se_lee(datos) && !se_lee(sin_uno)).then_some(datos.len())
}

/// Un fax acaba con dos cierres seguidos en el modo de dos dimensiones y con seis en los otros, que
/// con K positiva traen además un uno cada uno. Sin ellos solo se sabría leyendo sus renglones.
fn fin_de_fax(datos: &[u8], k: i64) -> Option<usize> {
    let al_final = if k < 0 { 2 } else { 6 };
    let de_mas = usize::from(k > 0);
    let (mut ceros, mut seguidos, mut ultimo) = (0, 0, 0);
    for (lugar, &byte) in datos.iter().enumerate() {
        for bit in 0..8 {
            if byte << bit & 0x80 == 0 {
                ceros += 1;
                continue;
            }
            if ceros >= CEROS_DE_UN_CIERRE {
                let aqui = lugar * 8 + bit;
                let pegado = aqui - ultimo == ceros + de_mas + 1;
                seguidos = if pegado { seguidos + 1 } else { 1 };
                ultimo = aqui;
                if seguidos == al_final {
                    return Some(lugar + 1);
                }
            }
            ceros = 0;
        }
    }
    None
}

/// Una imagen JBIG2 sin comentarios ni nada después de su último segmento.
fn segmentos(datos: &[u8]) -> Option<Cow<'_, [u8]>> {
    let mut quedan: Vec<&[u8]> = Vec::new();
    let mut pagina = None;
    let mut resto = datos;
    let mut hay_comentarios = false;
    while !en_blanco(resto) {
        let segmento = Segmento::primero(resto)?;
        let (suyo, cola) = resto.split_at_checked(segmento.largo)?;
        resto = cola;
        if segmento.tipo == COMENTARIO {
            hay_comentarios = true;
            continue;
        }
        // Lo de otra página no se ve en esta, y la cero es la de lo que comparten.
        let de_una_sola =
            segmento.pagina == 0 || *pagina.get_or_insert(segmento.pagina) == segmento.pagina;
        (de_una_sola && DE_LA_IMAGEN.contains(&segmento.tipo)).then_some(())?;
        quedan.push(suyo);
    }
    if hay_comentarios {
        return Some(Cow::Owned(quedan.concat()));
    }
    Some(Cow::Borrowed(&datos[..datos.len() - resto.len()]))
}

struct Segmento {
    tipo: u8,
    pagina: usize,
    /// Con su encabezado.
    largo: usize,
}

impl Segmento {
    /// El que está al principio de `datos`.
    fn primero(datos: &[u8]) -> Option<Self> {
        let numero = en_cuatro(datos, 0)?;
        let banderas = *datos.get(4)?;
        let citados = datos.get(5)? >> 5;
        // Con más de cuatro, cuántos son va en cuatro bytes y siguen sus bits de retención.
        let (citados, lugar) = if citados == 7 {
            let citados = en_cuatro(datos, 5)? & 0x1FFF_FFFF;
            (citados, 9 + citados / 8 + 1)
        } else {
            (usize::from(citados), 6)
        };
        let de_cada_uno = match numero {
            0..=256 => 1,
            257..=65_536 => 2,
            _ => 4,
        };
        let lugar = lugar.checked_add(citados.checked_mul(de_cada_uno)?)?;
        let (pagina, lugar) = if banderas & 0x40 == 0 {
            (usize::from(*datos.get(lugar)?), lugar + 1)
        } else {
            (en_cuatro(datos, lugar)?, lugar + 4)
        };
        let tipo = banderas & 0x3F;
        let cuerpo = lugar + 4;
        let largo = match en_cuatro(datos, lugar)? {
            SIN_LARGO if tipo == REGION_DIRECTA => sin_largo(datos.get(cuerpo..)?)?,
            largo => largo,
        };
        Some(Self {
            tipo,
            pagina,
            largo: cuerpo.checked_add(largo)?,
        })
    }
}

/// Lo que mide una región que no lo dice: acaba en su marca y su número de renglones.
fn sin_largo(cuerpo: &[u8]) -> Option<usize> {
    let codificado = DE_LA_REGION + 1;
    let de_fax = cuerpo.get(DE_LA_REGION)? & 1 == 1;
    let marca: &[u8] = if de_fax { b"\0\0" } else { b"\xFF\xAC" };
    let fin = codificado + buscar(cuerpo.get(codificado..)?, marca)?;
    Some(fin + marca.len() + 4)
}

fn en_cuatro(datos: &[u8], lugar: usize) -> Option<usize> {
    let cuatro = datos.get(lugar..)?.first_chunk()?;
    usize::try_from(u32::from_be_bytes(*cuatro)).ok()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

    const JUNTO: &[u8] = b"SECRETO";

    fn comprimido(datos: &[u8]) -> Vec<u8> {
        let mut escritor = ZlibEncoder::new(Vec::new(), Compression::default());
        escritor.write_all(datos).unwrap();
        escritor.finish().unwrap()
    }

    fn sin_sobras(
        filtros: Object,
        parametros: Object,
        contenido: Vec<u8>,
    ) -> Option<Option<Limpio>> {
        let de = dictionary! { "Filter" => filtros, "DecodeParms" => parametros };
        let flujo = Stream::new(de, contenido);
        super::sin_sobras(&Document::new(), &flujo, false)
    }

    fn segmento(numero: u8, tipo: u8, pagina: u8, datos: &[u8]) -> Vec<u8> {
        let largo = (datos.len() as u32).to_be_bytes();
        [&[0, 0, 0, numero, tipo, 0, pagina], &largo[..], datos].concat()
    }

    /// Lo que un filtro lee entero y nada más: su nombre, sus parámetros y sus datos.
    fn casos() -> Vec<(&'static str, Object, Vec<u8>)> {
        let nada = || Object::Null;
        let k = |k: i64| dictionary! { "K" => k }.into();
        let imagen = [
            segmento(0, 48, 1, &[0; 19]),
            segmento(1, 38, 1, b"\xFF\xACregion"),
        ];
        vec![
            ("FlateDecode", nada(), comprimido(&[7; 200_000])),
            (
                "LZWDecode",
                nada(),
                vec![0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01],
            ),
            (
                "RunLengthDecode",
                nada(),
                vec![2, b'a', 128, b'c', 254, b'x', 128],
            ),
            ("ASCIIHexDecode", nada(), b"41 4a\n4B>".to_vec()),
            ("ASCII85Decode", nada(), b"87cUR\nD]z~>".to_vec()),
            ("CCITTFaxDecode", k(-1), vec![0x26, 0xA0, 0x00, 0x80, 0x08]),
            (
                "CCITTFaxDecode",
                k(0),
                vec![0x35, 0x00, 0x10, 0x01, 0x00, 0x10, 0x01, 0x00, 0x10, 0x01],
            ),
            (
                "CCITTFaxDecode",
                k(4),
                vec![
                    0x35, 0x00, 0x18, 0x00, 0xC0, 0x06, 0x00, 0x30, 0x01, 0x80, 0x0C,
                ],
            ),
            ("JBIG2Decode", nada(), imagen.concat()),
        ]
    }

    #[test]
    fn corta_lo_que_sigue_al_final_de_los_datos_de_cada_filtro() {
        for (filtro, parametros, datos) in casos() {
            let con = |cola: &[u8]| {
                let contenido = [&datos, cola].concat();
                let limpio = sin_sobras(filtro.into(), parametros.clone(), contenido);
                limpio.map(|limpio| limpio.map(|limpio| (limpio.desde, limpio.contenido)))
            };
            for nada in [&b""[..], b"\n", b"\r\n \0"] {
                assert_eq!(con(nada), Some(None), "{filtro}");
            }
            let limpio = con(b"\nSECRETO de otra hoja");
            if filtro == "JBIG2Decode" {
                assert_eq!(limpio, None);
            } else {
                assert_eq!(limpio, Some(Some((0, datos.clone()))), "{filtro}");
            }
        }
    }

    #[test]
    fn lo_que_sobra_adentro_se_quita_soltando_los_filtros_de_afuera() {
        let adentro = [&comprimido(&[7; 900])[..], JUNTO].concat();
        let afuera = comprimido(&adentro);
        let cadena = || vec!["FlateDecode".into(), "Fl".into()].into();
        let limpio = sin_sobras(cadena(), Object::Null, afuera).unwrap().unwrap();
        assert_eq!((limpio.desde, limpio.contenido), (1, comprimido(&[7; 900])));

        let bien = comprimido(&comprimido(&[7; 900]));
        let limpio = sin_sobras(cadena(), Object::Null, [&bien, JUNTO].concat());
        let limpio = limpio.unwrap().unwrap();
        assert_eq!((limpio.desde, limpio.contenido), (0, bien));
    }

    #[test]
    fn una_suma_equivocada_no_esconde_lo_que_sigue() {
        let datos = comprimido(&[7; 9_000]);
        let (cuerpo, _) = datos.split_at(datos.len() - 4);
        for cola in [&b"\x01"[..], b"\x01\x02\x03\x04SECRETO", JUNTO] {
            let limpio = sin_sobras("Fl".into(), Object::Null, [cuerpo, cola].concat());
            assert_eq!(limpio.unwrap().unwrap().contenido, datos);
        }
    }

    #[test]
    fn de_una_imagen_jbig2_quita_los_comentarios() {
        let pagina = segmento(0, 48, 1, &[0; 19]);
        let sin_medida = [
            &[0, 0, 0, 2, 38, 0, 1, 0xFF, 0xFF, 0xFF, 0xFF][..],
            &[0; 18],
            b"datos\xFF\xAC\0\0\0\x09",
        ];
        let sin_medida = sin_medida.concat();
        let con = [
            pagina.clone(),
            segmento(1, 62, 1, b"\x20\0\0\0Autor\0SECRETO\0\0"),
            sin_medida.clone(),
        ];
        let limpio = sin_sobras("JBIG2Decode".into(), Object::Null, con.concat());
        let limpio = limpio.unwrap().unwrap();
        assert_eq!(limpio.contenido, [pagina, sin_medida].concat());
    }

    #[test]
    fn de_un_brotli_solo_se_sabe_si_se_lee_entero() {
        // «hola».
        let datos = [0x8B, 0x01, 0x80, 0x68, 0x6F, 0x6C, 0x61, 0x03];
        let con = |cola: &[u8]| {
            let contenido = [&datos, cola].concat();
            let limpio = sin_sobras("BrotliDecode".into(), Object::Null, contenido);
            limpio.map(|limpio| limpio.is_none())
        };
        assert_eq!(con(b""), Some(true));
        assert_eq!(con(JUNTO), None);
        assert_eq!(con(&[7; 9_000]), None);
    }

    #[test]
    fn lo_que_no_se_entiende_se_dice() {
        let k = |k: i64| dictionary! { "K" => k }.into();
        let pagina = segmento(0, 48, 1, &[0; 19]);
        let casos = [
            ("Desconocido", Object::Null, JUNTO.to_vec()),
            ("BrotliDecode", Object::Null, JUNTO.to_vec()),
            (
                "FlateDecode",
                Object::Null,
                [b"\x78\x9C\x07", JUNTO].concat(),
            ),
            (
                "LZWDecode",
                Object::Null,
                vec![0x80, 0x7F, 0xFF, 0xFF, 0xFF],
            ),
            ("ASCIIHexDecode", Object::Null, b"41 zz 42>".to_vec()),
            ("ASCII85Decode", Object::Null, b"87cUR ~SECRETO".to_vec()),
            ("ASCII85Decode", Object::Null, b"87cUR vwxy ~>".to_vec()),
            ("CCITTFaxDecode", k(-1), JUNTO.to_vec()),
            ("CCITTFaxDecode", k(-1), vec![0x26, 0xA0, 0x00, 0x90, 0xFF]),
            ("CCITTFaxDecode", k(0), vec![0x35, 0x00, 0x10, 0x01, 0xFF]),
            (
                "JBIG2Decode",
                Object::Null,
                [pagina.clone(), segmento(1, 61, 1, JUNTO)].concat(),
            ),
            (
                "JBIG2Decode",
                Object::Null,
                [pagina.clone(), segmento(1, 38, 2, JUNTO)].concat(),
            ),
            ("JBIG2Decode", Object::Null, pagina[..20].to_vec()),
        ];
        for (filtro, parametros, contenido) in casos {
            let limpio = sin_sobras(filtro.into(), parametros, contenido.clone());
            assert!(limpio.is_none(), "{filtro} {contenido:02X?}");
        }
    }
}
