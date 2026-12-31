use crate::errores::{NO_ES_IMAGEN, Resultado};
use crate::lectura::par;
use std::collections::HashMap;

const HUFFMAN: u8 = 0xC4;
const INICIO: u8 = 0xD8;
const FIN: u8 = 0xD9;
pub const BARRIDO: u8 = 0xDA;
const CUANTIZACION: u8 = 0xDB;
const REINICIO: u8 = 0xDD;
const APP0: u8 = 0xE0;
pub const APP1: u8 = 0xE1;
pub const APP2: u8 = 0xE2;
pub const APP14: u8 = 0xEE;
pub const FIRMA_DE_PERFIL: &[u8] = b"ICC_PROFILE\0";
pub const FIRMA_DE_ADOBE: &[u8] = b"Adobe";

const MARCO_PROGRESIVO: u8 = 0xC2;
// Firma, versión, densidad y una miniatura de cero por cero.
const JFIF: &[u8; 14] = b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0";
// Firma, versión y dos banderas; el byte que sigue dice cómo se guardaron los colores.
const ADOBE: &[u8; 11] = b"Adobe\0\x64\0\0\0\0";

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
    /// Lo que mide hasta su final.
    pub largo: usize,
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
            FIN if hay_imagen => {
                return Some(Jpg {
                    segmentos,
                    termina: true,
                    largo: jpg.len() - cola.len(),
                });
            }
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
            return Some(Jpg {
                segmentos,
                termina: false,
                largo: jpg.len(),
            });
        }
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

/// Las medidas y los componentes de una imagen.
pub struct Marco<'a> {
    pub ancho: u32,
    pub alto: u32,
    /// De cada color, su número, su muestreo y su tabla de cuantización.
    pub componentes: &'a [[u8; 3]],
    progresivo: bool,
}

/// `None` si no es un JPG de los que `DCTDecode` sabe leer: con un solo marco, antes de la imagen, de
/// Huffman y de 8 bits.
pub fn marco<'a>(segmentos: &[Segmento<'a>]) -> Option<Marco<'a>> {
    let es_marco = |uno: &&Segmento| {
        matches!(uno.codigo, 0xC0..=0xCF) && !matches!(uno.codigo, HUFFMAN | 0xC8 | 0xCC)
    };
    let barrido = segmentos.iter().position(|uno| uno.codigo == BARRIDO)?;
    let marco = segmentos[..barrido].iter().find(es_marco)?;
    if marco.codigo > MARCO_PROGRESIVO || segmentos.iter().filter(es_marco).count() > 1 {
        return None;
    }
    let &[8, a1, a2, w1, w2, colores @ (1 | 3 | 4), ref resto @ ..] = marco.datos else {
        return None;
    };
    let ancho = u32::from(u16::from_be_bytes([w1, w2]));
    let alto = u32::from(u16::from_be_bytes([a1, a2]));
    let (componentes, sobra) = resto.as_chunks::<3>();
    let completo = componentes.len() == usize::from(colores) && sobra.is_empty();
    (completo && ancho > 0 && alto > 0).then_some(Marco {
        ancho,
        alto,
        componentes,
        progresivo: marco.codigo == MARCO_PROGRESIVO,
    })
}

/// Lo que un barrido puede pedir: el segmento donde va y su clase y número.
type Clave = (u8, u8);

/// Una tabla, o el intervalo entre reinicios, y si algún barrido la usa.
struct Tabla<'a> {
    segmento: usize,
    datos: &'a [u8],
    se_usa: bool,
}

/// El mismo JPG, sin recomprimir, con solo lo que hace falta para verlo.
pub fn jpg_sin_datos(jpg: &[u8]) -> Resultado<Vec<u8>> {
    let leido = leer(jpg).ok_or(NO_ES_IMAGEN)?;
    let marco = marco(&leido.segmentos).ok_or(NO_ES_IMAGEN)?;
    let tablas = tablas(&leido.segmentos, &marco).ok_or(NO_ES_IMAGEN)?;
    // Si creciera al ir llenándose, cada foto ocuparía el doble.
    let mut limpio = Vec::with_capacity(jpg.len());
    limpio.extend([0xFF, INICIO]);
    for (codigo, datos) in de_los_colores(&leido.segmentos, &marco) {
        escribir(&mut limpio, codigo, &datos)?;
    }
    for (numero, segmento) in leido.segmentos.iter().enumerate() {
        match segmento.codigo {
            0xC0..=MARCO_PROGRESIVO | BARRIDO => {
                escribir(&mut limpio, segmento.codigo, segmento.datos)?;
                limpio.extend_from_slice(segmento.comprimido);
            }
            HUFFMAN | CUANTIZACION | REINICIO => {
                let suyas = tablas
                    .iter()
                    .filter(|una| una.segmento == numero && una.se_usa);
                let suyas: Vec<&[u8]> = suyas.map(|una| una.datos).collect();
                if !suyas.is_empty() {
                    escribir(&mut limpio, segmento.codigo, &suyas.concat())?;
                }
            }
            // Cualquier otro puede traer datos de la persona.
            _ => {}
        }
    }
    if leido.termina {
        limpio.extend([0xFF, FIN]);
    }
    Ok(limpio)
}

fn escribir(jpg: &mut Vec<u8>, codigo: u8, datos: &[u8]) -> Resultado<()> {
    let largo = u16::try_from(datos.len() + 2).map_err(|_| NO_ES_IMAGEN)?;
    jpg.extend([0xFF, codigo]);
    jpg.extend(largo.to_be_bytes());
    jpg.extend(datos);
    Ok(())
}

/// Las tablas de la imagen y si se usan: la que se vuelve a definir antes de usarse no hace falta.
/// `None` si un segmento no cuadra.
fn tablas<'a>(segmentos: &[Segmento<'a>], marco: &Marco) -> Option<Vec<Tabla<'a>>> {
    let mut tablas = Vec::new();
    let mut vigentes: HashMap<Clave, usize> = HashMap::new();
    for (numero, segmento) in segmentos.iter().enumerate() {
        match segmento.codigo {
            HUFFMAN | CUANTIZACION | REINICIO => {
                for (clave, datos) in tablas_del_segmento(segmento)? {
                    vigentes.insert(clave, tablas.len());
                    tablas.push(Tabla {
                        segmento: numero,
                        datos,
                        se_usa: false,
                    });
                }
            }
            BARRIDO => {
                for clave in usadas(segmento.datos, marco)? {
                    if let Some(&cual) = vigentes.get(&clave) {
                        tablas[cual].se_usa = true;
                    }
                }
            }
            _ => {}
        }
    }
    Some(tablas)
}

/// Lo que sobra después de la última no es de ninguna. `None` si no hay ni una.
fn tablas_del_segmento<'a>(segmento: &Segmento<'a>) -> Option<Vec<(Clave, &'a [u8])>> {
    let codigo = segmento.codigo;
    if codigo == REINICIO {
        return Some(vec![((codigo, 0), segmento.datos.get(..2)?)]);
    }
    let mut tablas = Vec::new();
    let mut resto = segmento.datos;
    while let Some(largo) = largo_de_tabla(codigo, resto) {
        let (datos, cola) = resto.split_at(largo);
        // Una tabla de cuantización lleva también su precisión, que no la distingue de otra.
        let cual = datos[0] & if codigo == CUANTIZACION { 0x0F } else { 0xFF };
        tablas.push(((codigo, cual), datos));
        resto = cola;
    }
    (!tablas.is_empty()).then_some(tablas)
}

/// Lo que mide la primera tabla de `datos` según lo que dice ella misma; `None` si no es una tabla.
fn largo_de_tabla(codigo: u8, datos: &[u8]) -> Option<usize> {
    let largo = match (codigo, *datos.first()?) {
        // Clase y número, cuántos códigos hay de cada largo y a qué valor lleva cada uno.
        (HUFFMAN, 0x00..=0x03 | 0x10..=0x13) => {
            let cuantos: usize = datos.get(1..17)?.iter().map(|&uno| usize::from(uno)).sum();
            1 + 16 + Some(cuantos).filter(|&cuantos| cuantos <= 256)?
        }
        // Precisión y número, y 64 valores de uno o dos bytes.
        (CUANTIZACION, 0x00..=0x03) => 1 + 64,
        (CUANTIZACION, 0x10..=0x13) => 1 + 2 * 64,
        _ => return None,
    };
    (largo <= datos.len()).then_some(largo)
}

/// Las tablas que pide un barrido; `None` si está mal escrito.
fn usadas(barrido: &[u8], marco: &Marco) -> Option<Vec<Clave>> {
    let (&cuantos @ 1..=4, resto) = barrido.split_first()? else {
        return None;
    };
    let (colores, resto) = resto.split_at_checked(2 * usize::from(cuantos))?;
    let &[primero, _, _] = resto else {
        return None;
    };
    let mut usadas = vec![(REINICIO, 0)];
    for &[color, suyas] in colores.as_chunks::<2>().0 {
        let suyo = marco.componentes.iter().find(|uno| uno[0] == color)?;
        let (de_continua, de_alterna) = ((HUFFMAN, suyas >> 4), (HUFFMAN, 0x10 | suyas & 0x0F));
        // En una imagen progresiva cada barrido lleva solo una de las dos partes.
        if !marco.progresivo || primero == 0 {
            usadas.push(de_continua);
        }
        if !marco.progresivo || primero > 0 {
            usadas.push(de_alterna);
        }
        usadas.push((CUANTIZACION, suyo[2]));
    }
    Some(usadas)
}

/// Lo que dice cómo se guardaron los colores, escrito de nuevo sin nada más. `JFIF` solo hace falta
/// si contradice a lo demás: hay visores que le hacen más caso.
fn de_los_colores(segmentos: &[Segmento], marco: &Marco) -> Vec<(u8, Vec<u8>)> {
    let antes = segmentos.iter().take_while(|uno| uno.codigo != BARRIDO);
    let (mut jfif, mut adobe) = (false, None);
    for uno in antes {
        jfif |=
            uno.codigo == APP0 && uno.datos.starts_with(b"JFIF\0") && uno.datos.len() >= JFIF.len();
        if uno.codigo == APP14 && uno.datos.starts_with(FIRMA_DE_ADOBE) {
            adobe = uno.datos.get(ADOBE.len()).copied().or(adobe);
        }
    }
    let numeros = marco.componentes.iter().map(|uno| uno[0]);
    let guardada_en_rgb = match adobe {
        Some(colores) => colores == 0,
        None => numeros.eq(*b"RGB"),
    };
    let mut dichos = Vec::new();
    if jfif && guardada_en_rgb && marco.componentes.len() == 3 {
        dichos.push((APP0, JFIF.to_vec()));
    }
    dichos.extend(adobe.map(|colores| (APP14, [ADOBE.as_slice(), &[colores]].concat())));
    dichos
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::lectura::contiene;

    const SECRETO: &[u8] = b"SECRETO";
    const COMPRIMIDO: &[u8] = &[1, 0xFF, 0x00, 2, 0xFF, 0xD0, 3];

    fn segmento(codigo: u8, partes: &[&[u8]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        escribir(&mut bytes, codigo, &partes.concat()).unwrap();
        bytes
    }

    fn huffman(cual: u8) -> Vec<u8> {
        [&[cual, 0, 2], [0; 14].as_slice(), &[4, 5]].concat()
    }

    fn cuantizacion(cual: u8) -> Vec<u8> {
        [&[cual], [9; 64].as_slice()].concat()
    }

    fn marco_de(codigo: u8, numeros: &[u8]) -> Vec<u8> {
        let colores = numeros.len() as u8;
        let componentes: Vec<u8> = numeros.iter().flat_map(|&uno| [uno, 0x11, 0]).collect();
        segmento(codigo, &[&[8, 0, 20, 0, 40, colores], &componentes])
    }

    fn barrido_de(numeros: &[u8], primero: u8) -> Vec<u8> {
        let colores: Vec<u8> = numeros.iter().flat_map(|&uno| [uno, 0]).collect();
        let hasta = if primero == 0 { 0 } else { 63 };
        let cuantos = numeros.len() as u8;
        let encabezado = segmento(BARRIDO, &[&[cuantos], &colores, &[primero, hasta, 0]]);
        [&encabezado, COMPRIMIDO].concat()
    }

    fn entero(partes: &[Vec<u8>]) -> Vec<u8> {
        [vec![0xFF, INICIO], partes.concat(), vec![0xFF, FIN]].concat()
    }

    fn sano() -> Vec<Vec<u8>> {
        vec![
            segmento(CUANTIZACION, &[&cuantizacion(0)]),
            segmento(HUFFMAN, &[&huffman(0x00), &huffman(0x10)]),
            segmento(REINICIO, &[&[0, 4]]),
            marco_de(0xC0, &[1]),
            barrido_de(&[1], 0),
        ]
    }

    #[test]
    fn un_jpg_sin_nada_de_mas_sale_igual() {
        assert_eq!(jpg_sin_datos(&entero(&sano())), Ok(entero(&sano())));
    }

    #[test]
    fn solo_salen_los_segmentos_que_hacen_falta_para_verlo() {
        let que_salen = [0xC0, HUFFMAN, BARRIDO, CUANTIZACION, REINICIO, INICIO, FIN];
        let de_otra_clase = [
            0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF,
        ];
        for codigo in (0x02..=0xFE).filter(|codigo| {
            !que_salen.contains(codigo)
                && !de_otra_clase.contains(codigo)
                && !(0xD0..=0xD7).contains(codigo)
        }) {
            for firma in [&b""[..], b"JFIF\0", b"Adobe", FIRMA_DE_PERFIL] {
                for lugar in 0..=sano().len() {
                    let mut partes = sano();
                    partes.insert(lugar, segmento(codigo, &[firma, SECRETO, SECRETO]));
                    let limpio = jpg_sin_datos(&entero(&partes)).unwrap();
                    assert!(!contiene(&limpio, SECRETO), "{codigo:02X} en {lugar}");
                }
            }
        }
    }

    #[test]
    fn lo_que_sobra_despues_de_la_ultima_tabla_no_sale() {
        for lugar in 0..3 {
            let mut partes = sano();
            let codigo = partes[lugar][1];
            let tablas = partes[lugar][4..].to_vec();
            partes[lugar] = segmento(codigo, &[&tablas, &[0xFF, 0xFE, 0, 9], SECRETO]);
            assert_eq!(jpg_sin_datos(&entero(&partes)), Ok(entero(&sano())));
        }
    }

    #[test]
    fn una_tabla_que_ningun_barrido_usa_no_sale() {
        let mut partes = sano();
        partes[0] = segmento(
            CUANTIZACION,
            &[&[0x10], &[7; 128], &cuantizacion(0), &cuantizacion(2)],
        );
        partes[1] = segmento(HUFFMAN, &[&huffman(0x00), &huffman(0x10), &huffman(0x13)]);
        partes.insert(0, segmento(HUFFMAN, &[&huffman(0x01)]));
        partes.push(segmento(CUANTIZACION, &[&cuantizacion(0)]));
        assert_eq!(jpg_sin_datos(&entero(&partes)), Ok(entero(&sano())));
    }

    #[test]
    fn en_un_progresivo_cada_barrido_se_queda_con_sus_tablas() {
        let partes = [
            segmento(CUANTIZACION, &[&cuantizacion(0)]),
            segmento(HUFFMAN, &[&huffman(0x00)]),
            marco_de(0xC2, &[1, 2, 3]),
            barrido_de(&[1, 2, 3], 0),
            segmento(HUFFMAN, &[&huffman(0x10)]),
            barrido_de(&[1], 1),
            segmento(HUFFMAN, &[&huffman(0x10)]),
            barrido_de(&[2], 1),
        ];
        assert_eq!(jpg_sin_datos(&entero(&partes)), Ok(entero(&partes)));
    }

    #[test]
    fn jfif_se_queda_vacio_y_solo_si_decide_los_colores() {
        let jfif = segmento(APP0, &[JFIF]);
        let con_datos = segmento(APP0, &[b"JFIF\0\x01\x02\x01\0\x48\0\x48\x01\x01", SECRETO]);
        let adobe = |colores| segmento(APP14, &[ADOBE, &[colores]]);
        let casos = [
            ([1, 2, 3].as_slice(), vec![], vec![]),
            (&[1, 2, 3], vec![adobe(1)], vec![adobe(1)]),
            (&[1, 2, 3], vec![adobe(0)], vec![jfif.clone(), adobe(0)]),
            (b"RGB", vec![], vec![jfif]),
            (&[1], vec![adobe(0)], vec![adobe(0)]),
            (&[1, 2, 3, 4], vec![adobe(0)], vec![adobe(0)]),
        ];
        for (numeros, dichos, esperados) in casos {
            let foto = [marco_de(0xC0, numeros), barrido_de(numeros, 0)];
            let original = [vec![con_datos.clone()], dichos.clone(), foto.to_vec()].concat();
            let limpio = [esperados, foto.to_vec()].concat();
            assert_eq!(jpg_sin_datos(&entero(&original)), Ok(entero(&limpio)));
            let sin_jfif = entero(&[dichos, foto.to_vec()].concat());
            assert_eq!(jpg_sin_datos(&sin_jfif), Ok(sin_jfif));
        }
    }

    #[test]
    fn un_segmento_que_no_cuadra_hace_que_no_se_entienda() {
        let malos = [
            (0, segmento(CUANTIZACION, &[&[0x20], &[9; 64]])),
            (0, segmento(CUANTIZACION, &[&cuantizacion(0)[..64]])),
            (0, segmento(CUANTIZACION, &[SECRETO])),
            (1, segmento(HUFFMAN, &[&huffman(0x20)])),
            (1, segmento(HUFFMAN, &[&huffman(0x00)[..18]])),
            (1, segmento(HUFFMAN, &[&[0], &[255; 16], &[1; 5000]])),
            (2, segmento(REINICIO, &[&[1]])),
            (
                3,
                segmento(0xC0, &[&[8, 0, 20, 0, 40, 1, 1, 0x11, 0], SECRETO]),
            ),
            (3, marco_de(0xC3, &[1])),
            (3, marco_de(0xC9, &[1])),
            (3, [marco_de(0xC0, &[1]), marco_de(0xC0, &[1])].concat()),
            (4, segmento(BARRIDO, &[&[1, 1, 0, 0, 63, 0], SECRETO])),
            (4, segmento(BARRIDO, &[&[0, 0, 63, 0]])),
            (4, barrido_de(&[7], 0)),
        ];
        for (lugar, malo) in malos {
            let mut partes = sano();
            partes[lugar] = malo;
            let jpg = entero(&partes);
            assert_eq!(jpg_sin_datos(&jpg), Err(NO_ES_IMAGEN), "{jpg:02X?}");
        }
    }
}
