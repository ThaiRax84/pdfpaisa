use crate::lectura::{completo, heredado, lista, nombre, resolver};
use crate::tablas::{CIFRAS, CON_ACENTO};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, Stream, decode_text_string};
use std::slice;

const SOLO_SE_LEE: i64 = 1;
const CONTRASENA: i64 = 1 << 13;
const DE_APRETAR: i64 = 1 << 16;
const DESPLEGABLE: i64 = 1 << 17;

/// La letra de cada código de una fuente; `None` si no se sabe cuál es.
type Codigos = [Option<char>; 256];

/// Si lo que dice un campo no se ve en el dibujo que trae. `dibujo` falta cuando no se puede usar;
/// `por_redibujar`, si su archivo pide que los visores lo vuelvan a dibujar.
pub fn se_pierde(
    documento: &Document,
    campo: &Dictionary,
    dibujo: Option<&Stream>,
    por_redibujar: bool,
) -> bool {
    let clase = valor_heredado(documento, campo, b"FT").and_then(|clase| clase.as_name().ok());
    if clase == Some(b"Btn") {
        return dibujo.is_none() && marcado(documento, campo);
    }
    if !matches!(clase, Some(b"Tx" | b"Ch")) {
        return false;
    }
    let mut valores = partes(documento, valor_heredado(documento, campo, b"V"));
    valores.retain(|valor| !en_blanco(valor));
    if valores.is_empty() {
        return false;
    }
    let Some(dibujo) = dibujo else {
        return true;
    };
    // De lo que no se entiende no se sabe si lo muestra: mejor callar que avisar en falso.
    let Some(Content { operations }) =
        completo(documento, dibujo).and_then(|contenido| Content::decode_strict(&contenido).ok())
    else {
        return false;
    };
    !operations.iter().any(escribe)
        || (por_redibujar && dice_otra_cosa(documento, campo, &valores, dibujo, &operations))
}

/// Si se le podía poner algo a un campo: un texto, una opción, una marca o una firma que no tenía.
pub fn se_llena(documento: &Document, campo: &Dictionary) -> bool {
    let banderas = banderas(documento, campo);
    let clase = valor_heredado(documento, campo, b"FT").and_then(|clase| clase.as_name().ok());
    banderas & SOLO_SE_LEE == 0
        && match clase {
            Some(b"Tx" | b"Ch") => true,
            Some(b"Btn") => banderas & DE_APRETAR == 0,
            Some(b"Sig") => valor_heredado(documento, campo, b"V").is_none_or(Object::is_null),
            _ => false,
        }
}

fn valor_heredado<'a>(
    documento: &'a Document,
    campo: &'a Dictionary,
    clave: &[u8],
) -> Option<&'a Object> {
    heredado(documento, campo, clave).map(|valor| resolver(documento, valor))
}

fn banderas(documento: &Document, campo: &Dictionary) -> i64 {
    valor_heredado(documento, campo, b"Ff")
        .and_then(|banderas| banderas.as_i64().ok())
        .unwrap_or(0)
}

/// Los valores de un campo o de una opción, que pueden venir solos o en una lista.
fn partes<'a>(documento: &'a Document, valor: Option<&'a Object>) -> Vec<&'a Object> {
    let partes = match valor {
        Some(Object::Array(partes)) => partes.as_slice(),
        Some(uno) => slice::from_ref(uno),
        None => &[],
    };
    partes
        .iter()
        .map(|parte| resolver(documento, parte))
        .collect()
}

fn en_blanco(valor: &Object) -> bool {
    valor.is_null()
        || decode_text_string(valor).is_ok_and(|texto| texto.chars().all(char::is_whitespace))
}

/// Si es una casilla o un botón de opción encendido.
fn marcado(documento: &Document, campo: &Dictionary) -> bool {
    let encendido = match nombre(documento, campo, b"AS") {
        Some(estado) => estado != b"Off",
        None => valor_heredado(documento, campo, b"V")
            .and_then(|valor| valor.as_name().ok())
            .is_some_and(|valor| valor != b"Off" && !es_de_otra(documento, campo, valor)),
    };
    encendido && banderas(documento, campo) & DE_APRETAR == 0
}

/// Las casillas de un grupo comparten su valor, que nombra el estado de una sola.
fn es_de_otra(documento: &Document, campo: &Dictionary, valor: &[u8]) -> bool {
    let estados = campo
        .get(b"AP")
        .and_then(|dibujos| resolver(documento, dibujos).as_dict())
        .and_then(|dibujos| dibujos.get(b"N"))
        .and_then(|normal| resolver(documento, normal).as_dict());
    estados.is_ok_and(|estados| {
        !estados.has(valor) && estados.iter().any(|(estado, _)| estado != b"Off")
    })
}

pub fn textos(operacion: &Operation) -> impl Iterator<Item = &[u8]> {
    operacion
        .operands
        .iter()
        .flat_map(|operando| match operando {
            Object::Array(partes) => partes.as_slice(),
            uno => slice::from_ref(uno),
        })
        .filter_map(|parte| parte.as_str().ok())
}

fn es_de_texto(operacion: &Operation) -> bool {
    matches!(operacion.operator.as_str(), "Tj" | "TJ" | "'" | "\"")
}

/// Si pone una letra, una forma o una imagen: los fondos y los bordes no dicen nada.
fn escribe(operacion: &Operation) -> bool {
    matches!(operacion.operator.as_str(), "Do" | "BI")
        || (es_de_texto(operacion) && textos(operacion).any(|texto| !texto.is_empty()))
}

/// Si en un dibujo se ve algo, aunque solo sea un fondo o un borde. De lo que no se entiende, sí.
pub fn pinta_algo(documento: &Document, dibujo: &Stream) -> bool {
    let contenido = completo(documento, dibujo);
    let contenido = contenido.and_then(|contenido| Content::decode_strict(&contenido).ok());
    contenido.is_none_or(|contenido| {
        contenido.operations.iter().any(|una| {
            escribe(una)
                || matches!(
                    una.operator.as_str(),
                    "B" | "B*" | "F" | "S" | "b" | "b*" | "f" | "f*" | "s" | "sh"
                )
        })
    })
}

fn dice_otra_cosa(
    documento: &Document,
    campo: &Dictionary,
    valores: &[&Object],
    dibujo: &Stream,
    operaciones: &[Operation],
) -> bool {
    let banderas = banderas(documento, campo);
    let es_lista =
        valor_heredado(documento, campo, b"FT").is_some_and(|clase| clase == &"Ch".into());
    if !es_lista && banderas & CONTRASENA != 0 {
        return false;
    }
    let Some(dibujado) = letras(documento, dibujo, operaciones) else {
        return false;
    };
    // Una lista abierta enseña también lo que no se eligió.
    let abierta = es_lista && banderas & DESPLEGABLE == 0;
    let opciones = partes(
        documento,
        valor_heredado(documento, campo, b"Opt").filter(|_| es_lista),
    );
    !valores.iter().all(|valor| {
        let Ok(guardado) = decode_text_string(valor) else {
            return true;
        };
        let mut mostrados: Vec<String> = opciones
            .iter()
            .filter_map(|opcion| mostrado(documento, opcion, &guardado))
            .collect();
        if mostrados.is_empty() {
            mostrados.push(guardado);
        }
        mostrados.iter().any(|texto| {
            let texto = letras_y_cifras(texto);
            dibujado == texto || (abierta && dibujado.contains(&texto))
        })
    })
}

/// Lo que se muestra de una opción escrita como `[guardado mostrado]`, si es la que se guardó.
fn mostrado(documento: &Document, opcion: &Object, guardado: &str) -> Option<String> {
    let [suyo, visto] = opcion.as_array().ok()?.as_slice() else {
        return None;
    };
    let texto = |parte| decode_text_string(resolver(documento, parte)).ok();
    (texto(suyo)? == guardado).then(|| texto(visto))?
}

fn letras_y_cifras(texto: &str) -> String {
    texto.chars().filter(|una| una.is_alphanumeric()).collect()
}

/// Las letras y cifras que escribe un dibujo; `None` si alguna no se puede saber cuál es.
fn letras(documento: &Document, dibujo: &Stream, operaciones: &[Operation]) -> Option<String> {
    let fuentes = dibujo
        .dict
        .get(b"Resources")
        .and_then(|recursos| resolver(documento, recursos).as_dict())
        .and_then(|recursos| recursos.get(b"Font"))
        .and_then(|fuentes| resolver(documento, fuentes).as_dict())
        .ok();
    let mut codigos: Option<Codigos> = None;
    let mut escrito = String::new();
    for operacion in operaciones {
        match operacion.operator.as_str() {
            "Do" | "BI" => return None,
            "Tf" => {
                let elegida = operacion.operands.first()?.as_name().ok()?;
                let fuente = fuentes?.get(elegida).ok()?;
                codigos = codigos_de(documento, resolver(documento, fuente).as_dict().ok()?);
            }
            _ if es_de_texto(operacion) => {
                for &byte in textos(operacion).flatten() {
                    escrito.push(codigos?[usize::from(byte)]?);
                }
            }
            _ => {}
        }
    }
    Some(letras_y_cifras(&escrito))
}

/// Los códigos de una fuente simple que no usa los suyos propios.
fn codigos_de(documento: &Document, fuente: &Dictionary) -> Option<Codigos> {
    let clase = nombre(documento, fuente, b"Subtype")?;
    if !matches!(clase, b"Type1" | b"MMType1" | b"TrueType") || fuente.has(b"ToUnicode") {
        return None;
    }
    let escritos = fuente.get(b"Encoding").ok();
    let escritos = escritos.map_or(&Object::Null, |codigos| resolver(documento, codigos));
    let (base, cambios) = match escritos {
        Object::Dictionary(de) => (
            nombre(documento, de, b"BaseEncoding"),
            lista(documento, de, b"Differences"),
        ),
        otro => (otro.as_name().ok(), [].as_slice()),
    };
    // Más allá de ASCII cada tabla pone otra cosa; estas dos siguen a Unicode desde `¡`.
    let con_acentos = match base {
        None if trae_los_suyos(documento, fuente) => return None,
        None | Some(b"StandardEncoding" | b"MacRomanEncoding") => false,
        Some(b"WinAnsiEncoding" | b"PDFDocEncoding") => true,
        Some(_) => return None,
    };
    let mut codigos = [None; 256];
    for (codigo, letra) in (0..=u8::MAX).zip(&mut codigos) {
        *letra = (codigo.is_ascii() || (con_acentos && codigo > 0xA0)).then_some(codigo.into());
    }
    let mut lugar = 0;
    for cambio in cambios {
        match resolver(documento, cambio) {
            Object::Integer(codigo) => lugar = usize::try_from(*codigo).ok()?,
            Object::Name(nombre) => {
                *codigos.get_mut(lugar)? = letra_de(nombre);
                lugar += 1;
            }
            _ => return None,
        }
    }
    Some(codigos)
}

fn letra_de(nombre: &[u8]) -> Option<char> {
    if let &[una] = nombre {
        return Some(una.into());
    }
    let en = |nombres: &str, primera: u8| {
        let mut nombres = nombres.split(' ');
        let lugar = nombres.position(|uno| uno.as_bytes() == nombre)?;
        Some(char::from(primera + u8::try_from(lugar).ok()?))
    };
    en(CIFRAS, b'0').or_else(|| en(CON_ACENTO, 0xC0))
}

/// Si los códigos de la fuente son los de su propio archivo o los de sus dibujitos.
fn trae_los_suyos(documento: &Document, fuente: &Dictionary) -> bool {
    let familia = nombre(documento, fuente, b"BaseFont").unwrap_or_default();
    let descrita = fuente
        .get(b"FontDescriptor")
        .and_then(|descrita| resolver(documento, descrita).as_dict());
    matches!(familia, b"Symbol" | b"ZapfDingbats")
        || descrita.is_ok_and(|de| {
            [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"]
                .iter()
                .any(|clave| de.has(clave))
        })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use lopdf::dictionary;

    fn letra(extra: Dictionary) -> Object {
        let mut letra = dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        };
        for (clave, valor) in extra {
            letra.set(clave, valor);
        }
        letra.into()
    }

    fn dibujo(letra: Object, contenido: &[u8]) -> Stream {
        let recursos = dictionary! { "Font" => dictionary! { "Helv" => letra } };
        Stream::new(dictionary! { "Resources" => recursos }, contenido.to_vec())
    }

    fn con(clase: &str, valor: Object) -> Dictionary {
        dictionary! { "FT" => clase, "V" => valor }
    }

    fn texto(texto: &str) -> Object {
        Object::string_literal(texto)
    }

    fn perdido(campo: &Dictionary, dibujo: Option<&Stream>, por_redibujar: bool) -> bool {
        se_pierde(&Document::new(), campo, dibujo, por_redibujar)
    }

    #[test]
    fn un_dibujo_sin_letras_no_muestra_el_valor() {
        let casos: [(&[u8], bool); 11] = [
            (b"/Tx BMC EMC", true),
            (b"1 1 1 rg 0 0 9 9 re f /Tx BMC EMC", true),
            (b"BT /Helv 9 Tf () Tj [() 3 <>] TJ ET", true),
            (b"", true),
            (b"BT /Helv 9 Tf (otra) Tj ET", false),
            (b"BT /Helv 9 Tf [3 (h)] TJ ET", false),
            (b"BT /Helv 9 Tf (h) ' ET", false),
            (b"BT /Helv 9 Tf 1 2 (h) \" ET", false),
            (b"/Fm0 Do", false),
            (b"BI /W 1 /H 1 /BPC 8 /CS /G ID x EI", false),
            (b"BT (a medias", false),
        ];
        for (contenido, esperado) in casos {
            let dibujo = dibujo(letra(Dictionary::new()), contenido);
            let caso = String::from_utf8_lossy(contenido);
            for clase in ["Tx", "Ch"] {
                let campo = con(clase, texto("hola"));
                assert_eq!(perdido(&campo, Some(&dibujo), false), esperado, "{caso}");
            }
            let espacio = Object::string_literal(b"\xFE\xFF\x00\x20".to_vec());
            for vacio in [texto(" \t "), espacio, Object::Null] {
                assert!(!perdido(&con("Tx", vacio), Some(&dibujo), true), "{caso}");
            }
        }
    }

    #[test]
    fn cada_nombre_da_su_letra() {
        let letras = |nombres: &str| -> String {
            let nombres = nombres.split(' ');
            nombres
                .map(|uno| letra_de(uno.as_bytes()).unwrap())
                .collect()
        };
        assert_eq!(letras(CIFRAS), "0123456789");
        assert_eq!(letras(CON_ACENTO), ('À'..='ÿ').collect::<String>());
        assert_eq!(letra_de(b"A"), Some('A'));
        assert_eq!(letra_de(b"breve"), None);
    }

    #[test]
    fn si_piden_redibujar_se_compara_lo_escrito_con_el_valor() {
        let acrobat = || {
            let cambios = vec![24.into(), "breve".into(), 173.into(), ".notdef".into()];
            let mas = [
                209.into(),
                "Ntilde".into(),
                241.into(),
                "ntilde".into(),
                48.into(),
                "zero".into(),
                "one".into(),
            ];
            let cambios = [cambios, mas.into()].concat();
            letra(dictionary! { "Encoding" => dictionary! { "Differences" => cambios } })
        };
        let winansi = || letra(dictionary! { "Encoding" => "WinAnsiEncoding" });
        let sola = || letra(Dictionary::new());
        let anio = || Object::string_literal(b"A\xF1o 10".to_vec());
        let casos: [(Object, Object, &[u8], bool); 12] = [
            (texto("Hola mundo"), sola(), b"(Hola ) Tj (mundo) Tj", false),
            (texto("Hola mundo"), acrobat(), b"(odnum aloH) Tj", true),
            (texto("5.25"), sola(), b"(5,25) Tj", false),
            (texto("5.25"), sola(), b"(5,26) Tj", true),
            (anio(), acrobat(), b"[(A\xF1) 2 (o) (10)] TJ", false),
            (anio(), winansi(), b"(Ano 10) Tj", true),
            // No se sabe qué letra es ese código sin una tabla que lo diga.
            (anio(), sola(), b"(A\xF1o) Tj", false),
            (
                texto("hola"),
                letra(dictionary! { "Subtype" => "Type0" }),
                b"(x) Tj",
                false,
            ),
            (
                texto("hola"),
                letra(dictionary! { "BaseFont" => "ZapfDingbats" }),
                b"(4) Tj",
                false,
            ),
            (
                texto("hola"),
                letra(dictionary! { "FontDescriptor" => dictionary! { "FontFile2" => 1 } }),
                b"(x) Tj",
                false,
            ),
            (
                texto("hola"),
                letra(dictionary! { "ToUnicode" => 1 }),
                b"(x) Tj",
                false,
            ),
            (texto("hola"), sola(), b"(x) Tj /Fondo Do", false),
        ];
        for (valor, letra, escrito, esperado) in casos {
            let contenido = [b"BT /Helv 9 Tf ", escrito, b" ET"].concat();
            let dibujo = dibujo(letra, &contenido);
            let mut campo = con("Tx", valor);
            let caso = String::from_utf8_lossy(escrito);
            assert_eq!(perdido(&campo, Some(&dibujo), true), esperado, "{caso}");
            assert!(!perdido(&campo, Some(&dibujo), false), "{caso}");
            campo.set("Ff", CONTRASENA);
            assert!(!perdido(&campo, Some(&dibujo), true), "{caso}");
        }
    }

    #[test]
    fn de_una_lista_vale_lo_que_se_muestra() {
        let opciones = || -> Object {
            vec![
                Object::from(vec![texto("mx"), texto("México")]),
                Object::from(vec![texto("co"), texto("Colombia")]),
                texto("Otro"),
            ]
            .into()
        };
        let casos: [(Object, i64, &[u8], bool); 7] = [
            (texto("co"), DESPLEGABLE, b"(Colombia) Tj", false),
            (texto("co"), DESPLEGABLE, b"(co) Tj", true),
            (texto("co"), DESPLEGABLE, b"(Otro) Tj (Colombia) Tj", true),
            (texto("Otro"), DESPLEGABLE, b"(Otro) Tj", false),
            (texto("co"), 0, b"(Otro) Tj (Colombia) Tj", false),
            (
                vec![texto("co"), texto("Otro")].into(),
                0,
                b"(Otro) Tj (Colombia) Tj",
                false,
            ),
            (
                vec![texto("co"), texto("Otro")].into(),
                0,
                b"(Colombia) Tj",
                true,
            ),
        ];
        for (valor, banderas, escrito, esperado) in casos {
            let contenido = [b"BT /Helv 9 Tf ", escrito, b" ET"].concat();
            let mut campo = con("Ch", valor.clone());
            campo.set("Opt", opciones());
            campo.set("Ff", banderas);
            let dibujo = dibujo(letra(Dictionary::new()), &contenido);
            let caso = String::from_utf8_lossy(escrito);
            assert_eq!(
                perdido(&campo, Some(&dibujo), true),
                esperado,
                "{valor:?} {caso}"
            );
        }
    }

    #[test]
    fn una_casilla_marcada_sin_dibujo_se_avisa() {
        let grupo = |estado: &str| {
            let estados = dictionary! { estado => 1, "Off" => 2 };
            dictionary! { "FT" => "Btn", "V" => "Si", "AP" => dictionary! { "N" => estados } }
        };
        let casos = [
            (dictionary! { "FT" => "Btn", "AS" => "Si" }, true),
            (dictionary! { "FT" => "Btn", "V" => "Si" }, true),
            (
                dictionary! { "FT" => "Btn", "V" => "Si", "AS" => "Off" },
                false,
            ),
            (dictionary! { "FT" => "Btn", "V" => "Off" }, false),
            (dictionary! { "FT" => "Btn" }, false),
            (
                dictionary! { "FT" => "Btn", "AS" => "Si", "Ff" => DE_APRETAR },
                false,
            ),
            (grupo("Si"), true),
            (grupo("No"), false),
        ];
        for (campo, esperado) in casos {
            assert_eq!(perdido(&campo, None, false), esperado, "{campo:?}");
            let dibujo = Stream::new(Dictionary::new(), Vec::new());
            assert!(!perdido(&campo, Some(&dibujo), true), "{campo:?}");
        }
    }
}
