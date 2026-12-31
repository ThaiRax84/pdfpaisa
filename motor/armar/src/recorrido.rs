//! El recorrido completo por las funciones que exporta el módulo: lo que promete PDF Paisa.
use crate::carga::pruebas::{CONTENIDO, HOJA};
use crate::casos::{self, agregar, casos, escribir};
use crate::errores::QUEDO_ALGO;
use crate::{comun, lectura};
use flate2::{Compression, write::ZlibEncoder};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use std::collections::BTreeMap;
use std::io::Write;

type Hojas<'a> = &'a [(usize, usize, i32)];

fn meter(datos: &[u8]) -> (*const u8, usize) {
    let puntero = comun::reservar(datos.len());
    // SAFETY: `reservar` acaba de entregar `datos.len()` bytes en `puntero`.
    unsafe { std::ptr::copy_nonoverlapping(datos.as_ptr(), puntero, datos.len()) };
    (puntero, datos.len())
}

fn abrir(pdf: &[u8]) {
    crate::ESTADO.take();
    assert!(agregar_pdf(pdf) > 0);
}

fn agregar_pdf(pdf: &[u8]) -> i32 {
    crate::pruebas::agregar(pdf)
}

fn pedir(inicio: u32, total: u32, hojas: Hojas) {
    assert!(crate::nueva_salida(inicio, total) >= 0);
    for &(archivo, pagina, giro) in hojas {
        assert!(crate::pagina(archivo, pagina, giro) > 0);
    }
}

fn siguiente() -> Result<Document, i32> {
    let largo = crate::exportar();
    let largo = usize::try_from(largo).map_err(|_| largo)?;
    // SAFETY: `largo` es lo que mide el vector que entrega `salida`.
    let bytes = unsafe { std::slice::from_raw_parts(crate::salida(), largo) };
    Ok(Document::load_mem(bytes).unwrap())
}

fn exportar(pdf: &[u8], hojas: Hojas) -> Result<Document, i32> {
    abrir(pdf);
    pedir(1, hojas.len() as u32, hojas);
    siguiente()
}

/// Lo que sale de la primera hoja, todo lo que dice y si hay dudas.
pub fn exportada(pdf: &[u8]) -> (Document, String, i32) {
    let salida = exportar(pdf, &[(0, 1, 0)]).unwrap();
    let dicho = todo(&salida);
    (salida, dicho, crate::dudas())
}

/// Todo lo que dice un documento, también dentro de sus flujos.
fn todo(documento: &Document) -> String {
    let objetos = documento.objects.values().map(|objeto| {
        let contenido = objeto.as_stream().ok().map(|flujo| {
            let leido = lectura::completo(documento, flujo);
            String::from_utf8_lossy(&leido.unwrap_or((&flujo.content).into())).into_owned()
        });
        format!("{objeto:?} {}", contenido.unwrap_or_default())
    });
    objetos.collect::<Vec<_>>().join("\n")
}

fn pdf(mut documento: Document, hojas: Vec<Dictionary>, mut catalogo: Dictionary) -> Vec<u8> {
    let arbol = documento.new_object_id();
    let hijas: Vec<Object> = hojas
        .into_iter()
        .map(|mut hoja| {
            hoja.set("Type", "Page");
            hoja.set("Parent", arbol);
            documento.add_object(hoja).into()
        })
        .collect();
    let medios = vec![0.into(), 0.into(), 612.into(), 792.into()];
    documento.set_object(
        arbol,
        dictionary! {
            "Type" => "Pages", "Count" => hijas.len() as i64, "Kids" => hijas, "MediaBox" => medios,
        },
    );
    catalogo.set("Type", "Catalog");
    catalogo.set("Pages", arbol);
    let catalogo = documento.add_object(catalogo);
    documento.trailer.set("Root", catalogo);
    let mut bytes = Vec::new();
    documento.save_to(&mut bytes).unwrap();
    bytes
}

fn flujo(documento: &mut Document, de: Dictionary, contenido: &str) -> ObjectId {
    documento.add_object(Stream::new(de, contenido.as_bytes().to_vec()))
}

fn caja() -> Object {
    vec![0.into(), 0.into(), 10.into(), 10.into()].into()
}

fn forma(documento: &mut Document, contenido: &str) -> ObjectId {
    let de = dictionary! { "Subtype" => "Form", "BBox" => caja() };
    flujo(documento, de, contenido)
}

#[test]
fn la_misma_hoja_dos_veces_sale_con_dos_objetos_y_dos_numeros() {
    let mut d = Document::with_version("1.7");
    let contenido = flujo(&mut d, Dictionary::new(), "0 0 9 9 re f");
    let hoja = dictionary! { "Contents" => contenido, "Rotate" => 90 };
    abrir(&pdf(d, vec![hoja], Dictionary::new()));
    pedir(1, 3, &[(0, 1, 0), (0, 1, 180)]);
    pedir(3, 3, &[(0, 1, 0)]);
    assert_eq!(crate::numerar(1, 1, 1, 12.0), 0);

    let salidas = [siguiente().unwrap(), siguiente().unwrap()];

    let hojas: Vec<ObjectId> = salidas[0].page_iter().collect();
    assert_eq!(hojas.len(), 2);
    assert_ne!(hojas[0], hojas[1]);
    let giros = hojas.iter().map(|&hoja| {
        salidas[0]
            .get_dictionary(hoja)
            .unwrap()
            .get(b"Rotate")
            .unwrap()
    });
    assert!(giros.eq([&Object::from(90), &Object::from(270)]));
    let sellos = |documento: &Document, hoja| {
        let contenido = documento.get_page_content(hoja);
        ["1", "2", "3"].map(|numero| {
            // «N de 3» en hexadecimal.
            let sello = format!("<{:02x}2064652033>", numero.as_bytes()[0]);
            String::from_utf8_lossy(&contenido)
                .to_lowercase()
                .contains(&sello)
        })
    };
    assert_eq!(sellos(&salidas[0], hojas[0]), [true, false, false]);
    assert_eq!(sellos(&salidas[0], hojas[1]), [false, true, false]);
    let sola = salidas[1].page_iter().next().unwrap();
    assert_eq!(sellos(&salidas[1], sola), [false, false, true]);
}

/// Dos hojas con la misma foto; la primera, con una nota que trae su dibujo.
fn con_foto_compartida() -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let foto = flujo(&mut d, dictionary! { "Subtype" => "Image" }, "FOTO");
    let sello = forma(&mut d, "SELLO");
    let nota = dictionary! {
        "Subtype" => "Stamp", "Rect" => caja(), "AP" => dictionary! { "N" => sello },
    };
    let nota = d.add_object(nota);
    let mut hoja = |texto: &str, notas: Vec<Object>| {
        dictionary! {
            "Contents" => flujo(&mut d, Dictionary::new(), &format!("/Im Do ({texto}) Tj")),
            "Resources" => dictionary! { "XObject" => dictionary! { "Im" => foto } },
            "Annots" => notas,
        }
    };
    let hojas = vec![hoja("PRIMERA", vec![nota.into()]), hoja("SEGUNDA", vec![])];
    pdf(d, hojas, Dictionary::new())
}

#[test]
fn llevarse_los_contenidos_no_deja_nada_vacio() {
    let bytes = con_foto_compartida();
    let salidas: [Hojas; 4] = [
        &[(0, 1, 0), (0, 1, 90), (0, 2, 0), (0, 1, 0)],
        &[(0, 2, 0)],
        &[(0, 1, 0), (0, 1, 180)],
        &[(0, 2, 0), (0, 1, 0), (0, 1, 0)],
    ];
    let solas = salidas.map(|hojas| todo(&exportar(&bytes, hojas).unwrap()));
    for dicho in &solas {
        assert!(
            dicho.contains("FOTO") && !dicho.contains("\"Length\": 0"),
            "{dicho}"
        );
    }
    assert!(solas[0].contains("SELLO"));
    abrir(&bytes);
    for hojas in salidas {
        pedir(1, 1, hojas);
    }
    for sola in &solas {
        assert_eq!(&todo(&siguiente().unwrap()), sola);
    }
    crate::ESTADO.with_borrow(|estado| assert!(estado.fuentes.iter().all(Option::is_none)));
}

#[test]
fn cada_archivo_se_suelta_con_la_ultima_salida_que_lo_usa() {
    let bytes = con_foto_compartida();
    abrir(&bytes);
    for _ in 0..2 {
        assert_eq!(agregar_pdf(&bytes), 2);
    }
    pedir(1, 1, &[(0, 1, 0), (1, 1, 0)]);
    pedir(1, 1, &[(0, 2, 0)]);
    let vivas = || -> Vec<bool> {
        crate::ESTADO.with_borrow(|estado| estado.fuentes.iter().map(Option::is_some).collect())
    };
    assert_eq!(vivas(), [true; 3]);
    siguiente().unwrap();
    assert_eq!(vivas(), [true, false, false]);
    siguiente().unwrap();
    assert_eq!(vivas(), [false; 3]);
}

#[test]
fn si_una_salida_falla_no_queda_nada_que_recoger() {
    abrir(&con_foto_compartida());
    pedir(1, 1, &[(0, 1, 0)]);
    pedir(1, 1, &[(0, 3, 0)]);
    assert!(siguiente().is_ok());
    assert_eq!(siguiente().err(), Some(crate::errores::SIN_ESA_PAGINA));
    crate::ESTADO.with_borrow(|estado| assert!(estado.lista.is_empty()));
}

#[test]
fn una_hoja_repetida_sale_igual_cada_vez() {
    let mut d = Document::with_version("1.7");
    let notas: Vec<Object> = (0..20)
        .map(|n| {
            let borde = d.add_object(vec![n.into()]);
            let nota = dictionary! { "Subtype" => "Square", "Rect" => caja(), "Border" => borde };
            d.add_object(nota).into()
        })
        .collect();
    let pdf = pdf(
        d,
        vec![dictionary! { "Annots" => notas }],
        Dictionary::new(),
    );
    let objetos = || {
        let hecho = exportar(&pdf, &[(0, 1, 0), (0, 1, 0)]).unwrap();
        format!("{:?}", hecho.objects)
    };
    assert_eq!(objetos(), objetos());
}

/// Dos hojas que comparten recursos; solo la segunda usa la imagen secreta. La primera la arma
/// `usar` con un contenido ilegible y esos recursos.
fn con_ilegible(usar: impl FnOnce(&mut Document, ObjectId, ObjectId) -> Dictionary) -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let secreta = flujo(&mut d, dictionary! { "Subtype" => "Image" }, "SECRETO");
    let recursos = d.add_object(dictionary! { "XObject" => dictionary! { "Im" => secreta } });
    let de = dictionary! {
        "Filter" => "Raro", "Resources" => recursos, "PatternType" => 1, "Subtype" => "Form",
        "BBox" => caja(),
    };
    let ilegible = flujo(&mut d, de, "????");
    let primera = usar(&mut d, ilegible, recursos);
    let contenido = flujo(&mut d, Dictionary::new(), "/Im Do");
    let segunda = dictionary! { "Contents" => contenido, "Resources" => recursos };
    pdf(d, vec![primera, segunda], Dictionary::new())
}

#[test]
fn un_contenido_ilegible_no_arrastra_lo_de_una_hoja_que_no_sale() {
    let que_nombra = |d: &mut Document, clase: &str, objeto: Object| {
        let contenido = flujo(d, Dictionary::new(), "/Uno Do /Uno 9 Tf (a) Tj /Uno scn");
        let recursos = dictionary! { clase => dictionary! { "Uno" => objeto } };
        dictionary! { "Contents" => contenido, "Resources" => recursos }
    };
    let casos = [
        con_ilegible(
            |_, ilegible, recursos| dictionary! { "Contents" => ilegible, "Resources" => recursos },
        ),
        con_ilegible(|d, ilegible, _| que_nombra(d, "XObject", ilegible.into())),
        con_ilegible(|d, ilegible, _| que_nombra(d, "Pattern", ilegible.into())),
        con_ilegible(|_, ilegible, _| {
            let apariencia = dictionary! { "N" => ilegible };
            let nota = dictionary! { "Subtype" => "Stamp", "AP" => apariencia, "Rect" => caja() };
            dictionary! { "Annots" => vec![nota.into()] }
        }),
        con_ilegible(|_, ilegible, _| {
            let apariencia = dictionary! { "N" => ilegible };
            let campo = dictionary! { "Subtype" => "Widget", "AP" => apariencia, "Rect" => caja() };
            dictionary! { "Annots" => vec![campo.into()] }
        }),
        con_ilegible(|d, _, recursos| {
            let glifo = flujo(d, dictionary! { "Filter" => "Raro" }, "????");
            let letra = dictionary! {
                "Subtype" => "Type3", "Resources" => recursos,
                "CharProcs" => dictionary! { "a" => glifo },
            };
            let letra = d.add_object(letra);
            que_nombra(d, "Font", letra.into())
        }),
    ];
    for (caso, pdf) in casos.iter().enumerate() {
        assert_eq!(
            exportar(pdf, &[(0, 1, 0)]).err(),
            Some(QUEDO_ALGO),
            "caso {caso}"
        );
        let completa = exportar(pdf, &[(0, 2, 0), (0, 1, 0)]).unwrap();
        assert!(todo(&completa).contains("SECRETO"), "caso {caso}");
        let otra = exportar(pdf, &[(0, 2, 0)]).unwrap();
        assert!(todo(&otra).contains("SECRETO"), "caso {caso}");
    }
}

#[test]
fn lo_ilegible_que_tampoco_sale_no_detiene_la_exportacion() {
    let pdf = con_ilegible(|d, ilegible, _| {
        let nuevos = dictionary! { "XObject" => dictionary! { "Uno" => ilegible } };
        let contenido = flujo(d, Dictionary::new(), "0 0 9 9 re f");
        dictionary! { "Contents" => contenido, "Resources" => nuevos }
    });
    let salida = exportar(&pdf, &[(0, 1, 0)]).unwrap();
    assert!(!todo(&salida).contains("SECRETO"));
}

#[test]
fn los_campos_llenos_salen_pintados_y_sin_su_nombre_ni_su_valor() {
    let mut d = Document::with_version("1.7");
    let suya = forma(&mut d, "(A LA VISTA) Tj");
    let ajena = forma(&mut d, "(SECRETO) Tj");
    let padre = d.new_object_id();
    let campo = |apariencia: ObjectId, banderas: i64| {
        let apariencia = dictionary! { "N" => apariencia };
        dictionary! {
            "Subtype" => "Widget", "Parent" => padre, "Rect" => caja(), "AP" => apariencia,
            "F" => banderas,
        }
    };
    let visible = d.add_object(campo(suya, 4));
    let oculto = d.add_object(campo(ajena, 2));
    let de_la_otra = d.add_object(campo(ajena, 4));
    d.set_object(
        padre,
        dictionary! {
            "FT" => "Tx", "T" => Object::string_literal("SECRETO-NOMBRE"),
            "V" => Object::string_literal("SECRETO-VALOR"),
            "Kids" => vec![visible.into(), oculto.into(), de_la_otra.into()],
        },
    );
    let contenido = flujo(&mut d, Dictionary::new(), "(la hoja) Tj");
    let primera = dictionary! {
        "Contents" => contenido, "Annots" => vec![visible.into(), oculto.into()],
    };
    let segunda = dictionary! { "Annots" => vec![de_la_otra.into()] };
    let formulario = dictionary! { "Fields" => vec![padre.into()] };
    let pdf = pdf(
        d,
        vec![primera, segunda],
        dictionary! { "AcroForm" => formulario },
    );

    let salida = exportar(&pdf, &[(0, 1, 0)]).unwrap();

    let dicho = todo(&salida);
    assert!(dicho.contains("la hoja") && dicho.contains("A LA VISTA"));
    assert!(
        !dicho.contains("SECRETO") && !dicho.contains("Widget"),
        "{dicho}"
    );
}

#[test]
fn solo_se_compara_el_dibujo_de_los_archivos_que_piden_redibujar() {
    let con_campo = |formulario: Dictionary| {
        let mut d = Document::with_version("1.7");
        let letra = dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier" };
        let de = dictionary! {
            "Subtype" => "Form", "BBox" => caja(),
            "Resources" => dictionary! { "Font" => dictionary! { "F" => letra } },
        };
        let viejo = flujo(&mut d, de, "BT /F 9 Tf (viejo) Tj ET");
        let campo = dictionary! {
            "Subtype" => "Widget", "FT" => "Tx", "V" => Object::string_literal("nuevo"),
            "Rect" => caja(), "AP" => dictionary! { "N" => viejo },
        };
        let hoja = dictionary! { "Annots" => vec![campo.into()] };
        pdf(d, vec![hoja], dictionary! { "AcroForm" => formulario })
    };
    abrir(&con_campo(dictionary! { "NeedAppearances" => true }));
    let sin_pedirlo = con_campo(dictionary! { "NeedAppearances" => false });
    assert_eq!(agregar_pdf(&sin_pedirlo), 1);
    pedir(1, 1, &[(1, 1, 0)]);
    pedir(1, 3, &[(0, 1, 0), (1, 1, 0), (0, 1, 90)]);
    assert!(siguiente().is_ok());
    assert_eq!(crate::campos_sin_dibujo(), 0);
    assert!(siguiente().is_ok());
    assert_eq!(crate::campos_sin_dibujo(), 2);
}

#[test]
fn las_capas_de_las_hojas_que_no_salen_no_dejan_su_nombre() {
    let mut d = Document::with_version("1.7");
    let mut capa = |nombre: &str| {
        d.add_object(dictionary! { "Type" => "OCG", "Name" => Object::string_literal(nombre) })
    };
    let capas = ["visible", "apagada", "SECRETO"].map(&mut capa);
    let hoja = |d: &mut Document, usadas: &[ObjectId]| {
        let suyas: Dictionary = (0..)
            .map(|numero| format!("C{numero}").into_bytes())
            .zip(usadas.iter().map(|&capa| capa.into()))
            .collect();
        let contenido = flujo(d, Dictionary::new(), "/OC /C0 BDC EMC /OC /C1 BDC EMC");
        dictionary! {
            "Contents" => contenido, "Resources" => dictionary! { "Properties" => suyas },
        }
    };
    let hojas = vec![hoja(&mut d, &capas[..2]), hoja(&mut d, &capas[2..])];
    let todas = capas.map(Object::from).to_vec();
    let vista = dictionary! { "OFF" => vec![capas[1].into(), capas[2].into()] };
    let propiedades = dictionary! { "OCGs" => todas, "D" => vista };
    let pdf = pdf(d, hojas, dictionary! { "OCProperties" => propiedades });

    let salida = exportar(&pdf, &[(0, 1, 0)]).unwrap();

    let dicho = todo(&salida);
    assert!(dicho.contains("visible") && dicho.contains("apagada"));
    assert!(!dicho.contains("SECRETO"));
    let catalogo = salida.catalog().unwrap();
    let propiedades = catalogo.get(b"OCProperties").unwrap().as_dict().unwrap();
    assert_eq!(
        propiedades.get(b"OCGs").unwrap().as_array().unwrap().len(),
        2
    );
    let vista = propiedades.get(b"D").unwrap().as_dict().unwrap();
    assert_eq!(vista.get(b"OFF").unwrap().as_array().unwrap().len(), 1);
}

#[test]
fn los_sellos_quedan_encima_de_los_campos_pintados() {
    let mut d = Document::with_version("1.7");
    let suya = forma(&mut d, "(CAMPO) Tj");
    let apariencia = dictionary! { "N" => suya };
    let campo = dictionary! { "Subtype" => "Widget", "Rect" => caja(), "AP" => apariencia };
    let hoja = dictionary! { "Annots" => vec![campo.into()] };
    abrir(&pdf(d, vec![hoja], Dictionary::new()));
    pedir(1, 1, &[(0, 1, 0)]);
    let (puntero, largo) = meter(b"COPIA");
    assert_eq!(crate::marcar(puntero, largo, 40.0, 0.2), 0);
    let salida = siguiente().unwrap();

    let hoja = salida.page_iter().next().unwrap();
    let contenido = String::from_utf8(salida.get_page_content(hoja)).unwrap();
    let campo = contenido.find("/PaisaCampo Do").unwrap();
    let marca = contenido.to_lowercase().find("<434f504941>").unwrap();
    assert!(campo < marca, "{contenido}");
}

#[test]
fn una_propiedad_que_es_metadatos_sale_vacia_y_sin_datos() {
    let mut d = Document::with_version("1.7");
    let de = dictionary! { "Type" => "Metadata", "Subtype" => "XML" };
    let suelta = flujo(&mut d, de.clone(), "SECRETO");
    let mut con_datos = de;
    con_datos.set("Metadata", suelta);
    let propiedades = dictionary! { "MC0" => con_datos, "MC1" => suelta };
    let contenido = flujo(
        &mut d,
        Dictionary::new(),
        "/A /MC0 BDC EMC /A /MC1 BDC (hoja) Tj EMC",
    );
    let recursos = dictionary! { "Properties" => propiedades };
    let hoja = dictionary! { "Contents" => contenido, "Resources" => recursos };
    let salida = exportar(&pdf(d, vec![hoja], Dictionary::new()), &[(0, 1, 0)]).unwrap();
    let dicho = todo(&salida);
    assert!(dicho.contains("MC0") && dicho.contains("(hoja)"), "{dicho}");
    assert!(
        !dicho.contains("SECRETO") && !dicho.contains("Metadata"),
        "{dicho}"
    );
}

#[test]
fn una_nota_borrada_y_todavia_citada_no_vuelve_aunque_se_rehaga_el_indice() {
    let nota = "5 0 obj\n<< /Subtype /Text /Rect [0 0 9 9] /Contents (SECRETO) >>\nendobj\n";
    let antes = escribir(&[HOJA[0], HOJA[1], HOJA[2], CONTENIDO, nota]);
    let con_nota = exportar(antes.as_bytes(), &[(0, 1, 0)]).unwrap();
    assert!(todo(&con_nota).contains("SECRETO"));
    let borrada = agregar(&antes, &[], &[5], "");
    let lugar = format!("{:010} 00000 n", antes.find(CONTENIDO).unwrap());
    for pdf in [
        borrada.clone(),
        borrada.replace(&lugar, "0000000003 00000 n"),
    ] {
        let dicho = todo(&exportar(pdf.as_bytes(), &[(0, 1, 0)]).unwrap());
        assert!(dicho.contains("(uno)"), "{dicho}");
        assert!(!dicho.contains("SECRETO"), "{dicho}");
    }
}

#[test]
fn una_nota_sin_su_dibujo_da_dudas_si_algun_visor_la_pinta() {
    let dudas = |clase: &str, demas: &dyn Fn(&mut Document) -> Dictionary| {
        let mut d = Document::with_version("1.7");
        let mut nota = demas(&mut d);
        nota.set("Subtype", clase);
        nota.set("Rect", caja());
        let hojas = vec![
            dictionary! { "Annots" => vec![nota.into()] },
            Dictionary::new(),
        ];
        let pdf = pdf(d, hojas, Dictionary::new());
        let hechas = [1, 2].map(|hoja| {
            exportar(&pdf, &[(0, hoja, 0)]).unwrap();
            crate::dudas()
        });
        exportar(&pdf, &[(0, 1, 0), (0, 2, 0)]).unwrap();
        assert_eq!(crate::dudas(), hechas[0], "las dos juntas");
        hechas
    };
    let sin_nada = |_: &mut Document| Dictionary::new();
    let clases = "Highlight Underline StrikeOut Squiggly Square Circle Ink Line Polygon PolyLine FreeText Text";
    for clase in clases.split(' ') {
        assert_eq!(dudas(clase, &sin_nada), [1, 0], "{clase}");
        let con_dibujo =
            |d: &mut Document| dictionary! { "AP" => dictionary! { "N" => forma(d, "f") } };
        assert_eq!(dudas(clase, &con_dibujo), [0, 0], "{clase}");
    }
    for clase in ["Link", "Popup", "Stamp", "Caret", "Watermark"] {
        assert_eq!(dudas(clase, &sin_nada), [0, 0], "{clase}");
    }
    for (banderas, espera) in [(2, 0), (32, 0), (4, 1), (1, 1)] {
        let con_banderas = |_: &mut Document| dictionary! { "F" => banderas };
        assert_eq!(dudas("Square", &con_banderas), [espera, 0], "{banderas}");
    }
    let casos: [(&dyn Fn(ObjectId) -> Dictionary, i32); 6] = [
        (
            &|uno| dictionary! { "AS" => "Uno", "AP" => dictionary! { "N" => dictionary! { "Uno" => uno } } },
            0,
        ),
        (
            &|uno| dictionary! { "AS" => "Dos", "AP" => dictionary! { "N" => dictionary! { "Uno" => uno } } },
            1,
        ),
        (
            &|uno| dictionary! { "AP" => dictionary! { "N" => dictionary! { "Uno" => uno } } },
            1,
        ),
        (
            &|uno| dictionary! { "AS" => "Dos", "AP" => dictionary! { "N" => dictionary! { "Off" => uno } } },
            0,
        ),
        (&|uno| dictionary! { "AP" => dictionary! { "D" => uno } }, 1),
        (
            &|_| dictionary! { "AP" => dictionary! { "N" => Object::Null } },
            1,
        ),
    ];
    for (numero, (nota, espera)) in casos.into_iter().enumerate() {
        let con_estados = |d: &mut Document| nota(forma(d, "f"));
        assert_eq!(dudas("Text", &con_estados), [espera, 0], "{numero}");
    }
}

#[test]
fn si_una_hoja_no_se_puede_juntar_las_demas_salen_limpias() {
    for al_reves in [false, true] {
        let mut d = Document::with_version("1.7");
        let mut hoja = |partes: [&str; 2]| {
            let contenidos = partes.map(|parte| flujo(&mut d, Dictionary::new(), parte).into());
            dictionary! { "Contents" => contenidos.to_vec() }
        };
        let buena = hoja(["/P <</MCID 0 /Autor (SECRETO)", ">> BDC 0 0 9 9 re f EMC"]);
        let mala = hoja(["/P <</MCID 0", ">> BDC (abierto"]);
        let hojas = if al_reves {
            vec![mala, buena]
        } else {
            vec![buena, mala]
        };
        let salida = exportar(&pdf(d, hojas, Dictionary::new()), &[(0, 1, 0), (0, 2, 0)]).unwrap();
        let hecho = todo(&salida);
        assert!(!hecho.contains("SECRETO"), "{hecho}");
        assert!(
            hecho.contains("9 9 re f") && hecho.contains("(abierto"),
            "{hecho}"
        );
        assert_eq!(crate::dudas(), 1);
    }
}

#[test]
fn un_diccionario_abierto_en_miles_de_contenidos_no_crece_sin_tope() {
    for (partes, espacios) in [(4_000, 100), (300, 1_000_000)] {
        let mut d = Document::with_version("1.7");
        let abre = flujo(&mut d, Dictionary::new(), "/P <</T (a)");
        let nada = flujo(&mut d, Dictionary::new(), &" ".repeat(espacios));
        let cierra = flujo(&mut d, Dictionary::new(), ">> BDC EMC 0 0 9 9 re f");
        let mut contenidos: Vec<Object> = vec![nada.into(); partes];
        contenidos.insert(0, abre.into());
        contenidos.push(cierra.into());
        let hojas = (0..9).map(|_| dictionary! { "Contents" => contenidos.clone() });
        let pdf = pdf(d, hojas.collect(), Dictionary::new());
        let inicio = std::time::Instant::now();
        let salida = exportar(&pdf, &[(0, 1, 0), (0, 2, 0), (0, 9, 0)]).unwrap();
        assert!(inicio.elapsed().as_secs() < 20, "{:?}", inicio.elapsed());
        assert!(todo(&salida).contains("9 9 re f"));
        assert_eq!(crate::dudas(), 1);
    }
}

#[test]
fn un_contenido_que_sigue_a_muchos_distintos_no_se_repite_sin_tope() {
    for (veces, espera) in [(300, 1), (3, 0)] {
        let mut d = Document::with_version("1.7");
        let grande = ">> BDC EMC ".to_owned() + &"0 0 9 9 re f\n".repeat(9_000);
        let grande = flujo(&mut d, Dictionary::new(), &grande);
        let mut contenidos = Vec::new();
        for numero in 0..veces {
            let abre = flujo(&mut d, Dictionary::new(), &format!("/P <</MCID {numero}"));
            contenidos.extend([abre.into(), grande.into()]);
        }
        let hoja = dictionary! { "Contents" => contenidos };
        let salida = exportar(&pdf(d, vec![hoja], Dictionary::new()), &[(0, 1, 0)]).unwrap();
        let flujos = salida
            .objects
            .values()
            .filter_map(|uno| uno.as_stream().ok());
        let largo: usize = flujos
            .filter_map(|uno| Some(lectura::completo(&salida, uno)?.len()))
            .sum();
        assert!(largo < 10 << 20, "{largo}");
        assert_eq!(crate::dudas(), espera);
    }
}

#[test]
fn un_contenido_grande_que_comparten_las_hojas_se_junta_una_vez() {
    let mut d = Document::with_version("1.7");
    let grande = "0 0 9 9 re f\n".repeat(9_000) + "/P <</MCID 0 /T (SECRETO)";
    let grande = flujo(&mut d, Dictionary::new(), &grande);
    let hojas: Vec<Dictionary> = (0..50)
        .map(|numero| {
            let cierre = format!(">> BDC ({numero}) Tj EMC");
            let cierre = flujo(&mut d, Dictionary::new(), &cierre);
            dictionary! { "Contents" => vec![grande.into(), cierre.into()] }
        })
        .collect();
    let pedidas: Vec<_> = (1..=50).map(|numero| (0, numero, 0)).collect();
    let salida = exportar(&pdf(d, hojas, Dictionary::new()), &pedidas).unwrap();
    let grandes = salida
        .objects
        .values()
        .filter_map(|uno| uno.as_stream().ok());
    let grandes =
        grandes.filter(|uno| lectura::completo(&salida, uno).is_some_and(|de| de.len() > 99_999));
    assert_eq!(grandes.count(), 1);
    assert!(!todo(&salida).contains("SECRETO"));
    assert_eq!(crate::dudas(), 0);
}

#[test]
fn una_imagen_incrustada_que_se_escribe_de_nuevo_no_lleva_lo_que_no_sale() {
    // Lleva algo después de su final, y por eso se escribe otra vez.
    let mut contenido =
        b"BI /W 1 /H 1 /BPC 8 /CS /G /F /RL /T (SECRETO) /DP <</K 0 /S /SECRETO>> ID ".to_vec();
    contenido.extend_from_slice(b"\x00a\x80SECRETO\nEI Q");
    let mut d = Document::with_version("1.7");
    let contenido = d.add_object(Stream::new(Dictionary::new(), contenido));
    let hoja = dictionary! { "Contents" => contenido };
    let salida = exportar(&pdf(d, vec![hoja], Dictionary::new()), &[(0, 1, 0)]).unwrap();
    let hecho = todo(&salida);
    assert!(
        hecho.contains("BI") && !hecho.contains("SECRETO"),
        "{hecho}"
    );
}

#[test]
fn las_capas_nacen_apagadas_aunque_se_diga_en_otro_objeto() {
    for base in ["/OFF", "7 0 R"] {
        let catalogo = format!(
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R 6 0 R] /D << /BaseState {base} /ON [6 0 R] >> >> >>\nendobj\n"
        );
        let hoja = HOJA[2].replace(
            "/Annots [5 0 R]",
            "/Resources << /Properties << /A 5 0 R /B 6 0 R >> >>",
        );
        let usa = "/OC /A BDC EMC /OC /B BDC EMC";
        let usa = format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{usa}\nendstream\nendobj\n",
            usa.len()
        );
        let capa =
            |numero, nombre| format!("{numero} 0 obj\n<< /Type /OCG /Name ({nombre}) >>\nendobj\n");
        let pdf = escribir(&[
            &catalogo,
            HOJA[1],
            &hoja,
            &usa,
            &capa(5, "a"),
            &capa(6, "b"),
            "7 0 obj\n/OFF\nendobj\n",
        ]);
        let salida = exportar(pdf.as_bytes(), &[(0, 1, 0)]).unwrap();
        let capas = salida
            .get_dict_in_dict(salida.catalog().unwrap(), b"OCProperties")
            .unwrap();
        let vista = salida.get_dict_in_dict(capas, b"D").unwrap();
        let apagadas = vista.get(b"OFF").unwrap().as_array().unwrap();
        assert_eq!(apagadas.len(), 1, "{base}");
        let apagada = salida
            .get_dictionary(apagadas[0].as_reference().unwrap())
            .unwrap();
        assert_eq!(
            apagada.get(b"Name").unwrap().as_str().unwrap(),
            b"a",
            "{base}"
        );
    }
}

#[test]
fn un_contenido_de_hoja_con_sus_propios_recursos_da_dudas() {
    for (suyos, espera) in [
        ("", 0),
        ("/Resources << >>", 0),
        ("/Resources null", 0),
        ("/Resources << /Font << /F << >> >> >>", 1),
        ("/Resources 5 0 R", 1),
    ] {
        let contenido = format!("4 0 obj\n<< {suyos} /Length 1 >>\nstream\nq\nendstream\nendobj\n");
        let aparte = "5 0 obj\n<< /Font << /F << >> >> >>\nendobj\n";
        let pdf = escribir(&[HOJA[0], HOJA[1], HOJA[2], &contenido, aparte]);
        exportar(pdf.as_bytes(), &[(0, 1, 0)]).unwrap();
        assert_eq!(crate::dudas(), espera, "{suyos}");
    }
}

#[test]
fn una_marca_partida_entre_dos_contenidos_se_limpia_y_no_da_dudas() {
    let hacer = |partes: [&str; 3]| {
        let mut d = Document::with_version("1.7");
        let contenidos = partes.map(|parte| flujo(&mut d, Dictionary::new(), parte).into());
        let hoja = dictionary! { "Contents" => contenidos.to_vec() };
        let otra = dictionary! { "Contents" => contenidos.to_vec() };
        let pdf = pdf(d, vec![hoja, otra], Dictionary::new());
        let salida = exportar(&pdf, &[(0, 1, 0), (0, 2, 0)]).unwrap();
        (todo(&salida), crate::dudas())
    };
    for (partes, espera) in [
        (
            ["q /P <<", "/T (SECRETO) /MCID 7 >> BDC (uno) Tj", "EMC Q"],
            0,
        ),
        (
            ["q /P <</MCID 7", "/T (SECRETO)", ">> BDC (uno) Tj EMC Q"],
            0,
        ),
        (
            [
                "q /P <</MCID 7 /T",
                "(SECRETO)>> BDC (uno) Tj",
                "% SECRETO\nEMC Q",
            ],
            0,
        ),
        (["q /P <</MCID", "7>> BDC (uno) Tj", "EMC Q"], 0),
    ] {
        let (hecho, dudas) = hacer(partes);
        assert!(!hecho.contains("SECRETO"), "{partes:?}\n{hecho}");
        assert!(
            hecho.contains("(uno) Tj") && hecho.contains("/MCID"),
            "{partes:?}\n{hecho}"
        );
        assert_eq!(dudas, espera, "{partes:?}\n{hecho}");
        // Las dos hojas comparten el que se juntó.
        assert_eq!(hecho.matches("(uno) Tj").count(), 1, "{partes:?}\n{hecho}");
    }
    // Lo que no se cierra nunca, o con un texto también partido, se queda como estaba.
    for partes in [
        ["q /P <</MCID 7", "/T (a)", "(uno) Tj"],
        ["q /P <</MCID 7", ">> BDC (u", "no) Tj EMC Q"],
        [
            "q /P <</MCID 7",
            ">> BDC (uno) Tj % nota",
            "(dos) Tj\nEMC Q",
        ],
    ] {
        assert_eq!(hacer(partes).1, 1, "{partes:?}");
    }
}

#[test]
fn una_nota_con_un_dibujo_que_hayro_no_encuentra_da_dudas() {
    let forma = |resto: &str| {
        format!("6 0 obj\n<< /Subtype /Form {resto} /Length 1 >>\nstream\nf\nendstream\nendobj\n")
    };
    let buena = forma("/BBox [0 0 9 9]");
    let casos = [
        ("/AP << /N 6 0 R >>", &buena, 0),
        ("/AP << /N << /Off 6 0 R >> >>", &buena, 0),
        ("/AP 7 0 R", &buena, 0),
        ("/AP 8 0 R", &buena, 1),
        ("/AP << /N 9 0 R >>", &buena, 1),
        ("/AP << /N << /Off 9 0 R >> >>", &buena, 1),
        ("/AP << /N 6 0 R >>", &forma("/BBox [10 0 R 0 9 9]"), 0),
        ("/AP << /N 6 0 R >>", &forma(""), 1),
        ("/AP << /N << /Off 6 0 R >> >>", &forma(""), 1),
        ("/AP << /N 6 0 R >>", &forma("/BBox [0 0 9]"), 1),
        ("/AP << /N 6 0 R >>", &forma("/BBox 11 0 R"), 0),
        ("/AP << /N 6 0 R >>", &forma("/BBox 12 0 R"), 1),
        (
            "/AS /On /AP << /N << /On 6 0 R /Off 13 0 R >> >>",
            &forma(""),
            1,
        ),
        (
            "/AS /On /AP << /N << /On null /Off 13 0 R >> >>",
            &forma(""),
            0,
        ),
        // Un estado que no es un dibujo no sale.
        (
            "/AS /On /AP << /N << /On 5 0 R /Off 13 0 R >> >>",
            &forma(""),
            1,
        ),
        ("/AP << /N 6 0 R >>", &forma("/BBox [0 0 9 /A]"), 1),
    ];
    let hoja = HOJA[2].replace("/Type /Page", "/Type /Page /Annots [5 0 R]");
    assert_ne!(hoja, HOJA[2]);
    for (dibujo, forma, espera) in casos {
        let nota = format!("5 0 obj\n<< /Subtype /Square /Rect [0 0 9 9] {dibujo} >>\nendobj\n");
        let pdf = escribir(&[
            HOJA[0],
            HOJA[1],
            &hoja,
            CONTENIDO,
            &nota,
            forma,
            "7 0 obj\n<< /N 6 0 R >>\nendobj\n",
            "8 0 obj\n7 0 R\nendobj\n",
            "9 0 obj\n6 0 R\nendobj\n",
            "10 0 obj\n0\nendobj\n",
            "11 0 obj\n[0 0 9 9]\nendobj\n",
            "12 0 obj\n11 0 R\nendobj\n",
            &buena.replace("6 0 obj", "13 0 obj"),
        ]);
        exportar(pdf.as_bytes(), &[(0, 1, 0)]).unwrap();
        assert_eq!(crate::dudas(), espera, "{dibujo} {forma}");
    }
}

#[test]
fn avisa_de_lo_que_no_se_pudo_leer_y_de_lo_que_falta() {
    let caso = |armar: &dyn Fn(&mut Document) -> Dictionary| {
        let mut d = Document::with_version("1.7");
        let hoja = armar(&mut d);
        exportar(&pdf(d, vec![hoja], Dictionary::new()), &[(0, 1, 0)]).unwrap();
        crate::dudas()
    };
    let con_forma = |d: &mut Document, forma: ObjectId| {
        let contenido = flujo(d, Dictionary::new(), "/Uno Do");
        let recursos = dictionary! { "XObject" => dictionary! { "Uno" => forma } };
        dictionary! { "Contents" => contenido, "Resources" => recursos }
    };
    let comprimido = || dictionary! { "Filter" => "FlateDecode" };
    let sin_dudas: [&dyn Fn(&mut Document) -> Dictionary; 4] = [
        &|_| Dictionary::new(),
        &|d| dictionary! { "Contents" => flujo(d, Dictionary::new(), "0 0 9 9 re f") },
        &|d| {
            let mut vacio = Stream::new(Dictionary::new(), vec![b' '; 99]);
            vacio.compress().unwrap();
            dictionary! { "Contents" => d.add_object(vacio) }
        },
        &|d| {
            let buena = forma(d, "f");
            con_forma(d, buena)
        },
    ];
    for (numero, armar) in sin_dudas.into_iter().enumerate() {
        assert_eq!(caso(armar), 0, "sin dudas {numero}");
    }
    let con_dudas: [&dyn Fn(&mut Document) -> Dictionary; 7] = [
        &|d| dictionary! { "Contents" => flujo(d, comprimido(), "esto no es zlib") },
        &|d| dictionary! { "Contents" => flujo(d, dictionary! { "Filter" => "Raro" }, "??") },
        &|_| dictionary! { "Contents" => (99, 0) },
        &|d| dictionary! { "Contents" => d.add_object(dictionary! { "Length" => 9 }) },
        &|d| con_forma(d, (99, 0)),
        &|d| {
            let mal_escrita = d.add_object(dictionary! { "Subtype" => "Form", "Length" => 9 });
            con_forma(d, mal_escrita)
        },
        &|d| {
            let de = dictionary! { "Subtype" => "Form", "BBox" => caja(), "Filter" => "Raro" };
            let ilegible = flujo(d, de, "??");
            con_forma(d, ilegible)
        },
    ];
    for (numero, armar) in con_dudas.into_iter().enumerate() {
        assert_eq!(caso(armar), 1, "con dudas {numero}");
    }
}

#[test]
fn lo_que_no_sale_a_proposito_no_da_dudas_y_los_avisos_se_reinician() {
    let mut d = Document::with_version("1.7");
    let otra = d.new_object_id();
    let contenido = flujo(&mut d, Dictionary::new(), "/A /MC0 BDC EMC");
    let recursos = dictionary! { "Properties" => dictionary! { "MC0" => otra } };
    d.set_object(otra, dictionary! { "Type" => "Page" });
    let sin_dibujo = dictionary! {
        "Subtype" => "Widget", "FT" => "Tx", "V" => Object::string_literal("hola"),
        "Rect" => caja(),
    };
    let primera = dictionary! {
        "Contents" => contenido, "Resources" => recursos, "Annots" => vec![sin_dibujo.into()],
    };
    let segunda = dictionary! { "Contents" => (99, 0) };
    abrir(&pdf(d, vec![primera, segunda], Dictionary::new()));
    let casos: [(Hojas, _); 4] = [
        (&[(0, 1, 0)], (0, 1)),
        (&[(0, 2, 0)], (1, 0)),
        (&[(0, 1, 0), (0, 2, 0)], (1, 1)),
        (&[(0, 1, 0)], (0, 1)),
    ];
    for (hojas, _) in casos {
        pedir(1, 1, hojas);
    }
    for (_, avisos) in casos {
        siguiente().unwrap();
        assert_eq!((crate::dudas(), crate::campos_sin_dibujo()), avisos);
    }
}

/// Dos hojas; la primera usa el flujo que se da y la segunda, otro que está justo después.
fn con_primer_flujo(flujo: &str) -> String {
    let hijas = HOJA[1].replace("[3 0 R] /Count 1", "[3 0 R 6 0 R] /Count 2");
    let segunda = HOJA[2]
        .replace("3 0 obj", "6 0 obj")
        .replace("4 0 R", "7 0 R");
    escribir(&[HOJA[0], &hijas, HOJA[2], flujo, SEGUNDO_FLUJO, &segunda])
}

const SEGUNDO_FLUJO: &str = "7 0 obj\n<< /Length 11 >>\nstream\n(SECRETO)Tj\nendstream\nendobj\n";

#[test]
fn un_flujo_sin_final_no_se_lleva_el_de_la_hoja_que_no_sale() {
    let hasta_el_otro = "(uno)Tj\n".len() + SEGUNDO_FLUJO.find("\nendstream").unwrap();
    let largos = [
        "".to_string(),
        "999".to_string(),
        hasta_el_otro.to_string(),
        format!("{hasta_el_otro}.0"),
    ];
    for (largo, sigue) in largos
        .iter()
        .flat_map(|largo| [(largo, "\n"), (largo, " ")])
    {
        let flujo = format!("4 0 obj\n<< /Length {largo} >>\nstream\n(uno)Tj{sigue}");
        let con_indice = con_primer_flujo(&flujo);
        let sin_indice = con_indice.replace("startxref", "startxxxx");
        // Sin índice, un largo que llega a un final no se puede desmentir: solo se avisa.
        let se_separan = [true, !largo.starts_with(&hasta_el_otro.to_string())];
        for (pdf, se_separan) in [con_indice, sin_indice].iter().zip(se_separan) {
            let dicho = todo(&exportar(pdf.as_bytes(), &[(0, 1, 0)]).unwrap());
            assert!(dicho.contains("(uno)Tj"), "{flujo}\n{dicho}");
            assert_eq!(crate::dudas(), 1, "{flujo}");
            assert_eq!(dicho.contains("SECRETO"), !se_separan, "{flujo}\n{dicho}");
            exportar(pdf.as_bytes(), &[(0, 2, 0)]).unwrap();
            assert_eq!(crate::dudas(), i32::from(!se_separan), "{flujo}");
        }
    }
}

#[test]
fn un_flujo_con_su_largo_sigue_entero_aunque_traiga_otro_objeto() {
    let dentro = "(uno)Tj (\nendobj\n7 0 obj << >> stream\nendstream endobj\n)Tj (dos)Tj";
    let largo = dentro.len();
    let casos = [
        format!("4 0 obj\n<< /Length {largo} >>\nstream\n{dentro}\nendstream\nendobj\n"),
        format!(
            "4 0 obj\n<< /Length 5 0 R >>\nstream\r\n{dentro}\r\nendstream\nendobj\n5 0 obj\n{largo}\nendobj\n"
        ),
    ];
    for flujo in casos {
        let con_indice = con_primer_flujo(&flujo);
        for pdf in [con_indice.replace("startxref", "startxxxx"), con_indice] {
            let dicho = todo(&exportar(pdf.as_bytes(), &[(0, 1, 0)]).unwrap());
            assert!(dicho.contains(dentro), "{dicho}");
            assert_eq!(crate::dudas(), 0, "{flujo}");
        }
    }
}

#[test]
fn lo_que_sigue_al_final_de_los_datos_de_un_flujo_no_sale() {
    let con_cola = |datos: &str| {
        let mut flujo = Stream::new(Dictionary::new(), datos.repeat(20).into_bytes());
        flujo.compress().unwrap();
        flujo.set_content([&flujo.content, &b"\nSECRETO"[..]].concat());
        flujo
    };
    let segmento = |tipo, datos: &[u8]| {
        let largo = datos.len() as u8;
        [&[0, 0, 0, tipo, tipo, 0, 1, 0, 0, 0, largo], datos].concat()
    };
    let mut d = Document::with_version("1.7");
    let mut foto = con_cola("VISIBLE-FOTO ");
    foto.dict.set("Subtype", "Image");
    let foto = d.add_object(foto);
    let compartido = [segmento(0, b"VISIBLE-SIMBOLOS"), segmento(62, b"SECRETO")];
    let compartido = d.add_object(Stream::new(Dictionary::new(), compartido.concat()));
    let de = dictionary! {
        "Subtype" => "Image", "Filter" => "JBIG2Decode",
        "DecodeParms" => dictionary! { "JBIG2Globals" => compartido },
    };
    let otra = d.add_object(Stream::new(de, segmento(48, b"VISIBLE-OTRA")));
    let contenido = d.add_object(con_cola("/Una Do /Otra Do (VISIBLE-CONTENIDO) Tj\n"));
    let recursos = dictionary! { "XObject" => dictionary! { "Una" => foto, "Otra" => otra } };
    let hoja = dictionary! { "Contents" => contenido, "Resources" => recursos };

    let hecho = exportar(&pdf(d, vec![hoja], Dictionary::new()), &[(0, 1, 0)]).unwrap();

    let crudos: Vec<&[u8]> = hecho
        .objects
        .values()
        .filter_map(|objeto| Some(objeto.as_stream().ok()?.content.as_slice()))
        .collect();
    let dicho = todo(&hecho);
    assert!(!lectura::contiene(&crudos.concat(), b"SECRETO"));
    for visible in ["FOTO", "SIMBOLOS", "OTRA", "CONTENIDO"] {
        assert!(dicho.contains(&format!("VISIBLE-{visible}")), "{visible}");
    }
    assert_eq!(crate::dudas(), 0);
}

#[test]
fn los_glifos_que_solo_escribe_la_hoja_quitada_no_salen() {
    for aparte in [true, false] {
        let mut d = Document::with_version("1.7");
        let foto = flujo(&mut d, dictionary! { "Subtype" => "Image" }, "SECRETO-FOTO");
        let suyos = dictionary! { "XObject" => dictionary! { "Im" => foto } };
        let visible = flujo(&mut d, Dictionary::new(), "0 0 9 9 re f (VISIBLE) x");
        let secreto = flujo(&mut d, Dictionary::new(), "/Im Do (SECRETO) x");
        let codigos = vec![65.into(), "visible".into(), "SECRETO-NOMBRE".into()];
        let letra = dictionary! {
            "Type" => "Font", "Subtype" => "Type3", "Resources" => suyos,
            "CharProcs" => dictionary! { "visible" => visible, "SECRETO-NOMBRE" => secreto },
            "Encoding" => dictionary! { "Differences" => codigos },
        };
        let letra = if aparte {
            d.add_object(letra).into()
        } else {
            Object::from(letra)
        };
        let recursos = d.add_object(dictionary! { "Font" => dictionary! { "F" => letra } });
        let mut hoja = |texto: &str| {
            let contenido = flujo(&mut d, Dictionary::new(), &format!("/F 9 Tf ({texto}) Tj"));
            dictionary! { "Contents" => contenido, "Resources" => recursos }
        };
        let hojas = vec![hoja("A"), hoja("B")];
        let pdf = pdf(d, hojas, Dictionary::new());

        let dicho = todo(&exportar(&pdf, &[(0, 1, 0)]).unwrap());
        assert_eq!(crate::dudas(), 0);
        assert!(
            dicho.contains("VISIBLE") && !dicho.contains("SECRETO"),
            "{dicho}"
        );
        let dicho = todo(&exportar(&pdf, &[(0, 2, 0)]).unwrap());
        assert!(
            dicho.contains("SECRETO-FOTO") && !dicho.contains("VISIBLE"),
            "{dicho}"
        );
    }
}

/// Dos hojas; la primera dibuja una foto y la segunda, otra. `nodo` va en el nodo de las hojas,
/// `primera` en la primera y `suelto` es el objeto 9. El 10 está entre las notas de la segunda.
fn con_dos_fotos(nodo: &str, primera: &str, suelto: &str) -> Vec<u8> {
    let foto = |numero, dice: &str| {
        let largo = dice.len();
        format!(
            "{numero} 0 obj\n<< /Subtype /Image /Length {largo} >>\nstream\n{dice}\nendstream\nendobj\n"
        )
    };
    let dibuja = |numero, nombre| {
        format!("{numero} 0 obj\n<< /Length 7 >>\nstream\n/{nombre} Do\nendstream\nendobj\n")
    };
    let partes = [
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".into(),
        format!("2 0 obj\n<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 /MediaBox [0 0 99 99] {nodo} >>\nendobj\n"),
        format!("3 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 4 0 R {primera} >>\nendobj\n"),
        dibuja(4, "Una"),
        "5 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 6 0 R /Resources 2 0 R /Annots [10 0 R] >>\nendobj\n".into(),
        dibuja(6, "Dos"),
        foto(7, "FOTO"),
        foto(8, "SECRETO"),
        format!("9 0 obj\n{suelto}\nendobj\n"),
        foto(10, "NOTA"),
    ];
    escribir(&partes.each_ref().map(String::as_str)).into_bytes()
}

const LAS_DOS_FOTOS: &str = "/XObject << /Una 7 0 R /Dos 8 0 R /Resources 2 0 R >>";

#[test]
fn unos_recursos_escritos_en_el_arbol_de_paginas_salen_con_su_hoja() {
    let en_la_hoja = format!("/Resources 3 0 R {LAS_DOS_FOTOS}");
    let forma = "<< /Subtype /Form /BBox [0 0 9 9] /Resources 2 0 R /Length 7 >>\nstream\n/Una Do\nendstream";
    let de_una_forma = "/Resources << /XObject << /Una 9 0 R >> >>";
    for (nodo, primera, suelto) in [
        (LAS_DOS_FOTOS, "/Resources 2 0 R", "null"),
        ("", en_la_hoja.as_str(), "null"),
        (LAS_DOS_FOTOS, de_una_forma, forma),
    ] {
        let hecho = exportar(&con_dos_fotos(nodo, primera, suelto), &[(0, 1, 0)]).unwrap();
        let dicho = todo(&hecho);
        assert!(dicho.contains("FOTO"), "{primera}\n{dicho}");
        assert!(!dicho.contains("SECRETO"), "{primera}\n{dicho}");
        assert_eq!(crate::dudas(), 0, "{primera}");
    }
}

const JPG_LIMPIO: &[u8] = b"\xFF\xD8\xFF\xC0\0\x0B\x08\0\x01\0\x01\x01\x01\x11\0\xFF\xDA\0\x08\x01\x01\0\0\x3F\0VISIBLE\xFF\xD9";

/// Con un comentario dentro y algo más después de su fin.
fn jpg_con_secretos() -> Vec<u8> {
    let (inicio, resto) = JPG_LIMPIO.split_at(2);
    [inicio, b"\xFF\xFE\0\x09SECRETO", resto, b"SECRETO"].concat()
}

fn incrustada(filtro: &str, datos: &[u8]) -> Vec<u8> {
    let antes = format!("q 9 0 0 9 0 0 cm\nBI /W 1 /H 1 /BPC 8 /CS /G {filtro} ID ");
    [antes.as_bytes(), datos, b"\nEI Q"].concat()
}

/// Los contenidos de lo que sale que traen imágenes dentro.
fn con_imagenes(hecho: &Document) -> Vec<Vec<u8>> {
    let flujos = hecho
        .objects
        .values()
        .filter_map(|uno| uno.as_stream().ok());
    flujos
        .filter_map(|flujo| Some(lectura::completo(hecho, flujo)?.into_owned()))
        .filter(|contenido| lectura::contiene(contenido, b"BI "))
        .collect()
}

/// Una hoja con el mismo contenido en todos los lugares donde puede ir uno.
fn en_todos_lados(contenido: &[u8]) -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let mut poner =
        |de: Dictionary, antes: &[u8]| d.add_object(Stream::new(de, [antes, contenido].concat()));
    let caja = || dictionary! { "BBox" => caja() };
    let forma = |recursos: bool| {
        let mut de = caja();
        de.set("Subtype", "Form");
        if recursos {
            de.set("Resources", Dictionary::new());
        }
        de
    };
    let [suya, prestada, normal] =
        [forma(true), forma(false), forma(false)].map(|de| poner(de, b""));
    let mut trama = caja();
    trama.set("PatternType", 1);
    trama.set("Resources", Dictionary::new());
    let trama = poner(trama, b"");
    let glifo = poner(Dictionary::new(), b"9 0 d0 ");
    let principal = poner(
        Dictionary::new(),
        b"/Suya Do /Prestada Do /P scn /F 9 Tf (A) Tj ",
    );
    let letra = dictionary! {
        "Type" => "Font", "Subtype" => "Type3", "CharProcs" => dictionary! { "a" => glifo },
        "Encoding" => dictionary! { "Differences" => vec![65.into(), "a".into()] },
    };
    let nota = dictionary! {
        "Subtype" => "Stamp", "Rect" => self::caja(), "AP" => dictionary! { "N" => normal },
    };
    let recursos = dictionary! {
        "XObject" => dictionary! { "Suya" => suya, "Prestada" => prestada },
        "Pattern" => dictionary! { "P" => trama },
        "Font" => dictionary! { "F" => letra },
    };
    let hoja = dictionary! {
        "Contents" => principal, "Resources" => recursos, "Annots" => vec![nota.into()],
    };
    pdf(d, vec![hoja], Dictionary::new())
}

#[test]
fn las_imagenes_que_van_dentro_de_un_contenido_salen_sin_datos() {
    let hexadecimal: String = jpg_con_secretos()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let mut comprimida = Stream::new(Dictionary::new(), b"VISIBLE".repeat(20));
    comprimida.compress().unwrap();
    let comprimida = [&comprimida.content[..], b"\nSECRETO"].concat();
    for (filtro, datos) in [
        ("/F /DCT", jpg_con_secretos()),
        ("/F#69lter [/D#43TDecode] /L 60", jpg_con_secretos()),
        (
            "/F [/AHx /DCT] /DP [null null]",
            [hexadecimal.as_bytes(), b">"].concat(),
        ),
        ("/F /Fl", comprimida),
        ("/F /AHx", b"56495349424c45> SECRETO".to_vec()),
    ] {
        let hecho = exportar(&en_todos_lados(&incrustada(filtro, &datos)), &[(0, 1, 0)]).unwrap();
        let contenidos = con_imagenes(&hecho);
        assert_eq!(contenidos.len(), 6, "{filtro}");
        for contenido in contenidos {
            assert!(!lectura::contiene(&contenido, b"SECRETO"), "{filtro}");
            assert!(contenido.ends_with(b"\nEI Q"), "{filtro}");
            let sigue_el_jpg = lectura::contiene(&contenido, JPG_LIMPIO);
            assert_eq!(sigue_el_jpg, filtro.contains("/D"), "{filtro}");
        }
        assert_eq!(crate::dudas(), 0, "{filtro}");
    }
}

#[test]
fn los_comentarios_de_un_contenido_no_salen() {
    let contenido = b"q%SECRETO\n(100 % VISIBLE)Tj % SECRETO\nQ";
    let hecho = exportar(&en_todos_lados(contenido), &[(0, 1, 0)]).unwrap();
    let flujos = hecho
        .objects
        .values()
        .filter_map(|uno| uno.as_stream().ok());
    let limpios = flujos
        .map(|flujo| lectura::completo(&hecho, flujo).unwrap())
        .filter(|contenido| contenido.ends_with(b"q\n(100 % VISIBLE)Tj \nQ"));
    assert_eq!((limpios.count(), crate::dudas()), (6, 0));
    assert!(!todo(&hecho).contains("SECRETO"));
}

#[test]
fn una_imagen_con_comentarios_en_su_descripcion_se_escribe_una_vez() {
    let contenido = incrustada("% SECRETO\n/F /DCT", &jpg_con_secretos());
    let hecho = exportar(&en_todos_lados(&contenido), &[(0, 1, 0)]).unwrap();
    for contenido in con_imagenes(&hecho) {
        assert!(contenido.ends_with(&[b" ID ", JPG_LIMPIO, b"\nEI Q"].concat()));
        assert!(!lectura::contiene(&contenido, b"SECRET"));
    }
    assert_eq!((con_imagenes(&hecho).len(), crate::dudas()), (6, 0));
}

#[test]
fn de_una_hoja_con_su_contenido_partido_no_se_quita_nada_y_hay_dudas() {
    let hacer = |partes: &[&str]| {
        let mut d = Document::with_version("1.7");
        let partes = partes
            .iter()
            .map(|parte| flujo(&mut d, Dictionary::new(), parte).into());
        let contenidos: Vec<Object> = partes.collect();
        let hoja = dictionary! { "Contents" => contenidos };
        let hecho = exportar(&pdf(d, vec![hoja], Dictionary::new()), &[(0, 1, 0)]).unwrap();
        (todo(&hecho).contains("% X"), crate::dudas())
    };
    for sigue in [
        &["(uno", "dos % X\n) Tj"][..],
        &["<41", "% X\n> Tj"],
        &["BI /W 9 /H 1 /BPC 8 /CS /G ID", " % X\n7890 EI"],
        // El principio del otro también se lee como comentario, y si se quita se vería.
        &["q % X", "(OCULTO) Tj\nQ"],
        &["q % X", "", "(OCULTO) Tj\nQ"],
    ] {
        assert_eq!(hacer(sigue), (true, 1), "{sigue:?}");
    }
    for aparte in [
        &["(uno) % X\n", "Tj"][..],
        &["q % X", "\n(VISIBLE) Tj Q"],
        &["[(a) % X\n", "9 (b)] TJ % X"],
    ] {
        assert_eq!(hacer(aparte), (false, 0), "{aparte:?}");
    }
}

fn con_flate(datos: &[u8]) -> Vec<u8> {
    let mut escritor = ZlibEncoder::new(Vec::new(), Compression::none());
    escritor.write_all(datos).unwrap();
    escritor.finish().unwrap()
}

#[test]
fn si_un_salto_de_dos_bytes_antes_de_los_datos_cambia_hay_dudas() {
    let datos = con_flate(b"datos");
    for (filtro, datos, separa, sobra, dudas) in [
        ("Fl", &datos[..], " ", "x", 0),
        ("Fl", &datos, "\r\n", "", 0),
        ("Fl", &datos, "\r\n", "x", 1),
        ("DCT", JPG_LIMPIO, "\r\n", "x", 0),
        ("AHx", b"6461746F73>", "\r\n", "x", 0),
    ] {
        let antes = format!("BI /W 5 /H 1 /BPC 8 /CS /G /F /{filtro} ID{separa}");
        let contenido = [antes.as_bytes(), datos, sobra.as_bytes(), b"\nEI"].concat();
        let hecho = exportar(&en_todos_lados(&contenido), &[(0, 1, 0)]).unwrap();
        assert_eq!(crate::dudas(), dudas, "{filtro} {separa:?} {sobra}");
        for limpio in con_imagenes(&hecho) {
            assert!(limpio.ends_with(&[datos, b"\nEI"].concat()));
        }
    }
}

#[test]
fn una_imagen_con_un_ei_adentro_no_se_cierra_ahi() {
    const FALSO: &[u8] = b"EI (PUNTOS) Tj ";
    let flate = con_flate(FALSO);
    let (inicio, resto) = JPG_LIMPIO.split_at(2);
    let jpg = [inicio, b"\xFF\xFE\0\x11", FALSO, resto].concat();
    for (de, datos, limpios) in [
        ("/W 15 /H 1 /BPC 8 /CS /G", FALSO, FALSO),
        ("/W 15 /H 1 /BPC 8 /CS /G /F /Fl", &flate, &flate),
        ("/W 1 /H 1 /BPC 8 /CS /G /F /DCT", &jpg, JPG_LIMPIO),
    ] {
        for sobra in [&b""[..], b"SECRETO"] {
            let contenido = [b"q BI ", de.as_bytes(), b" ID ", datos, sobra, b"\nEI Q"].concat();
            let hecho = exportar(&en_todos_lados(&contenido), &[(0, 1, 0)]).unwrap();
            for contenido in con_imagenes(&hecho) {
                assert!(lectura::contiene(
                    &contenido,
                    &[limpios, b"\nEI Q"].concat()
                ));
                assert!(!lectura::contiene(&contenido, b"SECRETO"), "{de}");
            }
            assert_eq!((con_imagenes(&hecho).len(), crate::dudas()), (6, 1), "{de}");
        }
    }
    let sobra = b"q BI /W 5 /H 1 /BPC 8 /CS /G ID datosSECRETO\nEI Q";
    let hecho = exportar(&en_todos_lados(sobra), &[(0, 1, 0)]).unwrap();
    for contenido in con_imagenes(&hecho) {
        assert!(contenido.ends_with(b" ID datos\nEI Q"));
    }
    assert_eq!((con_imagenes(&hecho).len(), crate::dudas()), (6, 0));
}

#[test]
fn una_imagen_dentro_de_un_contenido_que_no_se_entiende_da_dudas() {
    let dudas = |contenido: &[u8]| {
        exportar(&en_todos_lados(contenido), &[(0, 1, 0)]).unwrap();
        crate::dudas()
    };
    for (filtro, datos) in [
        ("/F /DCT", &b"no es un jpg"[..]),
        ("/F /DCT /Filter /Fl", JPG_LIMPIO),
        ("/F [/DCT /DCT]", JPG_LIMPIO),
        ("/F /CCF", b"sin su cierre"),
        ("/F /JBIG2Decode", b"no es una imagen"),
    ] {
        assert_eq!(dudas(&incrustada(filtro, datos)), 1, "{filtro}");
    }
    assert_eq!(dudas(b"BI /W 1 /H 1 /F /DCT"), 1);
    assert_eq!(dudas(b"/DCT ID datos EI"), 1);

    assert_eq!(dudas(&incrustada("", b"\x07")), 0);
    assert_eq!(dudas(&incrustada("/F /DCT", JPG_LIMPIO)), 0);
    assert_eq!(dudas(b"/DCT gs (BI /F /DCT) Tj"), 0);
}

/// Una hoja que dibuja la foto `nombre` y otra que no; el objeto 5 es una nota de la primera; el 6,
/// una de la segunda, y el 7, `suelto`. La foto es el 8.
fn con_una_foto(nombre: &str, de_cada_uno: [&str; 5], primera: &str, suelto: &str) -> Vec<u8> {
    let [raiz, nodo, hoja, nota, otra] = de_cada_uno;
    let dibuja = format!("/{nombre} Do");
    let largo = dibuja.len();
    let partes = [
        format!("1 0 obj\n<< /Type /Catalog /Pages 2 0 R {raiz} >>\nendobj\n"),
        format!(
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R 9 0 R] /Count 2 /MediaBox [0 0 99 99] {nodo} >>\nendobj\n"
        ),
        format!(
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Annots [5 0 R] {primera} {hoja} >>\nendobj\n"
        ),
        format!("4 0 obj\n<< /Length {largo} >>\nstream\n{dibuja}\nendstream\nendobj\n"),
        format!("5 0 obj\n<< /Subtype /Stamp /Rect [0 0 9 9] /Contents (NOTA) {nota} >>\nendobj\n"),
        format!(
            "6 0 obj\n<< /Subtype /Stamp /Rect [0 0 9 9] /Contents (SECRETO) {otra} >>\nendobj\n"
        ),
        format!("7 0 obj\n{suelto}\nendobj\n"),
        "8 0 obj\n<< /Subtype /Image /Length 4 >>\nstream\nFOTO\nendstream\nendobj\n".into(),
        "9 0 obj\n<< /Type /Page /Parent 2 0 R /Annots [6 0 R] >>\nendobj\n".into(),
    ];
    escribir(&partes.each_ref().map(String::as_str)).into_bytes()
}

#[test]
fn los_recursos_salen_con_su_hoja_sea_lo_que_sea_ademas_su_objeto() {
    // Nombres que en una hoja, una nota o el árbol de páginas querrían decir otra cosa.
    for nombre in [
        "Im",
        "Kids",
        "Parent",
        "Annots",
        "M",
        "T",
        "A",
        "AA",
        "NM",
        "Popup",
        "Resources",
    ] {
        let formas = format!("/XObject << /{nombre} 8 0 R >>");
        let sueltas = format!("<< {formas} /Otro (SECRETO) >>");
        let nombradas = format!("<< /{nombre} 8 0 R /SinUsar 6 0 R >>");
        for (dueno, clase) in [
            (1, "raíz"),
            (2, "nodo"),
            (3, "hoja"),
            (5, "nota"),
            (6, "ajena"),
        ] {
            let mut de_cada_uno = [""; 5];
            de_cada_uno[[0, 0, 1, 2, 0, 3, 4][dueno]] = &formas;
            let primera = format!("/Resources {dueno} 0 R");
            for (primera, suelto) in [
                (primera.as_str(), "null"),
                ("/Resources 7 0 R", &format!("{dueno} 0 R")),
            ] {
                let pdf = con_una_foto(nombre, de_cada_uno, primera, suelto);
                for hojas in [&[(0, 1, 0)][..], &[(0, 1, 0), (0, 1, 0)]] {
                    let hecho = exportar(&pdf, hojas).unwrap();
                    revisar_la_foto(&hecho, nombre, clase);
                }
            }
        }
        for (primera, suelto) in [
            ("/Resources 7 0 R", &sueltas),
            ("/Resources << /XObject 7 0 R >>", &nombradas),
        ] {
            let hecho = exportar(
                &con_una_foto(nombre, [""; 5], primera, suelto),
                &[(0, 1, 0)],
            );
            revisar_la_foto(&hecho.unwrap(), nombre, "suelto");
        }
    }
}

fn revisar_la_foto(hecho: &Document, nombre: &str, clase: &str) {
    for hoja in hecho.page_iter() {
        let hoja = hecho.get_dictionary(hoja).unwrap();
        let formas = lectura::hijo(hecho, hoja, b"Resources")
            .and_then(|recursos| lectura::hijo(hecho, recursos, b"XObject"));
        let foto = formas.and_then(|formas| lectura::hijo(hecho, formas, nombre.as_bytes()));
        assert!(foto.is_some(), "{nombre} de {clase}: {hoja:?}");
        assert_eq!(formas.unwrap().len(), 1, "{nombre} de {clase}");
    }
    let dicho = todo(hecho);
    assert!(
        dicho.contains("NOTA") && !dicho.contains("SECRETO"),
        "{dicho}"
    );
    assert_eq!(crate::dudas(), 0, "{nombre} de {clase}");
}

#[test]
fn un_recurso_que_solo_tenian_los_padres_de_la_hoja_da_dudas() {
    let con = |[abuelo, padre, hoja]: [&str; 3], contenido: &str| {
        let largo = contenido.len();
        let partes = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            format!(
                "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 99 99] {abuelo} >>\nendobj\n"
            ),
            format!(
                "3 0 obj\n<< /Type /Pages /Parent 2 0 R /Kids [4 0 R] /Count 1 {padre} >>\nendobj\n"
            ),
            format!("4 0 obj\n<< /Type /Page /Parent 3 0 R /Contents 5 0 R {hoja} >>\nendobj\n"),
            format!("5 0 obj\n<< /Length {largo} >>\nstream\n{contenido}\nendstream\nendobj\n"),
            "6 0 obj\n<< /Subtype /Image /Length 4 >>\nstream\nFOTO\nendstream\nendobj\n".into(),
        ];
        let pdf = escribir(&partes.each_ref().map(String::as_str)).into_bytes();
        let hecho = exportar(&pdf, &[(0, 1, 0)]).unwrap();
        (crate::dudas(), todo(&hecho).contains("FOTO"))
    };
    let nada = "/Resources << /ProcSet [/PDF] >>";
    let foto = "/Resources << /XObject << /Im 6 0 R >> >>";
    let otra = "/Resources << /XObject << /Otra 6 0 R >> >>";
    for (casos, contenido, esperado) in [
        (["", foto, nada], "/Im Do", (1, false)),
        ([foto, "", nada], "/Im Do", (1, false)),
        // La categoría de su padre no lo tiene, y ahí acaba la búsqueda.
        ([foto, otra, nada], "/Im Do", (0, false)),
        // El nodo que sirve de recursos a su hoja trae además los suyos.
        (["", foto, "/Resources 3 0 R"], "/Im Do", (1, false)),
        // Lo que tiene la hoja es lo que se muestra.
        ([foto, foto, foto], "/Im Do", (0, true)),
        // Sin recursos propios hereda los del más cercano, y de los de más arriba no usa nada.
        ([otra, foto, ""], "/Im Do", (0, true)),
        ([foto, "", ""], "/Im Do", (0, true)),
        (["", foto, nada], "/Otra Do", (0, false)),
        ([otra, foto, nada], "q Q", (0, false)),
    ] {
        assert_eq!(con(casos, contenido), esperado, "{casos:?} {contenido}");
    }
}

#[test]
fn un_recurso_que_habia_y_no_salio_da_dudas() {
    let con = |nombre: &str, formas: &str| {
        let primera = format!("/Resources << /XObject << {formas} >> >>");
        exportar(
            &con_una_foto(nombre, [""; 5], &primera, "null"),
            &[(0, 1, 0)],
        )
        .unwrap();
        crate::dudas()
    };
    // Con ese nombre se quita de cualquier diccionario.
    assert_eq!(con("Metadata", "/Metadata 8 0 R"), 1);
    assert_eq!(con("Im", "/Metadata 8 0 R /Im 8 0 R"), 0);
    // Lo que ya faltaba en su archivo no es de ahora.
    assert_eq!(con("Im", ""), 0);
    assert_eq!(con("Im", "/Im null"), 0);
}

#[test]
fn lo_que_se_queda_sin_su_objeto_da_dudas() {
    let foto = "<< /Type /Page /Subtype /Image /Length 4 >>\nstream\nFOTO\nendstream";
    let sello = "/Annots [<< /Subtype /Stamp /Rect [0 0 9 9] /AP << /N 10 0 R >> >>]";
    for (primera, suelto) in [
        ("/Resources << /XObject 2 0 R >>", "null"),
        ("/Una 7 0 R /Resources << /XObject 3 0 R >>", "null"),
        ("/Resources << /XObject << /Una 9 0 R >> >>", foto),
        ("/Resources << /XObject << /Una 10 0 R >> >>", "null"),
        (sello, "null"),
    ] {
        let pdf = con_dos_fotos("/Una 7 0 R /Dos 8 0 R", primera, suelto);
        assert!(!todo(&exportar(&pdf, &[(0, 1, 0)]).unwrap()).contains("SECRETO"));
        assert_eq!(crate::dudas(), 1, "{primera} {suelto}");
    }
}

#[test]
fn avisa_de_un_formulario_solo_si_sale_un_campo_que_se_podia_llenar() {
    let mut d = Document::with_version("1.7");
    let campo = |de: Dictionary| {
        let mut campo = dictionary! { "Subtype" => "Widget", "Rect" => caja() };
        de.into_iter()
            .for_each(|(clave, valor)| campo.set(clave, valor));
        Object::from(campo)
    };
    let padre = d.add_object(dictionary! { "FT" => "Tx", "V" => Object::string_literal("algo") });
    let que_se_llenan = [
        dictionary! { "FT" => "Tx" },
        dictionary! { "FT" => "Ch", "V" => Object::string_literal("lleno") },
        dictionary! { "FT" => "Btn" },
        dictionary! { "FT" => "Btn", "Ff" => 1 << 15 },
        dictionary! { "FT" => "Sig" },
        dictionary! { "Parent" => padre },
    ]
    .map(campo);
    let que_no = [
        dictionary! { "FT" => "Tx", "Ff" => 1 },
        dictionary! { "FT" => "Tx", "F" => 2 },
        dictionary! { "FT" => "Tx", "Rect" => vec![0.into(); 4] },
        dictionary! { "FT" => "Btn", "Ff" => 1 << 16 },
        dictionary! { "FT" => "Sig", "V" => Dictionary::new() },
        dictionary! { "FT" => "Tx", "Subtype" => "Square" },
        Dictionary::new(),
    ]
    .map(campo);
    let con = |notas: &[Object]| dictionary! { "Annots" => notas.to_vec() };
    let solas = que_se_llenan
        .iter()
        .map(|uno| con(std::slice::from_ref(uno)));
    let hojas: Vec<Dictionary> = [Dictionary::new(), con(&que_no)]
        .into_iter()
        .chain(solas)
        .collect();
    let formulario = dictionary! { "AcroForm" => dictionary! { "Fields" => vec![padre.into()] } };
    let bytes = pdf(d, hojas, formulario);
    let avisa = |hojas: Hojas| {
        abrir(&bytes);
        pedir(1, 1, hojas);
        crate::formularios()
    };
    assert_eq!(avisa(&[(0, 1, 0)]), 0);
    assert_eq!(avisa(&[(0, 1, 0), (0, 2, 0)]), 0);
    for pagina in 3..=8 {
        assert_eq!(avisa(&[(0, 1, 0), (0, pagina, 0)]), 1, "hoja {pagina}");
    }
}

/// Un recurso que se reconoce por su marca y lo que lo usa.
#[derive(Clone, Copy)]
struct Cosa {
    categoria: &'static str,
    usa: &'static str,
    recurso: &'static str,
    cita: Option<Cita>,
}

/// Lo que se usa cuando el recurso no lo nombra el contenido, sino un diccionario.
#[derive(Clone, Copy)]
struct Cita {
    /// Dónde va en los recursos y qué es. `18 0 R` es un flujo que lleva `flujo` en su diccionario.
    pone: (&'static str, &'static str),
    flujo: &'static str,
    /// Los visores que buscan ese nombre: en los recursos de quien lo usa, salvo Chrome (`c`) el color
    /// de una foto, que lo busca en los de la hoja.
    buscan: &'static str,
}

const fn cosa(categoria: &'static str, usa: &'static str, recurso: &'static str) -> Cosa {
    Cosa {
        categoria,
        usa,
        recurso,
        cita: None,
    }
}

const fn citada(
    (categoria, recurso): (&'static str, &'static str),
    usa: &'static str,
    pone: (&'static str, &'static str),
    flujo: &'static str,
    buscan: &'static str,
) -> Cosa {
    Cosa {
        categoria,
        usa,
        recurso,
        cita: Some(Cita {
            pone,
            flujo,
            buscan,
        }),
    }
}

const COLOR: (&str, &str) = ("ColorSpace", "[/Separation /MARCA /DeviceGray 5 0 R]");
const LETRA: (&str, &str) = ("Font", "<< /Subtype /Type1 /BaseFont /MARCA >>");
const CAPA: (&str, &str) = ("Properties", "<< /Type /OCG /Name (MARCA) >>");
const DIBUJO: (&str, &str) = ("XObject", "/Q 18 0 R");
const MASCARA: (&str, &str) = ("ExtGState", "/Q << /SMask << /G 18 0 R >> >>");

/// Todas las categorías y todos los lugares en que un diccionario nombra un recurso.
#[rustfmt::skip]
const COSAS: [Cosa; 24] = [
    cosa(COLOR.0, "/R1 cs", COLOR.1),
    cosa("ExtGState", "/R1 gs", "<< /RI /MARCA >>"),
    cosa(LETRA.0, "/R1 9 Tf", LETRA.1),
    cosa("Pattern", "/Pattern cs /R1 scn", "<< /PatternType 2 /Type /MARCA >>"),
    cosa(CAPA.0, "/OC /R1 BDC EMC", CAPA.1),
    cosa("Shading", "/R1 sh", "<< /ShadingType 2 /ColorSpace [/Separation /MARCA /DeviceGray 5 0 R] >>"),
    cosa("XObject", "/R1 Do", "<< /Subtype /Image /Intent /MARCA /Length 1 >>\nstream\nF\nendstream"),
    citada(COLOR, "/Q Do", DIBUJO, "/Subtype /Form /Group << /S /Transparency /CS /R1 >>", "F"),
    citada(COLOR, "/Q Do", DIBUJO, "/Subtype /Form /Group << /S /Transparency /CS [/Pattern /R1] >>", "F"),
    citada(COLOR, "/Q gs", MASCARA, "/Subtype /Form /Group << /S /Transparency /CS /R1 >>", "F"),
    citada(CAPA, "/Q Do", DIBUJO, "/Subtype /Form /OC /R1", "F"),
    citada(CAPA, "/Q gs", MASCARA, "/Subtype /Form /OC /R1", "F"),
    citada(CAPA, "/Q Do", DIBUJO, "/Subtype /Image /OC /R1", "F"),
    citada(CAPA, "BI /W 1 /H 1 /BPC 8 /CS /G /OC /R1 ID x\nEI", ("", ""), "", "F"),
    citada(COLOR, "/Q sh", ("Shading", "/Q << /ShadingType 2 /ColorSpace /R1 >>"), "", "F"),
    citada(COLOR, "/Q sh", ("Shading", "/Q << /ShadingType 2 /ColorSpace /DeviceGray /CS /R1 >>"), "", "F"),
    citada(COLOR, "/Q sh", ("Shading", "/Q << /ShadingType 2 /ColorSpace [/ICCBased 18 0 R] >>"), "/N 1 /Alternate /R1", "F"),
    citada(COLOR, "/Pattern cs /Q scn", ("Pattern", "/Q << /PatternType 2 /Shading << /CS /R1 >> >>"), "", "F"),
    citada(COLOR, "/Q Do", DIBUJO, "/Subtype /Image /ColorSpace /R1", "cN"),
    citada(COLOR, "/Q Do", DIBUJO, "/Subtype /Image /ColorSpace [[/R1]]", "c"),
    citada(COLOR, "/Q Do", DIBUJO, "/Subtype /Image /ColorSpace /DeviceGray /CS /R1", "N"),
    citada(COLOR, "/Q Do", DIBUJO, "/Subtype /Image /ColorSpace [/Indexed /R1 0 <00>]", ""),
    citada(COLOR, "/Q Do", DIBUJO, "/Subtype /Form /Group << /S /Transparency /CS [/R1] >>", ""),
    citada(LETRA, "/Q gs", ("ExtGState", "/Q << /Font [/R1 1] >>"), "", "C"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Dueno {
    Hoja,
    Forma,
    Apariencia,
    Trama,
    Letra,
    Mascara,
}

/// Quién dibuja al dueño y qué recursos trae ese contenido.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Desde {
    LaHoja,
    UnaFormaConLosSuyos,
    UnaFormaSinRecursos,
}

/// Qué le falta al dueño en sus recursos.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Falta {
    Todo,
    LaCategoria,
    ElNombre,
}

/// De quién son los recursos que sí lo tienen.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tiene {
    LaHoja,
    LaForma,
    ElNodo,
}

use Desde::{LaHoja, UnaFormaConLosSuyos, UnaFormaSinRecursos};
use Falta::{ElNombre, LaCategoria, Todo};

/// Quién lo encuentra si lo tienen la hoja, la forma de en medio o el nodo de arriba: Chrome,
/// Firefox o nuestro dibujo (`N`). Se vio con un PDF por cada casilla en los tres.
#[rustfmt::skip]
const TABLA: [(Dueno, Desde, Falta, [&str; 3]); 42] = [
    (Dueno::Hoja, LaHoja, Todo, ["", "", "CFN"]),
    (Dueno::Hoja, LaHoja, LaCategoria, ["", "", "F"]),
    (Dueno::Hoja, LaHoja, ElNombre, ["", "", ""]),
    (Dueno::Forma, LaHoja, Todo, ["CFN", "", "F"]),
    (Dueno::Forma, LaHoja, LaCategoria, ["C", "", ""]),
    (Dueno::Forma, LaHoja, ElNombre, ["", "", ""]),
    (Dueno::Forma, UnaFormaConLosSuyos, Todo, ["C", "CFN", ""]),
    (Dueno::Forma, UnaFormaConLosSuyos, LaCategoria, ["C", "", ""]),
    (Dueno::Forma, UnaFormaConLosSuyos, ElNombre, ["", "", ""]),
    (Dueno::Forma, UnaFormaSinRecursos, Todo, ["CFN", "", "F"]),
    (Dueno::Forma, UnaFormaSinRecursos, LaCategoria, ["C", "", ""]),
    (Dueno::Forma, UnaFormaSinRecursos, ElNombre, ["", "", ""]),
    (Dueno::Apariencia, LaHoja, Todo, ["CN", "", ""]),
    (Dueno::Apariencia, LaHoja, LaCategoria, ["C", "", ""]),
    (Dueno::Apariencia, LaHoja, ElNombre, ["", "", ""]),
    (Dueno::Trama, LaHoja, Todo, ["F", "", "F"]),
    (Dueno::Trama, LaHoja, LaCategoria, ["F", "", "F"]),
    (Dueno::Trama, LaHoja, ElNombre, ["", "", ""]),
    (Dueno::Trama, UnaFormaConLosSuyos, Todo, ["", "F", ""]),
    (Dueno::Trama, UnaFormaConLosSuyos, LaCategoria, ["", "F", ""]),
    (Dueno::Trama, UnaFormaConLosSuyos, ElNombre, ["", "", ""]),
    (Dueno::Trama, UnaFormaSinRecursos, Todo, ["F", "", "F"]),
    (Dueno::Trama, UnaFormaSinRecursos, LaCategoria, ["F", "", "F"]),
    (Dueno::Trama, UnaFormaSinRecursos, ElNombre, ["", "", ""]),
    (Dueno::Letra, LaHoja, Todo, ["CFN", "", "F"]),
    (Dueno::Letra, LaHoja, LaCategoria, ["", "", ""]),
    (Dueno::Letra, LaHoja, ElNombre, ["", "", ""]),
    (Dueno::Letra, UnaFormaConLosSuyos, Todo, ["", "CFN", ""]),
    (Dueno::Letra, UnaFormaConLosSuyos, LaCategoria, ["", "", ""]),
    (Dueno::Letra, UnaFormaConLosSuyos, ElNombre, ["", "", ""]),
    (Dueno::Letra, UnaFormaSinRecursos, Todo, ["CFN", "", "F"]),
    (Dueno::Letra, UnaFormaSinRecursos, LaCategoria, ["", "", ""]),
    (Dueno::Letra, UnaFormaSinRecursos, ElNombre, ["", "", ""]),
    (Dueno::Mascara, LaHoja, Todo, ["CFN", "", "F"]),
    (Dueno::Mascara, LaHoja, LaCategoria, ["C", "", ""]),
    (Dueno::Mascara, LaHoja, ElNombre, ["", "", ""]),
    (Dueno::Mascara, UnaFormaConLosSuyos, Todo, ["C", "FN", ""]),
    (Dueno::Mascara, UnaFormaConLosSuyos, LaCategoria, ["C", "", ""]),
    (Dueno::Mascara, UnaFormaConLosSuyos, ElNombre, ["", "", ""]),
    (Dueno::Mascara, UnaFormaSinRecursos, Todo, ["CFN", "", "F"]),
    (Dueno::Mascara, UnaFormaSinRecursos, LaCategoria, ["C", "", ""]),
    (Dueno::Mascara, UnaFormaSinRecursos, ElNombre, ["", "", ""]),
];

/// Un caso de la tabla repetido en dos hojas, cada una con su recurso y con el dueño compartido, y
/// una tercera con los recursos de la primera y sin usar nada. `None` si para llegar al dueño ya hace
/// falta la categoría: entonces es otro caso.
fn en_dos_hojas(
    (dueno, desde, falta, _): (Dueno, Desde, Falta, [&str; 3]),
    tiene: Tiene,
    cosa: Cosa,
) -> Option<Vec<u8>> {
    let Cosa {
        categoria,
        usa,
        recurso,
        ..
    } = cosa;
    // Lo que nombra al recurso va en todos los recursos que haya: así solo se prueba su nombre.
    let (cita, del_flujo) = cosa
        .cita
        .map_or((("", ""), ""), |una| (una.pone, una.flujo));
    let (clase, pone, valor) = match dueno {
        Dueno::Hoja | Dueno::Apariencia => ("", "", ""),
        Dueno::Forma => ("XObject", "/D Do", "3 0 R"),
        Dueno::Trama => ("Pattern", "/Pattern cs /D scn", "3 0 R"),
        Dueno::Letra => ("Font", "/D 9 Tf (a) Tj", "3 0 R"),
        Dueno::Mascara => ("ExtGState", "/D gs", "<< /SMask << /G 3 0 R >> >>"),
    };
    let por_una_forma = desde != LaHoja;
    if clase == categoria || por_una_forma && categoria == "XObject" {
        return None;
    }
    let recursos = |partes: &[(&str, &str)]| {
        let mut de: BTreeMap<&str, String> = BTreeMap::new();
        for (clase, uno) in partes.iter().filter(|(clase, _)| !clase.is_empty()) {
            *de.entry(clase).or_default() += &format!("{uno} ");
        }
        let partes = de
            .iter()
            .map(|(clase, van)| format!("/{clase} << {van}>> "));
        format!("/Resources << {}>>", partes.collect::<String>())
    };
    let flujo = |numero: usize, de: &str, contenido: &str| {
        let largo = contenido.len();
        format!(
            "{numero} 0 obj\n<< {de} /Length {largo} >>\nstream\n{contenido}\nendstream\nendobj\n"
        )
    };
    let suyos = match falta {
        Todo => String::new(),
        LaCategoria => recursos(&[cita]),
        ElNombre => recursos(&[(categoria, "/Otra 5 0 R"), cita]),
    };
    let mut objetos = vec![
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
        "2 0 obj\n<< /Type /Pages /Kids [6 0 R 11 0 R] /Count 3 /MediaBox [0 0 9 9] >>\nendobj\n"
            .to_string(),
        match dueno {
            Dueno::Letra => format!(
                "3 0 obj\n<< /Type /Font /Subtype /Type3 /CharProcs << /a 4 0 R >> \
                 /Encoding << /Differences [97 /a] >> {suyos} >>\nendobj\n"
            ),
            Dueno::Trama => flujo(3, &format!("/PatternType 1 {suyos}"), usa),
            _ => flujo(3, &format!("/Subtype /Form {suyos}"), usa),
        },
        flujo(4, "", usa),
        "5 0 obj\n<< /FunctionType 2 /Domain [0 1] /N 1 >>\nendobj\n".to_string(),
    ];
    for (una, nodo) in [6, 11].into_iter().enumerate() {
        let [hoja, contenido, forma, marcado] = [1, 2, 3, 4].map(|sigue| nodo + sigue);
        let entrada = format!("/R1 {marcado} 0 R");
        let con = |de: Tiene| {
            if tiene == de {
                (categoria, entrada.as_str())
            } else {
                ("", "")
            }
        };
        let pone_al_dueno = format!("/D {valor}");
        let del_dueno = (clase, pone_al_dueno.as_str());
        let a_la_forma = format!("/Fo {forma} 0 R");
        let a_la_forma = ("XObject", a_la_forma.as_str());
        let de_la_hoja = match (dueno, desde) {
            (Dueno::Hoja, _) => suyos.clone(),
            (_, LaHoja) => recursos(&[del_dueno, con(Tiene::LaHoja), cita]),
            (_, UnaFormaConLosSuyos) => recursos(&[a_la_forma, con(Tiene::LaHoja), cita]),
            (_, UnaFormaSinRecursos) => {
                recursos(&[a_la_forma, del_dueno, con(Tiene::LaHoja), cita])
            }
        };
        let de_la_forma = match desde {
            UnaFormaConLosSuyos => recursos(&[del_dueno, con(Tiene::LaForma), cita]),
            _ => String::new(),
        };
        let nota = match dueno {
            Dueno::Apariencia => {
                "/Annots [<< /Subtype /Stamp /Rect [0 0 9 9] /AP << /N 3 0 R >> >>]"
            }
            _ => "",
        };
        let dibuja = match dueno {
            Dueno::Hoja => usa,
            _ if por_una_forma => "/Fo Do",
            _ => pone,
        };
        let sin_nada = dueno == Dueno::Hoja && falta == Todo;
        let cita = if sin_nada { cita } else { ("", "") };
        let del_nodo = recursos(&[con(Tiene::ElNodo), cita]);
        let (callada, cuantas) = if una == 0 { ("16 0 R", 2) } else { ("", 1) };
        objetos.extend([
            format!(
                "{nodo} 0 obj\n<< /Type /Pages /Parent 2 0 R /Kids [{hoja} 0 R {callada}] \
                 /Count {cuantas} {del_nodo} >>\nendobj\n"
            ),
            format!(
                "{hoja} 0 obj\n<< /Type /Page /Parent {nodo} 0 R /Contents {contenido} 0 R \
                 {de_la_hoja} {nota} >>\nendobj\n"
            ),
            flujo(contenido, "", dibuja),
            flujo(forma, &format!("/Subtype /Form {de_la_forma}"), pone),
            format!(
                "{marcado} 0 obj\n{}\nendobj\n",
                recurso.replace("MARCA", &format!("MARCA{una}"))
            ),
        ]);
        if una == 0 {
            objetos.push(format!(
                "16 0 obj\n<< /Type /Page /Parent 6 0 R /Contents 17 0 R {de_la_hoja} >>\nendobj\n"
            ));
        }
    }
    objetos.push(flujo(17, "", "q Q"));
    objetos.push(flujo(18, del_flujo, ""));
    let objetos: Vec<&str> = objetos.iter().map(String::as_str).collect();
    Some(escribir(&objetos).into_bytes())
}

struct Caso {
    nombre: String,
    tiene: Tiene,
    sale: bool,
    dudas: bool,
    pdf: Vec<u8>,
}

/// Cada caso de la tabla con lo que se espera de él y su archivo.
fn casos_de_la_tabla() -> impl Iterator<Item = Caso> {
    TABLA.into_iter().flat_map(|fila| {
        let (dueno, desde, falta, hallan) = fila;
        let tienen = [Tiene::LaHoja, Tiene::LaForma, Tiene::ElNodo];
        tienen
            .into_iter()
            .zip(hallan)
            .flat_map(move |(tiene, hallan_ahi)| {
                COSAS.into_iter().filter_map(move |cosa| {
                    let pdf = en_dos_hojas(fila, tiene, cosa)?;
                    let nombra = cosa.cita.map_or("", |cita| cita.flujo);
                    let que = format!("{} {} {nombra}", cosa.categoria, cosa.usa);
                    let por_otra = cosa.cita.is_some_and(|una| !una.pone.0.is_empty());
                    // Sin recursos propios, solo Firefox llega a lo que hay en una trama.
                    let sin_llegar = dueno == Dueno::Trama && falta == Todo && por_otra;
                    let busca =
                        |visor: char| cosa.cita.is_none_or(|una| una.buscan.contains(visor));
                    // La hoja sin recursos usa los del nodo como suyos; si no, no se le agregan.
                    let son_suyos = dueno == Dueno::Hoja && falta == Todo;
                    let de_la_hoja = match dueno {
                        Dueno::Hoja => son_suyos && tiene == Tiene::ElNodo,
                        _ => tiene == Tiene::LaHoja,
                    };
                    let mut hallan: String =
                        hallan_ahi.chars().filter(|&visor| busca(visor)).collect();
                    if cosa.cita.is_some() && busca('c') && de_la_hoja && !sin_llegar {
                        hallan.push('C');
                    }
                    let lo_vemos = hallan.contains('N');
                    // Un nombre escrito en un contenido se queda si ahí nuestro dibujo lo encuentra.
                    let escrito = !por_otra && hallan_ahi.contains('N');
                    let agregado = tiene == Tiene::ElNodo && !son_suyos;
                    Some(Caso {
                        nombre: format!("{que} · {dueno:?} {desde:?} {falta:?} {tiene:?}"),
                        tiene,
                        sale: lo_vemos || escrito || !hallan.is_empty() && !agregado,
                        dudas: !hallan.is_empty() && !lo_vemos || sin_llegar,
                        pdf,
                    })
                })
            })
    })
}

/// Son miles: se reparten entre varios hilos, que no comparten el motor.
fn con_cada_caso(comprobar: impl Fn(Caso) + Sync) {
    const HILOS: usize = 4;
    std::thread::scope(|hilos| {
        for hilo in 0..HILOS {
            let comprobar = &comprobar;
            hilos.spawn(move || {
                casos_de_la_tabla()
                    .skip(hilo)
                    .step_by(HILOS)
                    .for_each(comprobar)
            });
        }
    });
}

#[test]
fn lo_que_algun_visor_encuentra_sigue_en_su_lugar_o_da_dudas() {
    let lo_tiene = |documento: &Document, de: &Dictionary| {
        let recursos = lectura::hijo(documento, de, b"Resources");
        let mut suyos = recursos.into_iter().flat_map(Dictionary::iter);
        suyos.any(|(_, una)| una.as_dict().is_ok_and(|una| una.has(b"R1")))
    };
    con_cada_caso(|caso| {
        let Caso {
            nombre,
            tiene,
            sale,
            dudas,
            pdf,
        } = caso;
        let documento = exportar(&pdf, &[(0, 1, 0)]).unwrap();
        let hecho = todo(&documento);
        assert_eq!(hecho.contains("MARCA0"), sale, "{nombre}\n{hecho}");
        let hoja = documento.page_iter().next().unwrap();
        let en_la_hoja = lo_tiene(&documento, documento.get_dictionary(hoja).unwrap());
        assert_eq!(
            en_la_hoja,
            sale && tiene != Tiene::LaForma,
            "{nombre}\n{hecho}"
        );
        assert_eq!(crate::dudas(), i32::from(dudas), "{nombre}\n{hecho}");
        // El mismo dueño, desde dos hojas a la vez.
        let hecho = todo(&exportar(&pdf, &[(0, 1, 0), (0, 3, 0)]).unwrap());
        for marca in ["MARCA0", "MARCA1"] {
            assert_eq!(hecho.contains(marca), sale, "{nombre} {marca}\n{hecho}");
        }
        assert_eq!(crate::dudas(), i32::from(dudas), "{nombre}\n{hecho}");
    });
}

#[test]
fn lo_que_solo_encuentra_la_hoja_quitada_no_sale() {
    con_cada_caso(|Caso { nombre, pdf, .. }| {
        for (hoja, ajena) in [(1, "MARCA1"), (3, "MARCA0")] {
            let hecho = todo(&exportar(&pdf, &[(0, hoja, 0)]).unwrap());
            assert!(!hecho.contains(ajena), "{nombre} {hoja}\n{hecho}");
        }
        // La que comparte los recursos de la primera y no usa ninguno.
        let hecho = todo(&exportar(&pdf, &[(0, 2, 0)]).unwrap());
        assert!(!hecho.contains("MARCA"), "{nombre}\n{hecho}");
        assert_eq!(crate::dudas(), 0, "{nombre}");
    });
}

/// Una hoja que dibuja una forma, con los recursos y el contenido de cada una. En los recursos puede
/// ir una foto (3), un color (4), una letra (5) que dibuja `a` y `b`, y otra forma (11) que usa un
/// color y no lo trae.
fn con_una_forma([de_la_hoja, hoja, de_la_forma, forma]: [&str; 4]) -> Vec<u8> {
    let flujo = |numero: usize, de: &str, contenido: &str| {
        let largo = contenido.len();
        format!(
            "{numero} 0 obj\n<< {de} /Length {largo} >>\nstream\n{contenido}\nendstream\nendobj\n"
        )
    };
    let partes = [
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
        "2 0 obj\n<< /Type /Pages /Kids [9 0 R] /Count 1 /MediaBox [0 0 9 9] >>\nendobj\n".into(),
        flujo(3, "/Subtype /Image", "FOTO"),
        "4 0 obj\n[/Separation /TINTA /DeviceGray << >>]\nendobj\n".into(),
        "5 0 obj\n<< /Type /Font /Subtype /Type3 /CharProcs << /a 6 0 R /b 7 0 R >> \
         /Encoding << /Differences [97 /a /b] >> >>\nendobj\n"
            .into(),
        flujo(6, "", "(GLIFO-A) x"),
        flujo(7, "", "(GLIFO-B) x"),
        flujo(8, &format!("/Subtype /Form {de_la_forma}"), forma),
        format!(
            "9 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 10 0 R /Resources << {de_la_hoja} >> >>\nendobj\n"
        ),
        flujo(10, "", hoja),
        flujo(11, "/Subtype /Form /Resources << >>", "/Im cs"),
    ];
    escribir(&partes.each_ref().map(String::as_str)).into_bytes()
}

#[test]
fn se_mira_con_que_se_usa_cada_nombre_y_no_solo_si_esta() {
    let foto = "/XObject << /Fo 8 0 R /Im 3 0 R >>";
    let color = "/XObject << /Fo 8 0 R >> /ColorSpace << /Im 4 0 R >>";
    let suelta = "BI /W 1 /H 1 /BPC 8 /CS /Im ID x\nEI";
    let vacios = "/Resources << >>";
    for (de_la_hoja, de_la_forma, forma, esperado) in [
        (foto, vacios, "/Im Do", (true, 1)),
        // Con otra operación el nombre es de otra categoría, y en un texto no es de ninguna.
        (foto, vacios, "/Im gs (/Im Do) Tj", (false, 0)),
        (color, vacios, "/Im cs", (true, 1)),
        (color, vacios, "/Im Do", (false, 0)),
        // Unos recursos o una categoría que no llevan a nada son como no traerlos.
        (foto, "/Resources null", "/Im Do", (true, 0)),
        (foto, "/Resources 19 0 R", "/Im Do", (true, 1)),
        (foto, "/Resources << /XObject null >>", "/Im Do", (true, 1)),
        // El color de una foto se busca en la hoja aunque la forma traiga otros.
        (color, vacios, suelta, (true, 1)),
        (
            color,
            "/Resources << /ColorSpace << /Otro /DeviceGray >> >>",
            suelta,
            (true, 1),
        ),
        (
            color,
            "/Resources << /ColorSpace << /Otro /DeviceGray >> >>",
            "/Im cs",
            (false, 0),
        ),
        (color, "", suelta, (true, 0)),
    ] {
        let pdf = con_una_forma([de_la_hoja, "/Fo Do", de_la_forma, forma]);
        let hecho = todo(&exportar(&pdf, &[(0, 1, 0)]).unwrap());
        let sale = hecho.contains("FOTO") || hecho.contains("TINTA");
        let caso = format!("{de_la_hoja} {de_la_forma} {forma}");
        assert_eq!((sale, crate::dudas()), esperado, "{caso}\n{hecho}");
    }
}

#[test]
fn lo_que_va_dentro_de_una_trama_busca_en_la_hoja_solo_el_color_de_una_foto() {
    let de_la_hoja = "/Pattern << /Fo 8 0 R >> /ColorSpace << /Im 4 0 R >>";
    let trama = "/PatternType 1 /Resources << /XObject << /Sin 11 0 R >> \
                 /ColorSpace << /Otro /DeviceGray >> >>";
    for (usa, dudas) in [
        ("BI /W 1 /H 1 /BPC 8 /CS /Im ID x\nEI", 1),
        ("/Im cs", 0),
        ("/Sin Do", 0),
    ] {
        let pdf = con_una_forma([de_la_hoja, "/Pattern cs /Fo scn", trama, usa]);
        let hecho = todo(&exportar(&pdf, &[(0, 1, 0)]).unwrap());
        assert_eq!(hecho.contains("TINTA"), dudas == 1, "{usa}\n{hecho}");
        assert_eq!(crate::dudas(), dudas, "{usa}");
    }
}

#[test]
fn una_categoria_que_se_queda_sin_nombres_no_se_quita() {
    // La forma no encontraba la foto porque los suyos no la nombran; la hoja sí la usa.
    let hoja = "/XObject << /Fo 8 0 R /Im 3 0 R >>";
    let forma = "/Resources << /XObject << /Otra 3 0 R >> >>";
    let pdf = con_una_forma([hoja, "/Fo Do /Im Do", forma, "/Im Do"]);
    let hecho = exportar(&pdf, &[(0, 1, 0)]).unwrap();
    assert_eq!(crate::dudas(), 0);
    let mut formas = hecho.objects.values().filter_map(|objeto| {
        let recursos = objeto.as_stream().ok()?.dict.get(b"Resources").ok()?;
        recursos
            .as_dict()
            .ok()?
            .get(b"XObject")
            .ok()?
            .as_dict()
            .ok()
    });
    assert!(formas.next().is_some_and(Dictionary::is_empty));
}

#[test]
fn quedan_los_glifos_que_escribe_cualquier_visor() {
    for (de_la_forma, dudas) in [("", 0), ("/Resources << >>", 1)] {
        let de_la_hoja = "/XObject << /Fo 8 0 R >> /Font << /T 5 0 R >>";
        let pdf = con_una_forma([de_la_hoja, "/Fo Do", de_la_forma, "/T 9 Tf (a) Tj"]);
        let hecho = todo(&exportar(&pdf, &[(0, 1, 0)]).unwrap());
        assert!(hecho.contains("GLIFO-A"), "{hecho}");
        assert!(!hecho.contains("GLIFO-B"), "{hecho}");
        assert_eq!(crate::dudas(), dudas);
    }
}

#[test]
fn la_letra_que_pone_un_estado_con_un_nombre_se_recorta() {
    // Solo Chrome la encuentra; los demás siguen con la que había.
    let de_la_hoja = "/ExtGState << /G << /Font [/T 9] >> >> /Font << /T 5 0 R >>";
    let pdf = con_una_forma([de_la_hoja, "/G gs (a) Tj", "", ""]);
    let hecho = todo(&exportar(&pdf, &[(0, 1, 0)]).unwrap());
    assert!(hecho.contains("GLIFO-A"), "{hecho}");
    assert!(!hecho.contains("GLIFO-B"), "{hecho}");
    assert_eq!(crate::dudas(), 1);
}

#[test]
fn un_campo_pintado_no_busca_lo_que_su_dibujo_nombraba() {
    let mut d = Document::with_version("1.7");
    let suya = forma(&mut d, "(CAMPO) Tj");
    let dibujo = d.get_object_mut(suya).unwrap().as_stream_mut().unwrap();
    let grupo = dictionary! { "S" => "Transparency", "CS" => "R1" };
    dibujo.dict.set("OC", "R1");
    dibujo.dict.set("Group", grupo);
    let apariencia = dictionary! { "N" => suya };
    let campo = dictionary! { "Subtype" => "Widget", "Rect" => caja(), "AP" => apariencia };
    let recursos = dictionary! {
        "ColorSpace" => dictionary! { "R1" => vec!["Separation".into(), "TINTA".into()] },
        "Properties" => dictionary! { "R1" => dictionary! { "Name" => "CAPA" } },
    };
    let hoja = dictionary! { "Annots" => vec![campo.into()], "Resources" => recursos };
    let salida = exportar(&pdf(d, vec![hoja], Dictionary::new()), &[(0, 1, 0)]).unwrap();
    let hecho = todo(&salida);
    assert!(
        hecho.contains("CAMPO") && hecho.contains("/Transparency"),
        "{hecho}"
    );
    for uno in ["R1", "TINTA", "CAPA"] {
        assert!(!hecho.contains(uno), "{uno}\n{hecho}");
    }
    assert_eq!(crate::dudas(), 0);
}

#[test]
fn un_campo_que_se_esconde_al_volverse_parte_de_la_hoja_da_dudas() {
    let exportado = |[al_ver, base, lista]: [&str; 3], (capa_de, donde), escrito, banderas: i32| {
        let mut d = Document::with_version("1.7");
        let uso = dictionary! { "View" => dictionary! { "ViewState" => al_ver } };
        let capa = d.add_object(dictionary! { "Type" => "OCG", "Usage" => uso });
        let grupo = d.add_object(dictionary! { "Type" => "OCMD", "OCGs" => capa });
        let oc: Object = match capa_de {
            "un grupo" => grupo.into(),
            "un nombre" => "R1".into(),
            _ => capa.into(),
        };
        let suya = forma(&mut d, escrito);
        let apariencia = dictionary! { "N" => suya };
        let mut campo = dictionary! {
            "Subtype" => "Widget", "Rect" => caja(), "F" => banderas, "AP" => apariencia,
        };
        if donde == "el campo" {
            campo.set("OC", oc);
        } else {
            let dibujo = d.get_object_mut(suya).unwrap().as_stream_mut().unwrap();
            dibujo.dict.set("OC", oc);
        }
        let capas = dictionary! {
            "OCGs" => vec![capa.into()],
            "D" => dictionary! { "BaseState" => base, lista => vec![capa.into()] },
        };
        let hoja = dictionary! { "Annots" => vec![campo.into()] };
        let pdf = pdf(d, vec![hoja], dictionary! { "OCProperties" => capas });
        todo(&exportar(&pdf, &[(0, 1, 0)]).unwrap())
    };
    let encendida = ["ON", "ON", "ON"];
    let apagada = ["ON", "ON", "OFF"];
    for donde in ["el campo", "su dibujo"] {
        for (vista, capa_de, dudas) in [
            (encendida, "una capa", 0),
            (apagada, "una capa", 1),
            (["ON", "OFF", "Order"], "una capa", 1),
            (["OFF", "ON", "ON"], "una capa", 1),
            // De un grupo no se sabe si está escondido.
            (encendida, "un grupo", 1),
            // Un nombre no lo busca ningún visor.
            (apagada, "un nombre", 0),
        ] {
            let hecho = exportado(vista, (capa_de, donde), "(CAMPO) Tj", 0);
            assert!(hecho.contains("CAMPO"), "{hecho}");
            let caso = format!("{donde} {capa_de} {vista:?}");
            assert_eq!(crate::dudas(), dudas, "{caso}\n{hecho}");
        }
        // Lo que no se veía en ninguno no se esconde: `Hidden`, `NoView` y un dibujo vacío.
        for (escrito, banderas) in [("(CAMPO) Tj", 2), ("(CAMPO) Tj", 32), ("/Tx BMC EMC", 0)] {
            let hecho = exportado(apagada, ("una capa", donde), escrito, banderas);
            assert_eq!(crate::dudas(), 0, "{donde} {escrito} {banderas}\n{hecho}");
        }
        exportado(apagada, ("una capa", donde), "0 0 9 9 re f", 0);
        assert_eq!(crate::dudas(), 1, "{donde}");
    }
}

#[test]
fn el_color_que_nombra_otra_entrada_sale_con_ella() {
    let colores = |mas: &str| format!("/ColorSpace << /Im 4 0 R /Otro 4 0 R {mas} >>");
    let sombra = "/Shading << /S << /ShadingType 2 /ColorSpace /Im >> >>";
    for (de_la_hoja, hoja, dudas) in [
        // Solo Firefox lo sigue.
        (colores("/A /Im"), "/A cs", 1),
        (
            colores("/A [/Indexed /B 0 <00>] /B [/Pattern /Im]"),
            "/A cs",
            1,
        ),
        (format!("{} {sombra}", colores("")), "/S sh", 1),
        // Un círculo termina.
        (colores("/A /B /B /A"), "/A cs /Im cs", 1),
    ] {
        let pdf = con_una_forma([&de_la_hoja, hoja, "", ""]);
        let hecho = todo(&exportar(&pdf, &[(0, 1, 0)]).unwrap());
        assert!(
            hecho.contains("TINTA") && !hecho.contains("/Otro"),
            "{hecho}"
        );
        assert_eq!(crate::dudas(), dudas, "{de_la_hoja} {hoja}");
    }
}

#[test]
fn salen_las_hojas_de_la_lista_y_heredan_por_el_arbol() {
    for caso in casos() {
        let Ok(hojas) = caso.hojas else {
            continue;
        };
        for (i, hoja) in hojas.iter().enumerate() {
            crate::ESTADO.take();
            let lista: Vec<(u32, u16)> = hojas.iter().map(|hoja| (hoja.numero, 0)).collect();
            assert_eq!(crate::pruebas::poner_hojas(&lista), lista.len() as i32);
            let (puntero, largo) = meter(caso.pdf.as_bytes());
            let agregadas = crate::agregar_pdf(puntero, largo);
            assert_eq!(agregadas, lista.len() as i32, "{}", caso.nombre);
            pedir(1, 1, &[(0, i + 1, 0)]);
            let salida = siguiente().unwrap();
            let duda = crate::dudas() == 1;
            let sale = salida.page_iter().next().unwrap();
            let contenido = String::from_utf8(salida.get_page_content(sale)).unwrap();
            assert_eq!(contenido.trim(), hoja.contenido, "{}", caso.nombre);
            let caja = salida.get_dictionary(sale).unwrap().get(b"MediaBox");
            let caja = lectura::caja(&salida, caja.ok()).unwrap();
            let medida = hoja.medida.map(f64::from);
            assert_eq!(
                [caja[2] - caja[0], caja[3] - caja[1]],
                medida,
                "{}",
                caso.nombre
            );
            assert_eq!(duda, hoja.duda, "{}, hoja {}", caso.nombre, hoja.numero);
        }
    }
}

/// Va después de `muestra_leida_por_el_que_dibuja`, que deja la lista.
/// Las dos hojas del PDF, que son el 3 y el 4: su giro al salir y si da dudas.
fn giros_y_dudas(pdf: impl AsRef<[u8]>) -> [(i64, i32); 2] {
    [1, 2].map(|pagina| {
        let salida = una_de_dos(pdf.as_ref(), pagina);
        let sale = salida.page_iter().next().unwrap();
        let giro = salida.get_dictionary(sale).unwrap().get(b"Rotate");
        (giro.unwrap().as_i64().unwrap(), crate::dudas())
    })
}

fn una_de_dos(pdf: &[u8], pagina: usize) -> Document {
    crate::ESTADO.take();
    assert_eq!(crate::pruebas::poner_hojas(&[(3, 0), (4, 0)]), 2);
    let (puntero, largo) = meter(pdf);
    assert_eq!(crate::agregar_pdf(puntero, largo), 2);
    pedir(1, 1, &[(0, pagina, 0)]);
    siguiente().unwrap()
}

/// Con cada `antes` cambiado por su `ahora`, y con los objetos `demas`.
fn cambiado(cambios: &[(&str, &str)], demas: &[&str]) -> String {
    let mut objetos = DE_DOS_HOJAS.map(String::from).to_vec();
    for (antes, ahora) in cambios {
        let suyo = objetos.iter_mut().find(|objeto| objeto.contains(antes));
        let suyo = suyo.unwrap_or_else(|| panic!("{antes}"));
        *suyo = suyo.replacen(antes, ahora, 1);
    }
    let objetos: Vec<&str> = objetos.iter().map(String::as_str).collect();
    escribir(&[&objetos, demas].concat())
}

const DE_DOS_HOJAS: [&str; 7] = [
    "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
    "2 0 obj\n<< /Type /Pages /Kids [5 0 R 4 0 R] /Rotate 0 /MediaBox [0 0 9 9] /Resources 6 0 R >>\nendobj\n",
    "3 0 obj\n<< /Type /Page /Parent 5 0 R /Contents 7 0 R >>\nendobj\n",
    "4 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 7 0 R >>\nendobj\n",
    "5 0 obj\n<< /Type /Pages /Parent 2 0 R /Kids [3 0 R] >>\nendobj\n",
    "6 0 obj\n<< /ProcSet [/PDF] >>\nendobj\n",
    "7 0 obj\n<< /Length 1 >>\nstream\nn\nendstream\nendobj\n",
];

#[test]
fn si_no_se_pudo_leer_algo_del_arbol_hay_dudas() {
    let con_error = |cual: usize| {
        let malo = DE_DOS_HOJAS[cual].replacen(" >>\nendobj", " /X 1- >>\nendobj", 1);
        let mut objetos = DE_DOS_HOJAS;
        objetos[cual] = &malo;
        escribir(&objetos)
    };
    let sano = escribir(&DE_DOS_HOJAS);
    assert_eq!(giros_y_dudas(&sano), [(0, 0); 2]);
    // El catálogo, la raíz, un nodo de en medio y los recursos que heredan.
    for cual in [0, 1, 4, 5] {
        let [una, otra] = giros_y_dudas(con_error(cual));
        assert_eq!((una.1, otra.1), (1, 1), "{}", DE_DOS_HOJAS[cual]);
    }
    // Lo que de veras no está no le falta a nadie.
    let sin_uno = sano.replace("[5 0 R 4 0 R]", "[9 0 R 5 0 R 4 0 R]");
    assert_eq!(giros_y_dudas(&sin_uno), [(0, 0); 2]);
    // hayro no sigue una lista escrita en un objeto que solo lleva a otro.
    let [_, raiz, ..] = DE_DOS_HOJAS;
    let raiz = raiz.replace("[5 0 R 4 0 R]", "8 0 R");
    let mut objetos = DE_DOS_HOJAS.to_vec();
    objetos[1] = &raiz;
    objetos.extend([
        "8 0 obj\n10 0 R\nendobj\n",
        "10 0 obj\n[5 0 R 4 0 R]\nendobj\n",
    ]);
    assert_eq!(giros_y_dudas(escribir(&objetos)), [(0, 1); 2]);
}

#[test]
fn si_otro_lector_pudo_llegar_por_otro_camino_hay_dudas() {
    let sin_padres = [
        ("/Page /Parent 5 0 R", "/Page"),
        ("/Page /Parent 2 0 R", "/Page"),
        ("/MediaBox [0 0 9 9] /Resources 6 0 R", ""),
        ("/Rotate 0", ""),
    ];
    let con = |cambios: &[(&str, &str)], demas: &[&str]| {
        giros_y_dudas(cambiado(&[&sin_padres, cambios].concat(), demas))
    };
    assert_eq!(con(&[], &[]), [(0, 0); 2]);
    // Con el catálogo que decía el archivo ilegible se usa otro.
    let otro = "8 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n";
    let sin_leer = ("/Pages 2 0 R", "/Pages 2 0 R /X 1-");
    assert_eq!(con(&[sin_leer], &[otro]), [(0, 1); 2]);
    // La primera vez que sale la hoja es en un nodo ilegible, y después en la raíz.
    let nodo = "8 0 obj\n<< /Type /Pages /Kids [3 0 R] /Rotate 90 /X 1- >>\nendobj\n";
    let hijos = ("[5 0 R 4 0 R]", "[8 0 R 3 0 R 4 0 R]");
    assert_eq!(con(&[hijos], &[nodo]), [(0, 1); 2]);
    // Lo mismo, con la lista de la raíz escrita aparte. Si lo ilegible es una hoja, las demás no pierden nada.
    let aparte = ("[5 0 R 4 0 R]", "10 0 R");
    let lista = "10 0 obj\n[8 0 R 3 0 R 4 0 R]\nendobj\n";
    assert_eq!(con(&[aparte], &[nodo, lista]), [(0, 1); 2]);
    assert_eq!(
        con(&[aparte], &["10 0 obj\n[5 0 R 4 0 R 1-]\nendobj\n"]),
        [(0, 1); 2]
    );
    let ilegible = [
        ("/Contents 7 0 R", "/Contents 7 0 R /X 1-"),
        ("[5 0 R 4 0 R]", "[3 0 R 4 0 R]"),
    ];
    let pdf = cambiado(&ilegible, &[]);
    una_de_dos(pdf.as_bytes(), 2);
    assert_eq!(crate::dudas(), 0);
    // La raíz dice tener un padre.
    let padre = "8 0 obj\n<< /Rotate 90 >>\nendobj\n";
    let con_padre = cambiado(
        &[("/Rotate 0", ""), ("/Kids [5", "/Parent 8 0 R /Kids [5")],
        &[padre],
    );
    assert_eq!(giros_y_dudas(con_padre), [(0, 1); 2]);
    // Una hoja a la que no se llega.
    let sin_ella = ("[5 0 R 4 0 R]", "[5 0 R]");
    assert_eq!(con(&[sin_ella], &[]), [(0, 0), (0, 1)]);
    // Su medida no se pudo leer y nadie más le da una.
    let suya = ("/Contents", "/MediaBox 8 0 R /Contents");
    let medida = "8 0 obj\n[0 0 9 9 1-]\nendobj\n";
    assert_eq!(con(&[suya], &[medida]), [(0, 1), (0, 0)]);
}

#[test]
fn se_lee_del_arbol_lo_mismo_que_lee_el_que_dibuja() {
    // Un nodo escrito como un flujo.
    let de_flujo = |cual: &str| {
        let cambio = format!("/Rotate 90 /Length 1 {cual}");
        let pdf = cambiado(&[(cual, &cambio)], &[]);
        let (antes, sigue) = pdf.split_once(&cambio).unwrap();
        let (suyo, sigue) = sigue.split_once("endobj").unwrap();
        format!("{antes}{cambio}{suyo}stream\nn\nendstream\nendobj{sigue}")
    };
    let raiz = de_flujo("/Kids [5 0 R 4 0 R]").replacen("/Rotate 0", "", 1);
    assert_eq!(giros_y_dudas(raiz), [(90, 0); 2]);
    assert_eq!(giros_y_dudas(de_flujo("/Kids [3 0 R]")), [(90, 0), (0, 0)]);
    // Lo que otra versión guardada borró, hayro lo sigue leyendo.
    let giro = "8 0 obj\n90\nendobj\n";
    let aparte = cambiado(&[("/Rotate 0", "/Rotate 8 0 R")], &[giro]);
    assert_eq!(giros_y_dudas(&aparte), [(90, 0); 2]);
    assert_eq!(giros_y_dudas(agregar(&aparte, &[], &[8], "")), [(0, 1); 2]);
    // Y no sigue un número escrito en un objeto que solo lleva a otro.
    let lejos = ["8 0 obj\n10 0 R\nendobj\n", "10 0 obj\n30\nendobj\n"];
    let suya = ("/Contents", "/MediaBox [0 0 8 0 R 9] /Contents");
    assert_eq!(giros_y_dudas(cambiado(&[suya], &lejos)), [(0, 1), (0, 0)]);
}

#[test]
fn lo_que_se_enmienda_da_dudas_si_otro_lector_lo_entiende_a_su_modo() {
    let caja = "/MediaBox [0 0 9 9]";
    let casos = [
        (caja, "/MediaBox [0 0 3)00 9]", [1, 1]),
        (caja, "/MediaBox [0 0 3 >00 9]", [1, 1]),
        (caja, "/MediaBox [0 0 3 x00 9]", [1, 1]),
        (caja, "/MediaBox [0 0 % a) b\n 9 9 ]", [0, 0]),
        ("/Rotate 0", "/Rotate 0 suelta", [0, 0]),
        ("/Rotate 0", "/Rotate 0 /Otra /Una suelta", [0, 0]),
        ("/Rotate 0", "/Rotate 0 tuya", [1, 1]),
        ("/Rotate 0", "/Rotate suelta 0", [1, 1]),
        ("/Rotate 0", "/Rotate 0 suelta % otra) t\n", [0, 0]),
        ("/Length 1", "/Length 1 /Otra [suelta]", [1, 1]),
        ("/Length 1", "/Length 1 tuya", [1, 1]),
        ("/Length 1", "/Length 8 0 R /Otra 1 suelta", [0, 0]),
        ("/ProcSet [/PDF]", "/ProcSet [/PDF)]", [1, 1]),
    ];
    for (antes, ahora, dudas) in casos {
        let hechas = giros_y_dudas(cambiado(&[(antes, ahora)], &["8 0 obj\n1\nendobj\n"]));
        assert_eq!(hechas.map(|(_, dudas)| dudas), dudas, "{ahora}");
    }
}

#[test]
fn un_estado_enmendado_da_dudas_a_la_hoja_que_lo_usa() {
    let estado = ("/ProcSet [/PDF]", "/ExtGState << /G 8 0 R >>");
    let usado = ("/Length 1 >>\nstream\nn", "/Length 5 >>\nstream\n/G gs");
    let hojas = |ancho: &str| {
        let suyo = format!("8 0 obj\n<< /LW {ancho} >>\nendobj\n");
        giros_y_dudas(cambiado(&[estado, usado], &[&suyo])).map(|(_, dudas)| dudas)
    };
    assert_eq!(hojas("9"), [0, 0]);
    assert_eq!(hojas("tuya 9"), [1, 1]);
}

#[test]
fn lo_definido_donde_no_todos_miran_da_dudas() {
    let girada = DE_DOS_HOJAS[2].replace("/Contents", "/Rotate 90 /Contents");
    let otra = agregar(&escribir(&DE_DOS_HOJAS), &[&girada], &[], "");
    let sana = [(90, 0), (0, 0)];
    assert_eq!(giros_y_dudas(otra.clone()), sana);
    // hayro encuentra el índice o rehace uno: igual toma la última.
    assert_eq!(giros_y_dudas(otra.clone() + &"\0".repeat(2000)), sana);
    assert_eq!(giros_y_dudas(otra.replacen('\n', "\n%\n", 1)), sana);
    assert_eq!(giros_y_dudas(otra.replace("startxref", "")), sana);
    // Dentro de otro flujo solo la ve quien rehace el índice.
    let largo = girada.len();
    let adjunto = format!("8 0 obj\n<< /Length {largo} >>\nstream\n{girada}endstream\nendobj\n");
    let con_adjunto = agregar(&escribir(&DE_DOS_HOJAS), &[&adjunto], &[], "");
    assert_eq!(giros_y_dudas(&con_adjunto), [(0, 0), (0, 0)]);
    let sin_indice = con_adjunto.replace("startxref", "");
    assert_eq!(giros_y_dudas(sin_indice), [(0, 1), (0, 0)]);
    // Aunque esté dentro de un flujo, no importa si después viene otra o si el índice sirve.
    let antes = agregar(
        "%PDF-1.4\n",
        &[&[adjunto.as_str()], &DE_DOS_HOJAS[..]].concat(),
        &[],
        "",
    );
    assert_eq!(giros_y_dudas(antes.replace("startxref", "")), [(0, 0); 2]);
    // El índice dice cuál vale; si algo más está roto, aquí se rehace y manda la última.
    let sobra = |antes: String| agregar(&(antes + &girada), &[], &[], "");
    assert_eq!(giros_y_dudas(sobra(escribir(&DE_DOS_HOJAS))), [(0, 0); 2]);
    let citado = ("/Type /Catalog", "/Type /Catalog /Otra 8 0 R");
    let rota = cambiado(&[citado], &["8 0 obj\n<< /A 1 suelta >>\nendobj\n"]);
    assert_eq!(giros_y_dudas(sobra(rota.clone())), [(90, 1), (0, 0)]);
    let sin_tamano = sobra(rota.clone()).replace("/Size 20", "        ");
    assert_eq!(giros_y_dudas(sin_tamano), [(90, 1), (0, 0)]);
    let adjunto = adjunto.replace("8 0 obj", "9 0 obj");
    assert_eq!(
        giros_y_dudas(agregar(&rota, &[&adjunto], &[], "")),
        [(0, 0); 2]
    );
    // Cada versión acaba en su propio `endobj`, no en uno que traiga dentro.
    let flujo = |cual: &str| format!("/Length 11 >>\nstream\n%endobj\n{cual} n\n");
    let cambios = [citado, ("/Length 1 >>\nstream\nn\n", &flujo("q"))];
    let una = cambiado(&cambios, &["8 0 obj\n<< /A 1 suelta >>\nendobj\n"]);
    let otra_que_sobra = format!("7 0 obj\n<< {}endstream\nendobj\n", flujo("Q"));
    let con_dos = agregar(&(una + &otra_que_sobra), &[], &[], "");
    assert_eq!(giros_y_dudas(con_dos).map(|(_, dudas)| dudas), [1, 1]);
    let dos_iguales = agregar(&(rota + DE_DOS_HOJAS[2]), &[], &[], "");
    assert_eq!(giros_y_dudas(dos_iguales), [(0, 0); 2]);
    let sin_tamano = sobra(escribir(&DE_DOS_HOJAS)).replace("/Size 20", "        ");
    assert_eq!(giros_y_dudas(sin_tamano), [(90, 1), (0, 0)]);
    // Si el índice ya decía la última, no hay de qué dudar.
    let rota = cambiado(&[citado], &["8 0 obj\n<< /A 1 suelta >>\nendobj\n"]);
    let otra_rota = agregar(&rota, &[&girada], &[], "");
    assert_eq!(giros_y_dudas(&otra_rota), sana);
    assert_eq!(giros_y_dudas(otra_rota.replacen('%', "basura\n%", 1)), sana);
    // Suelta y después dentro de un flujo de objetos.
    let en_flujo = |objeto: &str| {
        let (numero, resto) = objeto.split_once(" 0 obj\n").unwrap();
        let dentro = format!("{numero} 0 {}", resto.replace("\nendobj\n", ""));
        let largo = dentro.len();
        format!(
            "9 0 obj\n<< /Type /ObjStm /N 1 /First 4 /Length {largo} >>\nstream\n{dentro}\nendstream\nendobj\n"
        )
    };
    let arbol = DE_DOS_HOJAS[1].replace("/Rotate 0", "/Rotate 90");
    let con = |antes: &str, objeto: &str| agregar(antes, &[&en_flujo(objeto)], &[], "");
    assert_eq!(giros_y_dudas(con(&rota, &girada)), [(90, 1), (0, 0)]);
    assert_eq!(giros_y_dudas(con(&rota, &arbol)), [(90, 1); 2]);
    // Si el índice dice que vale esa, tampoco.
    let mut pdf = rota[..rota.rfind("xref\n0 1").unwrap()].to_string();
    let lugar_del_nueve = pdf.len();
    pdf += &en_flujo(&girada);
    let entradas = (1..=9).map(|numero| match numero {
        3 => "02000900".to_string(),
        9 => format!("01{lugar_del_nueve:04x}00"),
        _ => format!("01{:04x}00", rota.find(&format!("{numero} 0 obj")).unwrap()),
    });
    let entradas = format!("00000000{}>", entradas.collect::<String>());
    let (inicio, largo) = (pdf.len(), entradas.len());
    pdf += &format!(
        "10 0 obj\n<< /Type /XRef /Size 10 /W [1 2 1] /Root 1 0 R /Filter /ASCIIHexDecode /Length {largo} >>\nstream\n{entradas}\nendstream\nendobj\nstartxref\n{inicio}\n%%EOF\n"
    );
    assert_eq!(giros_y_dudas(&pdf), sana);
    assert_eq!(
        giros_y_dudas(pdf.replace("startxref", "")),
        [(90, 1), (0, 0)]
    );
    // Con una entrada mala hayro no le cree a ninguna: manda la suelta, o la que esté dentro de otro flujo.
    let mal_dicho = |pdf: &str, numero: u32| {
        let lugar = pdf.find(&format!("\n{numero} 0 obj")).unwrap() + 1;
        let [bien, mal] = [lugar, 3].map(|lugar| format!("{lugar:010} 00000 n"));
        let hexadecimal = format!("01{lugar:04x}00");
        pdf.replace(&bien, &mal).replace(&hexadecimal, "01000300")
    };
    assert_eq!(giros_y_dudas(mal_dicho(&pdf, 8)), [(90, 1), (0, 0)]);
    let ajeno = "8 0 obj\n<< >>\nendobj\n";
    let sano = cambiado(&[], &[ajeno, &adjunto]);
    assert_eq!(giros_y_dudas(&sano), [(0, 0); 2]);
    assert_eq!(giros_y_dudas(mal_dicho(&sano, 8)), [(0, 1), (0, 0)]);
    assert_eq!(giros_y_dudas(mal_dicho(&sano, 7)), [(0, 1), (0, 0)]);
    assert_eq!(
        giros_y_dudas(mal_dicho(&cambiado(&[], &[ajeno]), 8)),
        [(0, 0); 2]
    );
    let suyo = escribir(&DE_DOS_HOJAS);
    let lugar = format!("{:010} 0000", suyo.find("3 0 obj").unwrap());
    let otra_generacion = suyo.replace(&format!("{lugar}0"), &format!("{lugar}1"));
    assert_ne!(suyo, otra_generacion);
    assert_eq!(giros_y_dudas(otra_generacion), [(0, 1), (0, 0)]);
    // Si el índice sirve, los dos se saltan lo que viene después, aunque a la otra hoja le falte algo.
    let sin_contenido = cambiado(&[("/Contents 7 0 R", "/Contents 99 0 R")], &[]);
    let despues = DE_DOS_HOJAS[3].replace("/Contents", "/Rotate 90 /Contents");
    assert_eq!(giros_y_dudas(sin_contenido + &despues), [(0, 1), (0, 0)]);
    // Si solo está ahí, no hay otra con la que se confunda.
    let sin_suelta = [citado, ("3 0 obj", "10 0 obj")];
    let sin_suelta = cambiado(&sin_suelta, &["8 0 obj\n<< /A 1 suelta >>\nendobj\n"]);
    assert_eq!(giros_y_dudas(con(&sin_suelta, &girada)), sana);
    // Con el índice anterior los dos ven la de antes.
    let ultimo = otra.rfind("startxref").unwrap();
    assert_eq!(giros_y_dudas(&otra[..ultimo]), [(0, 0), (0, 0)]);
    // Ese índice da por borrado el árbol: aquí se rehace y hayro no ve lo que sigue.
    let sin_arbol = agregar(&escribir(&DE_DOS_HOJAS), &[], &[2], "");
    assert_eq!(giros_y_dudas(&sin_arbol).map(|(_, dudas)| dudas), [1, 1]);
    assert_eq!(giros_y_dudas(sin_arbol + &arbol), [(90, 1); 2]);
    let sin_arbol = escribir(&[&DE_DOS_HOJAS[..1], &DE_DOS_HOJAS[2..]].concat());
    assert_eq!(giros_y_dudas(sin_arbol + &en_flujo(&arbol)), [(90, 1); 2]);
    let a_medio_renglon = otra
        .replace("startxref", "")
        .replace(&girada, &format!("<<>> {girada}"));
    assert_eq!(giros_y_dudas(a_medio_renglon)[0].1, 1);
}

#[test]
fn citar_algo_borrado_que_nunca_estuvo_no_da_dudas() {
    let hijos = ("[5 0 R 4 0 R]", "[5 0 R 8 0 R 4 0 R]");
    let pdf = agregar(&cambiado(&[hijos], &[]), &[], &[8], "");
    assert_eq!(giros_y_dudas(pdf), [(0, 0); 2]);
}

#[test]
fn lo_que_no_son_recursos_no_tapa_los_heredados() {
    let suyos = ("/Contents", "/Resources 5 /Contents");
    // El `/Size` miente: un objeto nuevo no puede caerle encima a uno que ya estaba.
    let pdf = cambiado(
        &[
            ("/Resources 6 0 R", "/Resources << /ProcSet [/PDF] >>"),
            suyos,
        ],
        &[],
    );
    let pdf = pdf.replace("/Size 20", "/Size 3");
    for (pagina, dudas) in [(1, 1), (2, 0)] {
        let salida = una_de_dos(pdf.as_bytes(), pagina);
        assert_eq!(crate::dudas(), dudas);
        let sale = salida.page_iter().next().unwrap();
        assert_eq!(salida.get_page_content(sale).trim_ascii(), b"n");
        let recursos = lectura::hijo(&salida, salida.get_dictionary(sale).unwrap(), b"Resources");
        assert!(recursos.unwrap().has(b"ProcSet"));
    }
}

#[test]
fn lo_ilegible_dentro_de_un_flujo_de_objetos_da_dudas() {
    let con = |giro: &str| {
        let objetos = [
            (1, "<< /Type /Catalog /Pages 2 0 R >>"),
            (
                2,
                "<< /Type /Pages /Kids [3 0 R 4 0 R] /MediaBox [0 0 9 9] /Rotate 8 0 R >>",
            ),
            (3, "<< /Type /Page /Parent 2 0 R >>"),
            (4, "<< /Type /Page /Parent 2 0 R >>"),
            (8, giro),
        ];
        let (mut lugares, mut cuerpo) = (String::new(), String::new());
        for (numero, objeto) in objetos {
            lugares += &format!("{numero} {} ", cuerpo.len());
            cuerpo += &format!("{objeto} ");
        }
        let largo = lugares.len() + cuerpo.len();
        let mut pdf = format!(
            "%PDF-1.5\n9 0 obj\n<< /Type /ObjStm /N 5 /First {} /Length {largo} >>\nstream\n{lugares}{cuerpo}\nendstream\nendobj\n",
            lugares.len()
        )
        .into_bytes();
        let indice = pdf.len();
        let mut entradas = [[0_u8; 4]; 11];
        for (lugar, (numero, _)) in (0..).zip(objetos) {
            entradas[numero] = [2, 0, 9, lugar];
        }
        entradas[9] = [1, 0, 9, 0];
        let [.., alto, bajo] = indice.to_be_bytes();
        entradas[10] = [1, alto, bajo, 0];
        pdf.extend(
            b"10 0 obj\n<< /Type /XRef /Size 11 /W [1 2 1] /Root 1 0 R /Length 44 >>\nstream\n",
        );
        pdf.extend(entradas.concat());
        pdf.extend(format!("\nendstream\nendobj\nstartxref\n{indice}\n%%EOF\n").bytes());
        pdf
    };
    assert_eq!(giros_y_dudas(con("90")), [(90, 0); 2]);
    assert_eq!(giros_y_dudas(con("{90}")), [(0, 1); 2]);
}

#[test]
fn el_giro_vale_aunque_traiga_decimales() {
    let con = |de_la_raiz: &str, de_la_hoja: &str| {
        let [_, raiz, tres, ..] = DE_DOS_HOJAS;
        let raiz = raiz.replace("/Rotate 0", de_la_raiz);
        let tres = tres.replace("/Contents", &format!("{de_la_hoja} /Contents"));
        let mut objetos = DE_DOS_HOJAS;
        (objetos[1], objetos[2]) = (&raiz, &tres);
        giros_y_dudas(escribir(&objetos))
    };
    assert_eq!(con("/Rotate 180", "/Rotate 90.0"), [(90, 0), (180, 0)]);
    assert_eq!(con("/Rotate 270.0", ""), [(270, 0); 2]);
    // Lo que no es un giro no cuenta: queda el de la raíz, y otro visor puede ver otra cosa.
    assert_eq!(con("/Rotate 180", "/Rotate /No"), [(180, 1), (180, 0)]);
    assert_eq!(
        con("/Rotate 180", "/Rotate 9999999999"),
        [(180, 1), (180, 0)]
    );
}

#[test]
#[ignore = "pide la muestra de PDF de pdf.js"]
fn muestra_leida_por_el_que_arma() {
    let leido = std::fs::read_to_string(casos::LEIDO).unwrap();
    let leido: BTreeMap<&str, &str> = leido
        .lines()
        .map(|renglon| renglon.split_once('\t').unwrap())
        .collect();
    let hechos = casos::con_la_muestra(|nombre, bytes| {
        let hojas: Vec<(ObjectId, &str)> = leido[nombre]
            .split(';')
            .filter_map(|hoja| {
                let mut partes = hoja.split(' ');
                let numero = partes.next()?.parse().ok()?;
                Some(((numero, partes.next()?.parse().ok()?), partes.next()?))
            })
            .collect();
        if hojas.is_empty() {
            return vec![format!("no abre en el que dibuja: {}", leido[nombre])];
        }
        let lista = hojas.iter().map(|&(id, _)| id).collect();
        let fuente = match crate::documento::Fuente::abrir(bytes, lista) {
            Ok(fuente) => fuente,
            Err(error) => return vec![format!("no abre en el que arma: {error}")],
        };
        let distinta = |&(id, esperado): &(ObjectId, &str)| {
            let suyo = casos::huella(&fuente.contenido(id));
            (suyo != esperado).then(|| format!("hoja {id:?}: {esperado} y aquí {suyo}"))
        };
        let distintas = hojas.iter().filter_map(distinta);
        distintas.chain(fuente.con_otra_herencia()).collect()
    });
    let mut iguales = 0;
    for (nombre, fallas) in &hechos {
        match fallas.as_deref() {
            Some([]) => iguales += 1,
            fallas => println!("{nombre}: {fallas:?}"),
        }
    }
    println!("{iguales} de {} iguales", hechos.len());
}
