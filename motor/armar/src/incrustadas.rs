use crate::lectura::par;
use crate::limpieza::FlujoLimpio;
use crate::palabras::{Trozos, en_blanco, es_operador, es_regular};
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

/// Si un contenido puede traer imágenes, o parte de una.
pub fn puede_traer(contenido: &[u8]) -> bool {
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

/// Un contenido que ya se miró.
pub struct Limpio {
    /// Falta si no hubo nada que cambiarle.
    pub nuevo: Option<Vec<u8>>,
    pub dudas: bool,
}

/// El contenido con cada imagen que trae dentro pasada por `limpiar`, como cualquier otra. `None` si
/// no se sabe qué es imagen y qué no: entonces no se puede tocar nada.
pub fn limpio(
    contenido: &[u8],
    mut limpiar: impl FnMut(&Stream) -> Option<Option<FlujoLimpio>>,
) -> Option<Limpio> {
    let mut limpio = Vec::new();
    let mut copiado = 0;
    let mut dudas = false;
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
                let cierre = trozos.cierre.take()?;
                (cierre.certeza != Certeza::Ninguna).then_some(())?;
                dudas |= cierre.certeza == Certeza::SegunSusDatos;
                let datos = &contenido[cierre.datos.clone()];
                let imagen = Imagen::leer(&contenido[inicio + 2..trozo.start]);
                let nueva = match imagen.and_then(|imagen| imagen.limpia(datos, &mut limpiar)) {
                    Some(Some(nueva)) => nueva,
                    // Lo que hay entre sus datos y el `EI`.
                    otra if !en_blanco(&contenido[cierre.datos.end..cierre.sigue - 2]) => {
                        dudas |= otra.is_none();
                        [&contenido[inicio..cierre.datos.end], b"\nEI"].concat()
                    }
                    otra => {
                        dudas |= otra.is_none();
                        continue;
                    }
                };
                limpio.extend_from_slice(&contenido[copiado..inicio]);
                limpio.extend(nueva);
                copiado = cierre.sigue;
            }
            // El de una imagen que se cerró antes.
            palabra if es_operador(palabra) && palabra.ends_with(b"EI") => return None,
            _ => {}
        }
    }
    // Puede seguir en otro contenido de la misma hoja.
    (abierta.is_none() && !trozos.a_medias).then_some(())?;
    let cambio = copiado > 0;
    if cambio {
        limpio.extend_from_slice(&contenido[copiado..]);
    }
    Some(Limpio {
        nuevo: cambio.then_some(limpio),
        dudas,
    })
}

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

/// Dónde acaba la imagen que empieza en `contenido[desde..]`, justo después de su `ID`. Lo dicen sus
/// datos y no el texto que sigue: pueden traer un `EI` puesto a propósito. `por_mirar` baja con lo que
/// se busca en vano, para que muchas imágenes sin final no cuesten el contenido entero cada una.
pub fn cierre(
    descripcion: Option<&[u8]>,
    contenido: &[u8],
    desde: usize,
    por_mirar: &mut usize,
) -> Option<Cierre> {
    let cola = &contenido[desde..];
    let imagen = descripcion.and_then(Imagen::leer);
    let filtro = imagen.as_ref().and_then(Imagen::filtro);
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
        let Some(imagen) = &imagen else { break };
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
    let certeza = match suyo {
        Some(suyo) if suyo == ei => Certeza::Toda,
        // Quien cierra en el de adentro se queda con este `EI` suelto.
        Some(suyo)
            if ei < fin && en_blanco(&cola[suyo - 1..suyo]) && !abre_otra(&cola[ei + 2..suyo]) =>
        {
            Certeza::SegunSusDatos
        }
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
struct Imagen {
    de: Dictionary,
}

impl Imagen {
    fn leer(descripcion: &[u8]) -> Option<Self> {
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
        let bits = self.entero(BITS).filter(|_| self.sin_filtro());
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
    fn limpia(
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
        let cierre = cierre(Some(de.as_bytes()), resto, 0, &mut por_mirar)?;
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
            // Cortada: el final al que llega es de otra imagen, o está dentro de un texto.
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
