use crate::errores::{DEMASIADO_GRANDE, NO_ES_IMAGEN, Resultado};
use crate::jpg::{self, APP1, APP2, APP14, BARRIDO, FIRMA_DE_ADOBE, FIRMA_DE_PERFIL, Segmento};
use flate2::Compression;
use flate2::write::ZlibEncoder;
use lopdf::{Dictionary, Document, Object, Stream, dictionary};
use std::io::Write;

const LADO_LARGO: f64 = 792.0;
// Los visores rechazan una hoja más angosta.
const LADO_MINIMO: f64 = 3.0;
const PIXELES_MAXIMOS: u64 = 100_000_000;

const MARCO_PROGRESIVO: u8 = 0xC2;
const ETIQUETA_ORIENTACION: u16 = 0x0112;

struct Jpg {
    ancho: u32,
    alto: u32,
    colores: u8,
    adobe: bool,
    orientacion: u16,
    perfil: Option<Vec<u8>>,
}

pub fn desde_jpg(jpg: &[u8]) -> Resultado<Document> {
    let foto = leer_jpg(jpg).ok_or(NO_ES_IMAGEN)?;
    let mut documento = Document::with_version("1.7");
    let espacio = espacio_de_color(&mut documento, foto.colores, foto.perfil)?;
    let mut imagen = objeto_imagen(foto.ancho, foto.alto, espacio, jpg.to_vec());
    imagen.dict.set("Filter", "DCTDecode");
    // Los programas de Adobe guardan el CMYK al revés.
    if foto.colores == 4 && foto.adobe {
        let al_reves: Vec<Object> = [1, 0].repeat(4).into_iter().map(Object::from).collect();
        imagen.dict.set("Decode", al_reves);
    }
    Ok(pagina_con_imagen(
        documento,
        imagen,
        foto.ancho,
        foto.alto,
        foto.orientacion,
    ))
}

pub fn desde_pixeles(rgba: &[u8], ancho: u32, alto: u32) -> Resultado<Document> {
    let total = u64::from(ancho) * u64::from(alto);
    if total > PIXELES_MAXIMOS {
        return Err(DEMASIADO_GRANDE);
    }
    if total == 0 || rgba.len() as u64 != total * 4 {
        return Err(NO_ES_IMAGEN);
    }
    let (pixeles, _) = rgba.as_chunks::<4>();
    let mut documento = Document::with_version("1.7");
    let color: Vec<[u8; 3]> = pixeles.iter().map(|&[r, g, b, _]| [r, g, b]).collect();
    let color = objeto_imagen(ancho, alto, "DeviceRGB", color.into_flattened());
    let mut imagen = comprimida(color)?;
    if pixeles.iter().any(|pixel| pixel[3] < u8::MAX) {
        let alfa = pixeles.iter().map(|pixel| pixel[3]).collect();
        let mascara = comprimida(objeto_imagen(ancho, alto, "DeviceGray", alfa))?;
        imagen.dict.set("SMask", documento.add_object(mascara));
    }
    Ok(pagina_con_imagen(documento, imagen, ancho, alto, 1))
}

fn objeto_imagen(ancho: u32, alto: u32, espacio: impl Into<Object>, datos: Vec<u8>) -> Stream {
    let diccionario = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Image",
        "Width" => ancho,
        "Height" => alto,
        "ColorSpace" => espacio.into(),
        "BitsPerComponent" => 8,
    };
    Stream::new(diccionario, datos)
}

// `Stream::compress` de lopdf usa el nivel 9: en una foto tarda el triple por casi el mismo peso.
fn comprimida(mut flujo: Stream) -> Resultado<Stream> {
    let mut compresor = ZlibEncoder::new(Vec::new(), Compression::new(6));
    let comprimido = compresor
        .write_all(&flujo.content)
        .and_then(|()| compresor.finish())
        .map_err(|_| NO_ES_IMAGEN)?;
    flujo.set_content(comprimido);
    flujo.dict.set("Filter", "FlateDecode");
    Ok(flujo)
}

/// Documento de una sola página que es la imagen entera, ya derecha.
fn pagina_con_imagen(
    mut documento: Document,
    imagen: Stream,
    ancho: u32,
    alto: u32,
    orientacion: u16,
) -> Document {
    // De la 5 a la 8 la foto está guardada de costado.
    let (a_lo_ancho, a_lo_alto) = if orientacion > 4 {
        (alto, ancho)
    } else {
        (ancho, alto)
    };
    let mayor = f64::from(ancho.max(alto));
    let lado = |pixeles| (f64::from(pixeles) * LADO_LARGO / mayor).max(LADO_MINIMO);
    let (hoja_ancho, hoja_alto) = (lado(a_lo_ancho), lado(a_lo_alto));

    let [a, b, c, d, e, f] = colocacion(orientacion, hoja_ancho, hoja_alto);
    let dibujo = format!("q {a} {b} {c} {d} {e} {f} cm /Im0 Do Q");
    let contenido = documento.add_object(Stream::new(Dictionary::new(), dibujo.into_bytes()));
    let imagen = documento.add_object(imagen);
    let paginas = documento.new_object_id();
    let pagina = documento.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => paginas,
        "MediaBox" => vec![0.into(), 0.into(), hoja_ancho.into(), hoja_alto.into()],
        "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => imagen } },
        "Contents" => contenido,
    });
    documento.set_object(
        paginas,
        dictionary! { "Type" => "Pages", "Kids" => vec![pagina.into()], "Count" => 1 },
    );
    let catalogo = documento.add_object(dictionary! { "Type" => "Catalog", "Pages" => paginas });
    documento.trailer.set("Root", catalogo);
    documento
}

/// La matriz que lleva el cuadro de la imagen a la hoja según la orientación Exif.
fn colocacion(orientacion: u16, ancho: f64, alto: f64) -> [f64; 6] {
    let (w, h) = (ancho, alto);
    match orientacion {
        2 => [-w, 0., 0., h, w, 0.],
        3 => [-w, 0., 0., -h, w, h],
        4 => [w, 0., 0., -h, 0., h],
        5 => [0., -h, -w, 0., w, h],
        6 => [0., -h, w, 0., 0., h],
        7 => [0., h, w, 0., 0., 0.],
        8 => [0., h, -w, 0., w, 0.],
        _ => [w, 0., 0., h, 0., 0.],
    }
}

fn espacio_de_color(
    documento: &mut Document,
    colores: u8,
    perfil: Option<Vec<u8>>,
) -> Resultado<Object> {
    let Some(perfil) = perfil else {
        return Ok(nombres_del_color(colores).0.into());
    };
    let perfil = Stream::new(dictionary! { "N" => i64::from(colores) }, perfil);
    let perfil = documento.add_object(comprimida(perfil)?);
    Ok(vec!["ICCBased".into(), perfil.into()].into())
}

/// Cómo llaman a ese número de colores el PDF y la cabecera de un perfil.
fn nombres_del_color(colores: u8) -> (&'static str, &'static [u8]) {
    match colores {
        1 => ("DeviceGray", b"GRAY"),
        3 => ("DeviceRGB", b"RGB "),
        _ => ("DeviceCMYK", b"CMYK"),
    }
}

fn leer_jpg(jpg: &[u8]) -> Option<Jpg> {
    let jpg = jpg::leer(jpg).filter(|jpg| jpg.termina)?;
    let segmentos = jpg.segmentos.as_slice();
    let (ancho, alto, colores) = medidas(segmentos)?;
    Some(Jpg {
        ancho,
        alto,
        colores,
        adobe: datos_de(segmentos, APP14, FIRMA_DE_ADOBE).next().is_some(),
        orientacion: datos_de(segmentos, APP1, b"Exif\0\0")
            .next()
            .and_then(orientacion_exif)
            .unwrap_or(1),
        perfil: perfil_de_color(segmentos, colores),
    })
}

/// Ancho, alto y colores; `None` si no es un JPG de los que `DCTDecode` sabe leer.
fn medidas(segmentos: &[Segmento]) -> Option<(u32, u32, u8)> {
    let barrido = segmentos.iter().position(|uno| uno.codigo == BARRIDO)?;
    let mut marcos = segmentos[..barrido].iter().filter(|uno| {
        matches!(uno.codigo, 0xC0..=0xCF) && !matches!(uno.codigo, 0xC4 | 0xC8 | 0xCC)
    });
    let marco = marcos.next()?;
    if marco.codigo > MARCO_PROGRESIVO || marcos.next().is_some() {
        return None;
    }
    let &[
        8,
        a1,
        a2,
        w1,
        w2,
        colores @ (1 | 3 | 4),
        ref componentes @ ..,
    ] = marco.datos
    else {
        return None;
    };
    let ancho = u32::from(u16::from_be_bytes([w1, w2]));
    let alto = u32::from(u16::from_be_bytes([a1, a2]));
    let completo = componentes.len() == 3 * usize::from(colores);
    (completo && ancho > 0 && alto > 0).then_some((ancho, alto, colores))
}

fn datos_de<'a>(
    segmentos: &[Segmento<'a>],
    buscada: u8,
    firma: &[u8],
) -> impl Iterator<Item = &'a [u8]> {
    segmentos
        .iter()
        .filter(move |uno| uno.codigo == buscada)
        .filter_map(move |uno| uno.datos.strip_prefix(firma))
}

fn orientacion_exif(tiff: &[u8]) -> Option<u16> {
    let menor_primero = match tiff.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let dos = |bytes: &[u8], en: usize| {
        let par = *bytes.get(en..)?.first_chunk()?;
        Some(if menor_primero {
            u16::from_le_bytes(par)
        } else {
            u16::from_be_bytes(par)
        })
    };
    let cuatro = *tiff.get(4..)?.first_chunk()?;
    let inicio = if menor_primero {
        u32::from_le_bytes(cuatro)
    } else {
        u32::from_be_bytes(cuatro)
    };
    let directorio = tiff.get(usize::try_from(inicio).ok()?..)?;
    let entrada = directorio
        .get(2..)?
        .as_chunks::<12>()
        .0
        .iter()
        .take(usize::from(dos(directorio, 0)?))
        .find(|&entrada| dos(entrada, 0) == Some(ETIQUETA_ORIENTACION))?;
    dos(entrada, 8).filter(|valor| (1..=8).contains(valor))
}

/// El perfil de color, juntando en orden sus partes. `None` si faltan partes o si no es de tantos
/// colores como la imagen, porque un `ICCBased` así quedaría mal formado.
fn perfil_de_color(segmentos: &[Segmento], colores: u8) -> Option<Vec<u8>> {
    let mut partes: Vec<&[u8]> = datos_de(segmentos, APP2, FIRMA_DE_PERFIL).collect();
    partes.sort_by_key(|parte| parte.first().copied());
    let total = u8::try_from(partes.len()).ok()?;
    let mut perfil = Vec::new();
    for (numero, parte) in (1..=total).zip(partes) {
        perfil.extend_from_slice(parte.strip_prefix(&[numero, total])?);
    }
    (perfil.get(16..20)? == nombres_del_color(colores).1).then_some(perfil)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const INICIO: u8 = 0xD8;
    const FIN: u8 = 0xD9;

    type Punto = (f64, f64);

    // Las cuatro esquinas, como fracción del ancho y del alto.
    const AI: Punto = (0., 1.);
    const AD: Punto = (1., 1.);
    const BI: Punto = (0., 0.);
    const BD: Punto = (1., 0.);

    fn segmento(marca: u8, datos: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0xFF, marca];
        bytes.extend(u16::try_from(datos.len() + 2).unwrap().to_be_bytes());
        bytes.extend_from_slice(datos);
        bytes
    }

    fn marco(marca: u8, precision: u8, ancho: u16, alto: u16, colores: u8) -> Vec<u8> {
        let mut datos = vec![precision];
        datos.extend(alto.to_be_bytes());
        datos.extend(ancho.to_be_bytes());
        datos.push(colores);
        datos.extend((1..=colores).flat_map(|id| [id, 0x11, 0]));
        segmento(marca, &datos)
    }

    // Los datos comprimidos no se decodifican: bastan un FF escapado y un reinicio.
    fn barrido() -> Vec<u8> {
        let mut bytes = segmento(BARRIDO, &[1, 1, 0, 0, 63, 0]);
        bytes.extend([0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56]);
        bytes
    }

    fn armado(partes: &[Vec<u8>]) -> Vec<u8> {
        [vec![0xFF, INICIO], partes.concat(), vec![0xFF, FIN]].concat()
    }

    fn jpg(colores: u8, extras: &[Vec<u8>]) -> Vec<u8> {
        let marco = marco(0xC0, 8, 40, 20, colores);
        armado(&[extras.concat(), marco, barrido()])
    }

    fn exif(orientacion: u16, menor_primero: bool) -> Vec<u8> {
        let dos = |n: u16| {
            if menor_primero {
                n.to_le_bytes()
            } else {
                n.to_be_bytes()
            }
        };
        let cuatro = |n: u32| {
            if menor_primero {
                n.to_le_bytes()
            } else {
                n.to_be_bytes()
            }
        };
        let mut datos = b"Exif\0\0".to_vec();
        datos.extend(if menor_primero { b"II*\0" } else { b"MM\0*" });
        datos.extend(cuatro(8));
        datos.extend(dos(2));
        for (etiqueta, valor) in [(0x010F, 6), (ETIQUETA_ORIENTACION, orientacion)] {
            datos.extend(dos(etiqueta));
            datos.extend(dos(3));
            datos.extend(cuatro(1));
            datos.extend(dos(valor));
            datos.extend([0, 0]);
        }
        segmento(APP1, &datos)
    }

    fn parte_de_perfil(numero: u8, total: u8, datos: &[u8]) -> Vec<u8> {
        segmento(
            APP2,
            &[b"ICC_PROFILE\0".as_slice(), &[numero, total], datos].concat(),
        )
    }

    fn perfil(espacio: &[u8; 4]) -> Vec<u8> {
        let mut bytes: Vec<u8> = (0..=255).collect();
        bytes[16..20].copy_from_slice(espacio);
        bytes
    }

    fn pagina(documento: &Document) -> &Dictionary {
        let (_, id) = documento.get_pages().pop_first().unwrap();
        documento.get_dictionary(id).unwrap()
    }

    fn imagen(documento: &Document) -> &Stream {
        let recursos = pagina(documento).get(b"Resources").unwrap();
        let objetos = recursos.as_dict().unwrap().get(b"XObject").unwrap();
        let id = objetos.as_dict().unwrap().get(b"Im0").unwrap();
        let objeto = documento.get_object(id.as_reference().unwrap()).unwrap();
        objeto.as_stream().unwrap()
    }

    fn hoja(documento: &Document) -> Punto {
        let caja = pagina(documento).get(b"MediaBox").unwrap();
        let caja = caja.as_array().unwrap();
        assert_eq!(caja[..2], [0.into(), 0.into()]);
        (
            caja[2].as_float_f64().unwrap(),
            caja[3].as_float_f64().unwrap(),
        )
    }

    /// Dónde cae en la hoja un punto del cuadro de la imagen; `AI` es lo primero que se guardó.
    fn en_la_hoja(documento: &Document, (u, v): Punto) -> Punto {
        let (_, id) = documento.get_pages().pop_first().unwrap();
        let dibujo = String::from_utf8(documento.get_page_content(id)).unwrap();
        let m: Vec<f64> = dibujo
            .split_whitespace()
            .skip(1)
            .take(6)
            .map(|n| n.parse().unwrap())
            .collect();
        (m[0] * u + m[2] * v + m[4], m[1] * u + m[3] * v + m[5])
    }

    fn espacio(documento: &Document) -> &Object {
        imagen(documento).dict.get(b"ColorSpace").unwrap()
    }

    fn rechaza(jpg: &[u8]) -> bool {
        desde_jpg(jpg).err() == Some(NO_ES_IMAGEN)
    }

    #[test]
    fn cada_orientacion_deja_las_esquinas_en_su_lugar() {
        // Dónde deben verse las esquinas AI, AD, BI y BD de lo guardado.
        let casos = [
            (1, [AI, AD, BI, BD], (792., 396.)),
            (2, [AD, AI, BD, BI], (792., 396.)),
            (3, [BD, BI, AD, AI], (792., 396.)),
            (4, [BI, BD, AI, AD], (792., 396.)),
            (5, [AI, BI, AD, BD], (396., 792.)),
            (6, [AD, BD, AI, BI], (396., 792.)),
            (7, [BD, AD, BI, AI], (396., 792.)),
            (8, [BI, AI, BD, AD], (396., 792.)),
        ];
        for (orientacion, destinos, (ancho, alto)) in casos {
            for menor_primero in [true, false] {
                let documento = desde_jpg(&jpg(3, &[exif(orientacion, menor_primero)])).unwrap();
                assert_eq!(hoja(&documento), (ancho, alto), "orientación {orientacion}");
                for (guardada, (x, y)) in [AI, AD, BI, BD].into_iter().zip(destinos) {
                    assert_eq!(
                        en_la_hoja(&documento, guardada),
                        (x * ancho, y * alto),
                        "orientación {orientacion}, esquina {guardada:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn una_orientacion_ausente_o_rota_deja_la_foto_como_esta() {
        let cortado = segmento(APP1, b"Exif\0\0II*\0\x08\0");
        let fuera = segmento(APP1, b"Exif\0\0II*\0\xFF\xFF\xFF\xFF");
        let sin_tiff = segmento(APP1, b"Exif\0\0XX");
        for extra in [exif(0, true), exif(9, false), cortado, fuera, sin_tiff] {
            let documento = desde_jpg(&jpg(3, &[extra])).unwrap();
            assert_eq!(hoja(&documento), (792., 396.));
            assert_eq!(en_la_hoja(&documento, AI), (0., 396.));
        }
    }

    #[test]
    fn el_lado_largo_mide_792_tambien_en_una_foto_de_pie() {
        let de_pie = armado(&[marco(0xC0, 8, 3024, 4032, 3), barrido()]);
        assert_eq!(hoja(&desde_jpg(&de_pie).unwrap()), (594., 792.));
    }

    #[test]
    fn el_jpg_entra_tal_cual_con_lo_que_traiga() {
        let mut original = jpg(3, &[segmento(0xFE, b"comentario")]);
        original.extend(b"video pegado al final");
        let documento = desde_jpg(&original).unwrap();
        let imagen = imagen(&documento);
        assert_eq!(imagen.content, original);
        assert_eq!(imagen.filters().unwrap(), [b"DCTDecode"]);
        assert_eq!(imagen.dict.get(b"Width").unwrap(), &Object::from(40));
        assert_eq!(imagen.dict.get(b"Height").unwrap(), &Object::from(20));
        assert_eq!(
            imagen.dict.get(b"BitsPerComponent").unwrap(),
            &Object::from(8)
        );
    }

    #[test]
    fn los_colores_salen_del_marco_y_solo_adobe_invierte_el_cmyk() {
        let adobe = segmento(APP14, b"Adobe\0\x64\0\0\0\0\x02");
        let casos = [
            (1, vec![], "DeviceGray", false),
            (3, vec![adobe.clone()], "DeviceRGB", false),
            (4, vec![], "DeviceCMYK", false),
            (4, vec![adobe], "DeviceCMYK", true),
        ];
        for (colores, extras, nombre, invertido) in casos {
            let documento = desde_jpg(&jpg(colores, &extras)).unwrap();
            assert_eq!(espacio(&documento), &Object::from(nombre));
            let decode = imagen(&documento).dict.get(b"Decode").ok();
            let al_reves = Object::Array([1, 0, 1, 0, 1, 0, 1, 0].map(Object::from).to_vec());
            assert_eq!(decode, invertido.then_some(&al_reves));
        }
    }

    #[test]
    fn acepta_progresivo_con_varios_barridos_y_relleno_entre_segmentos() {
        let tablas = segmento(0xC4, &[0; 17]);
        let progresivo = armado(&[
            marco(0xC2, 8, 40, 20, 3),
            tablas.clone(),
            barrido(),
            tablas,
            barrido(),
            vec![0xFF, 0xFF],
        ]);
        assert!(desde_jpg(&progresivo).is_ok());
    }

    #[test]
    fn todo_jpg_que_entra_se_sabe_limpiar() {
        let relleno = |partes: &[Vec<u8>]| partes.join([0xFF; 3].as_slice());
        let (datos, marco) = (exif(6, true), marco(0xC2, 8, 40, 20, 3));
        let de_varios_barridos = [marco.clone(), barrido(), barrido(), barrido()];
        let todo = [vec![], datos.clone(), marco, barrido(), barrido(), vec![]];
        for jpg in [armado(&[relleno(&todo)]), armado(&de_varios_barridos)] {
            assert!(desde_jpg(&jpg).is_ok());
            let limpio = jpg::jpg_sin_datos(&jpg).unwrap();
            assert!(!limpio.windows(4).any(|trozo| trozo == b"Exif"));
            assert!(desde_jpg(&limpio).is_ok());
            let barridos = |jpg: &[u8]| {
                let leido = jpg::leer(jpg).unwrap();
                let suyos = leido.segmentos.iter().filter(|uno| uno.codigo == BARRIDO);
                suyos.count()
            };
            assert_eq!(barridos(&limpio), barridos(&jpg));
        }
    }

    #[test]
    fn una_imagen_muy_delgada_mide_al_menos_tres_puntos() {
        for (ancho, alto, esperada) in [(4000, 1, (792., 3.)), (1, 4000, (3., 792.))] {
            let documento = desde_pixeles(&[9; 16_000], ancho, alto).unwrap();
            assert_eq!(hoja(&documento), esperada);
            assert_eq!(en_la_hoja(&documento, AD), esperada);
        }
        let de_lado = armado(&[exif(6, true), marco(0xC0, 8, 4000, 1, 3), barrido()]);
        assert_eq!(hoja(&desde_jpg(&de_lado).unwrap()), (3., 792.));
    }

    #[test]
    fn rechaza_un_jpg_cortado_en_cualquier_punto() {
        let entero = jpg(3, &[exif(6, true)]);
        for largo in 0..entero.len() {
            assert!(rechaza(&entero[..largo]), "cortado en {largo}");
        }
    }

    #[test]
    fn rechaza_un_largo_de_segmento_falso() {
        let entero = jpg(3, &[segmento(0xE0, b"JFIF\0resto")]);
        let real = u16::from_be_bytes([entero[4], entero[5]]);
        for falso in [0, 1, 2, real - 1, real + 1, u16::MAX] {
            let mut alterado = entero.clone();
            alterado[4..6].copy_from_slice(&falso.to_be_bytes());
            assert!(rechaza(&alterado), "largo {falso}");
        }
    }

    #[test]
    fn rechaza_lo_que_no_es_un_jpg_que_se_pueda_ver() {
        let marco_de = |marca, precision, ancho, alto, colores| {
            armado(&[marco(marca, precision, ancho, alto, colores), barrido()])
        };
        let bueno = marco(0xC0, 8, 40, 20, 3);
        let casos = [
            b"\x89PNG\r\n\x1a\n".to_vec(),
            marco_de(0xC3, 8, 40, 20, 3),
            marco_de(0xC9, 8, 40, 20, 3),
            marco_de(0xC0, 12, 40, 20, 3),
            marco_de(0xC0, 8, 0, 20, 3),
            marco_de(0xC0, 8, 40, 0, 3),
            marco_de(0xC0, 8, 40, 20, 2),
            armado(&[segmento(0xC0, &[8, 0, 20, 0, 40, 3]), barrido()]),
            armado(&[barrido()]),
            armado(std::slice::from_ref(&bueno)),
            armado(&[barrido(), bueno.clone()]),
            armado(&[bueno.clone(), bueno.clone(), barrido()]),
            armado(&[vec![0xFF, INICIO], bueno, barrido()]),
        ];
        for (caso, jpg) in casos.iter().enumerate() {
            assert!(rechaza(jpg), "caso {caso}");
        }
    }

    #[test]
    fn junta_el_perfil_repartido_en_varios_segmentos() {
        let entero = perfil(b"RGB ");
        let (antes, despues) = entero.split_at(100);
        let partes = [parte_de_perfil(2, 2, despues), parte_de_perfil(1, 2, antes)];
        let documento = desde_jpg(&jpg(3, &partes)).unwrap();
        let espacio = espacio(&documento).as_array().unwrap();
        assert_eq!(espacio[0], Object::from("ICCBased"));
        let flujo = documento.get_object(espacio[1].as_reference().unwrap());
        let flujo = flujo.unwrap().as_stream().unwrap();
        assert_eq!(flujo.dict.get(b"N").unwrap(), &Object::from(3));
        assert_eq!(flujo.get_plain_content().unwrap(), entero);
    }

    #[test]
    fn un_perfil_incompleto_o_de_otros_colores_no_se_usa() {
        let rgb = perfil(b"RGB ");
        let casos = [
            (3, vec![parte_de_perfil(1, 2, &rgb)]),
            (
                3,
                vec![parte_de_perfil(1, 2, &rgb), parte_de_perfil(1, 2, &rgb)],
            ),
            (3, vec![parte_de_perfil(1, 1, &rgb[..10])]),
            (1, vec![parte_de_perfil(1, 1, &rgb)]),
        ];
        for (colores, partes) in casos {
            let documento = desde_jpg(&jpg(colores, &partes)).unwrap();
            assert_eq!(
                espacio(&documento),
                &Object::from(nombres_del_color(colores).0)
            );
        }
    }

    #[test]
    fn los_pixeles_opacos_van_comprimidos_y_sin_mascara() {
        let rgba = [10, 20, 30, 255].repeat(64 * 32);
        let documento = desde_pixeles(&rgba, 64, 32).unwrap();
        let imagen = imagen(&documento);
        assert_eq!(hoja(&documento), (792., 396.));
        assert_eq!(en_la_hoja(&documento, AI), (0., 396.));
        assert_eq!(espacio(&documento), &Object::from("DeviceRGB"));
        assert_eq!(imagen.filters().unwrap(), [b"FlateDecode"]);
        assert_eq!(
            imagen.get_plain_content().unwrap(),
            [10, 20, 30].repeat(64 * 32)
        );
        assert!(imagen.dict.get(b"SMask").is_err());
    }

    #[test]
    fn la_transparencia_va_en_su_mascara() {
        let mut rgba = [10, 20, 30, 255].repeat(64 * 32);
        rgba[3] = 7;
        let documento = desde_pixeles(&rgba, 64, 32).unwrap();
        let id = imagen(&documento).dict.get(b"SMask").unwrap();
        let mascara = documento.get_object(id.as_reference().unwrap());
        let mascara = mascara.unwrap().as_stream().unwrap();
        assert_eq!(
            mascara.dict.get(b"ColorSpace").unwrap(),
            &Object::from("DeviceGray")
        );
        assert_eq!(mascara.filters().unwrap(), [b"FlateDecode"]);
        let alfa: Vec<u8> = rgba.iter().skip(3).step_by(4).copied().collect();
        assert_eq!(mascara.get_plain_content().unwrap(), alfa);
    }

    #[test]
    fn rechaza_medidas_en_cero_descuadradas_o_enormes() {
        let error = |largo, ancho, alto| desde_pixeles(&vec![0; largo], ancho, alto).err();
        assert_eq!(error(0, 0, 5), Some(NO_ES_IMAGEN));
        assert_eq!(error(0, 5, 0), Some(NO_ES_IMAGEN));
        assert_eq!(error(15, 2, 2), Some(NO_ES_IMAGEN));
        assert_eq!(error(17, 2, 2), Some(NO_ES_IMAGEN));
        // Justo 100 megapíxeles todavía se admite: lo que falla es el largo.
        assert_eq!(error(0, 10_000, 10_000), Some(NO_ES_IMAGEN));
        assert_eq!(error(0, 10_000, 10_001), Some(DEMASIADO_GRANDE));
        assert_eq!(error(0, u32::MAX, u32::MAX), Some(DEMASIADO_GRANDE));
    }

    #[test]
    fn lo_guardado_se_vuelve_a_abrir_con_una_pagina() {
        let desde = [
            desde_jpg(&jpg(3, &[exif(8, true)])),
            desde_pixeles(&[1, 2, 3, 4], 1, 1),
        ];
        for documento in desde {
            let mut bytes = Vec::new();
            documento.unwrap().save_modern(&mut bytes).unwrap();
            assert_eq!(Document::load_mem(&bytes).unwrap().get_pages().len(), 1);
        }
    }
}
