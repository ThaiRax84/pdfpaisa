mod campos;
mod carga;
#[path = "../../comun.rs"]
mod comun;
mod contenido;
mod deflate;
mod documento;
mod errores;
mod herencia;
mod hoja;
mod imagenes;
mod incrustadas;
mod jp2;
mod jpg;
mod lectura;
mod letras;
mod limpieza;
mod palabras;
mod recorte;
mod sellos;
mod sobras;
mod tabla;
mod tablas;
mod valor;
mod visores;
mod zip;

use documento::{Eleccion, Fuente};
use errores::{
    DEMASIADO_GRANDE, NO_ES_PDF, QUEDO_ALGO, Resultado, SIN_ESA_PAGINA, SIN_PAGINAS,
    TEXTO_IMPOSIBLE,
};
use limpieza::Limpieza;
use lopdf::{Document, ObjectId};
use sellos::{Formato, Horizontal, Marca, Numeracion, Vertical};
use std::cell::RefCell;
use std::collections::HashMap;

// Los dos motores comparten `comun`: sus códigos no pueden separarse de los de `errores`.
const _: () = assert!(
    comun::NO_ES_PDF == errores::NO_ES_PDF && comun::CON_CONTRASENA == errores::CON_CONTRASENA
);

struct Salida {
    hojas: Vec<Eleccion>,
    /// Número de su primera hoja y el total que se escribe: pueden contar varias salidas.
    inicio: u32,
    total: u32,
}

#[derive(Default)]
struct Estado {
    /// `None` si ninguna salida que falte la usa.
    fuentes: Vec<Option<Fuente>>,
    /// Las del PDF que se va a agregar.
    hojas: Vec<ObjectId>,
    salidas: Vec<Salida>,
    ultimas: HashMap<usize, usize>,
    hechas: usize,
    numeracion: Option<Numeracion>,
    marca: Option<Marca>,
    nombre: Option<String>,
    archivos: Vec<(String, Vec<u8>)>,
    lista: Vec<u8>,
    avisos: Limpieza,
}

thread_local! {
    static ESTADO: RefCell<Estado> = RefCell::default();
}

// Sin importaciones no hay azar: ceros. lopdf los pide al comprobar contraseñas, en bytes que no compara, y este motor nunca cifra.
#[unsafe(no_mangle)]
unsafe extern "Rust" fn __getrandom_v03_custom(
    destino: *mut u8,
    largo: usize,
) -> Result<(), getrandom::Error> {
    // SAFETY: getrandom garantiza que `destino` admite `largo` bytes.
    unsafe { destino.write_bytes(0, largo) };
    Ok(())
}

// Lo exportado devuelve un número o un error negativo.
fn numero(resultado: Resultado<usize>) -> i32 {
    resultado
        .and_then(|n| i32::try_from(n).map_err(|_| DEMASIADO_GRANDE))
        .unwrap_or_else(|error| error)
}

fn con_estado(accion: impl FnOnce(&mut Estado) -> Resultado<usize>) -> i32 {
    ESTADO.with_borrow_mut(|estado| numero(accion(estado)))
}

fn entrada(puntero: *const u8, largo: usize) -> Resultado<Vec<u8>> {
    comun::recibida(puntero, largo).ok_or(NO_ES_PDF)
}

fn texto(puntero: *const u8, largo: usize) -> Resultado<String> {
    String::from_utf8(entrada(puntero, largo)?).map_err(|_| TEXTO_IMPOSIBLE)
}

#[unsafe(no_mangle)]
pub extern "C" fn contar(puntero: *const u8, largo: usize) -> i32 {
    numero(paginas(puntero, largo))
}

fn paginas(puntero: *const u8, largo: usize) -> Resultado<usize> {
    let documento = carga::cargar(&entrada(puntero, largo)?)?.documento;
    match documento.page_iter().count() {
        0 => Err(NO_ES_PDF),
        total => Ok(total),
    }
}

fn agregar(puntero: *const u8, largo: usize, leer: impl FnOnce(&[u8]) -> Resultado<Fuente>) -> i32 {
    con_estado(|estado| {
        // Se sueltan al final: si algo chico ocupara su lugar, el archivo siguiente no cabría ahí.
        let bytes = entrada(puntero, largo)?;
        let fuente = leer(&bytes)?;
        let total = fuente.total();
        estado.fuentes.push(Some(fuente));
        Ok(total)
    })
}

/// Va antes de `agregar_pdf`: la lista que entrega `hojas` en el que dibuja, con esos mismos bytes.
#[unsafe(no_mangle)]
pub extern "C" fn con_hojas(puntero: *const u8, largo: usize) -> i32 {
    con_estado(|estado| {
        let bytes = entrada(puntero, largo)?;
        estado.hojas = numeros_de_hoja(&bytes).ok_or(SIN_ESA_PAGINA)?;
        Ok(estado.hojas.len())
    })
}

fn numeros_de_hoja(bytes: &[u8]) -> Option<Vec<ObjectId>> {
    let (numeros, []) = bytes.as_chunks::<4>() else {
        return None;
    };
    let (hojas, []) = numeros.as_chunks::<2>() else {
        return None;
    };
    let hoja = |&[numero, generacion]: &[[u8; 4]; 2]| {
        let generacion = u32::from_le_bytes(generacion).try_into().ok()?;
        Some((u32::from_le_bytes(numero), generacion))
    };
    hojas.iter().map(hoja).collect()
}

#[unsafe(no_mangle)]
pub extern "C" fn agregar_pdf(puntero: *const u8, largo: usize) -> i32 {
    let hojas = ESTADO.with_borrow_mut(|estado| std::mem::take(&mut estado.hojas));
    agregar(puntero, largo, |bytes| Fuente::abrir(bytes, hojas))
}

/// Un documento hecho aquí: su árbol no puede venir dañado.
fn de_imagen(documento: Document) -> Resultado<Fuente> {
    let hojas = documento.page_iter().collect();
    Fuente::de_documento(documento, hojas)
}

#[unsafe(no_mangle)]
pub extern "C" fn agregar_jpg(puntero: *const u8, largo: usize) -> i32 {
    agregar(puntero, largo, |bytes| {
        de_imagen(imagenes::desde_jpg(bytes)?)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn agregar_pixeles(puntero: *const u8, largo: usize, ancho: u32, alto: u32) -> i32 {
    agregar(puntero, largo, |bytes| {
        de_imagen(imagenes::desde_pixeles(bytes, ancho, alto)?)
    })
}

/// Se pregunta antes de exportar, que suelta los archivos.
#[unsafe(no_mangle)]
pub extern "C" fn formularios() -> i32 {
    con_estado(|estado| {
        let mut hojas = estado.salidas.iter().flat_map(|salida| &salida.hojas);
        let se_podia_llenar = hojas.any(|hoja| {
            let fuente = estado.fuentes.get(hoja.archivo).and_then(Option::as_ref);
            fuente.is_some_and(|fuente| fuente.se_podia_llenar(hoja.pagina))
        });
        Ok(usize::from(se_podia_llenar))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn nueva_salida(inicio: u32, total: u32) -> i32 {
    con_estado(|estado| {
        estado.salidas.push(Salida {
            hojas: Vec::new(),
            inicio,
            total,
        });
        Ok(estado.salidas.len() - 1)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pagina(archivo: usize, pagina: usize, giro: i32) -> i32 {
    con_estado(|estado| {
        let ultima = estado.salidas.len().checked_sub(1).ok_or(SIN_PAGINAS)?;
        estado.ultimas.insert(archivo, ultima);
        let hojas = &mut estado.salidas[ultima].hojas;
        hojas.push(Eleccion {
            archivo,
            pagina,
            giro: giro.into(),
        });
        Ok(hojas.len())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn numerar(vertical: u32, horizontal: u32, formato: u32, tamano: f32) -> i32 {
    con_estado(|estado| {
        let pedida = numeracion(vertical, horizontal, formato, tamano);
        estado.numeracion = Some(pedida.ok_or(DEMASIADO_GRANDE)?);
        Ok(0)
    })
}

fn numeracion(vertical: u32, horizontal: u32, formato: u32, tamano: f32) -> Option<Numeracion> {
    Some(Numeracion {
        vertical: match vertical {
            0 => Vertical::Arriba,
            1 => Vertical::Abajo,
            _ => return None,
        },
        horizontal: match horizontal {
            0 => Horizontal::Izquierda,
            1 => Horizontal::Centro,
            2 => Horizontal::Derecha,
            _ => return None,
        },
        formato: match formato {
            0 => Formato::Numero,
            1 => Formato::NumeroDeTotal,
            2 => Formato::PaginaNumeroDeTotal,
            _ => return None,
        },
        tamano,
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn marcar(puntero: *const u8, largo: usize, tamano: f32, opacidad: f32) -> i32 {
    con_estado(|estado| {
        estado.marca = Some(Marca {
            texto: texto(puntero, largo)?,
            tamano,
            opacidad,
        });
        Ok(0)
    })
}

/// Arma la salida que sigue y devuelve lo que pesa. La anterior se suelta: ya se recogió.
#[unsafe(no_mangle)]
pub extern "C" fn exportar() -> i32 {
    con_estado(|estado| {
        estado.lista = Vec::new();
        (estado.lista, estado.avisos) = una_salida(estado, estado.hechas)?;
        estado.hechas += 1;
        Ok(estado.lista.len())
    })
}

/// Si en la última salida queda algo que no se pudo leer o que se cita y no existe.
#[unsafe(no_mangle)]
pub extern "C" fn dudas() -> i32 {
    con_estado(|estado| Ok(usize::from(estado.avisos.dudas)))
}

#[unsafe(no_mangle)]
pub extern "C" fn campos_sin_dibujo() -> i32 {
    con_estado(|estado| Ok(estado.avisos.campos_sin_dibujo))
}

fn una_salida(estado: &mut Estado, esta: usize) -> Resultado<(Vec<u8>, Limpieza)> {
    let salida = estado.salidas.get(esta).ok_or(SIN_PAGINAS)?;
    let sigue = |archivo| estado.ultimas.get(&archivo) > Some(&esta);
    let mut armado = documento::armar(&mut estado.fuentes, &salida.hojas, sigue)?;
    let (documento, paginas) = (&mut armado.documento, &armado.paginas);
    // Limpiar puede cambiar los contenidos de una hoja por otros: se miran antes.
    let mut contenidos = paginas
        .iter()
        .flat_map(|&hoja| documento.get_page_contents(hoja));
    let contenido_dudoso = contenidos.any(|contenido| armado.dudosos.contains(&contenido));
    let mut avisos = limpieza::limpiar(documento, paginas, &armado.antes)?;
    let mut dudosos = armado.dudosos.iter();
    avisos.dudas |= contenido_dudoso
        || dudosos.any(|flujo| documento.objects.contains_key(flujo))
        || armado.hojas_dudosas
        || limpieza::falta_algo(documento, paginas, armado.fuera);
    // Lo que no se pudo leer conserva todos sus recursos: podrían ser de una hoja que no sale.
    if avisos.conserva_de_mas && armado.faltan_hojas {
        return Err(QUEDO_ALGO);
    }
    // Los sellos van después de limpiar, que pinta los campos: así quedan encima de ellos.
    if let Some(numeracion) = &estado.numeracion {
        sellos::numerar(documento, paginas, numeracion, salida.inicio, salida.total)?;
    }
    if let Some(marca) = &estado.marca {
        sellos::marcar(documento, paginas, marca)?;
    }
    let esperadas = paginas.len();
    let bytes = documento::guardar(armado)?;
    limpieza::revisar(&bytes, esperadas)?;
    Ok((bytes, avisos))
}

#[unsafe(no_mangle)]
pub extern "C" fn salida() -> *const u8 {
    ESTADO.with_borrow(|estado| estado.lista.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn nombre(puntero: *const u8, largo: usize) -> i32 {
    con_estado(|estado| {
        estado.nombre = Some(texto(puntero, largo)?);
        Ok(0)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn contenido(puntero: *const u8, largo: usize) -> i32 {
    con_estado(|estado| {
        let bytes = entrada(puntero, largo)?;
        let nombre = estado.nombre.take().ok_or(TEXTO_IMPOSIBLE)?;
        estado.archivos.push((nombre, bytes));
        Ok(estado.archivos.len())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn empacar() -> i32 {
    con_estado(|estado| {
        estado.lista = Vec::new();
        let archivos = std::mem::take(&mut estado.archivos);
        let entradas: Vec<zip::Entrada> = archivos
            .iter()
            .map(|(nombre, bytes)| zip::Entrada { nombre, bytes })
            .collect();
        estado.lista = zip::empacar(&entradas)?;
        Ok(estado.lista.len())
    })
}

#[cfg(test)]
#[path = "../../casos.rs"]
mod casos;
#[cfg(test)]
mod recorrido;

#[cfg(test)]
pub mod pruebas {
    use super::*;
    use crate::errores::{CON_CONTRASENA, NO_ES_PDF, SIN_ESA_PAGINA};
    use documento::pruebas::{base, bytes};
    use lopdf::dictionary;

    fn meter(datos: &[u8]) -> (*const u8, usize) {
        let puntero = comun::reservar(datos.len());
        // SAFETY: `reservar` acaba de entregar `datos.len()` bytes en `puntero`.
        unsafe { std::ptr::copy_nonoverlapping(datos.as_ptr(), puntero, datos.len()) };
        (puntero, datos.len())
    }

    fn con(funcion: extern "C" fn(*const u8, usize) -> i32, datos: &[u8]) -> i32 {
        let (puntero, largo) = meter(datos);
        funcion(puntero, largo)
    }

    pub fn poner_hojas(hojas: &[(u32, u16)]) -> i32 {
        let numeros = hojas
            .iter()
            .flat_map(|&(numero, generacion)| [numero, generacion.into()]);
        let numeros: Vec<u8> = numeros.flat_map(u32::to_le_bytes).collect();
        con(con_hojas, &numeros)
    }

    /// Con la lista que saldría de un árbol sano; la de verdad la hace el que dibuja.
    pub fn agregar(pdf: &[u8]) -> i32 {
        let cargado = carga::cargar(pdf);
        let hojas = cargado.map_or_else(|_| vec![], |de| de.documento.page_iter().collect());
        assert_eq!(poner_hojas(&hojas), hojas.len() as i32);
        let (puntero, largo) = meter(pdf);
        let paginas = agregar_pdf(puntero, largo);
        assert!(comun::recibida(puntero, largo).is_none());
        paginas
    }

    fn pdf(total: usize) -> Vec<u8> {
        bytes(&mut base(total).0)
    }

    // Con un solo hilo de pruebas el estado de una se quedaría para la siguiente.
    fn reiniciar() {
        ESTADO.take();
    }

    fn leer_salida(largo: i32) -> Vec<u8> {
        let largo = usize::try_from(largo).unwrap();
        // SAFETY: `largo` es lo que mide el vector que entrega `salida`.
        unsafe { std::slice::from_raw_parts(salida(), largo) }.to_vec()
    }

    #[test]
    fn contar_responde_como_antes() {
        assert_eq!(con(contar, &pdf(3)), 3);
        assert_eq!(con(contar, b"hola"), NO_ES_PDF);
        assert_eq!(con(contar, &pdf(0)), NO_ES_PDF);
        let (puntero, largo) = meter(&pdf(1));
        assert_eq!(contar(puntero, largo + 1), NO_ES_PDF);
    }

    #[test]
    fn agregar_pdf_devuelve_sus_paginas() {
        reiniciar();
        assert_eq!(agregar(&pdf(3)), 3);
        assert_eq!(agregar(&pdf(0)), SIN_PAGINAS);
        assert_eq!(agregar(b"hola"), NO_ES_PDF);
    }

    #[test]
    fn la_lista_de_hojas_vale_para_un_solo_pdf_y_manda() {
        reiniciar();
        let bytes = pdf(3);
        assert_eq!(con(agregar_pdf, &bytes), SIN_PAGINAS);
        let (_, paginas) = base(3);
        assert_eq!(poner_hojas(&[paginas[2], paginas[0]]), 2);
        assert_eq!(con(agregar_pdf, &bytes), 2);
        assert_eq!(con(agregar_pdf, &bytes), SIN_PAGINAS);
        for incompleta in [&[0; 4][..], &[0; 7], &[3, 0, 0, 0, 0, 0, 1, 0]] {
            assert_eq!(con(con_hojas, incompleta), SIN_ESA_PAGINA);
        }
    }

    #[test]
    fn un_numero_que_no_es_de_una_hoja_da_error() {
        reiniciar();
        let (mut documento, paginas) = base(2);
        let arbol = documento.get_dictionary(paginas[0]).unwrap().get(b"Parent");
        let arbol = arbol.unwrap().as_reference().unwrap();
        let contenido = documento
            .get_dictionary(paginas[0])
            .unwrap()
            .get(b"Contents");
        let contenido = contenido.unwrap().as_reference().unwrap();
        let catalogo = documento
            .trailer
            .get(b"Root")
            .unwrap()
            .as_reference()
            .unwrap();
        let con_hijas = documento.add_object(dictionary! { "Kids" => vec![paginas[1].into()] });
        let lista = documento.add_object(vec![paginas[1].into()]);
        let bytes = bytes(&mut documento);
        let no_son = [
            (99, 0),
            (paginas[0].0, 1),
            arbol,
            contenido,
            catalogo,
            con_hijas,
            lista,
        ];
        for no_es in no_son {
            reiniciar();
            assert_eq!(poner_hojas(&[paginas[0], no_es]), 2);
            assert_eq!(con(agregar_pdf, &bytes), 2);
            // Las dos antes de sacar la primera: el archivo se suelta con la última que lo usa.
            for hoja in [1, 2] {
                assert!(nueva_salida(1, 1) >= 0);
                assert_eq!(pagina(0, hoja, 0), 1);
            }
            assert!(exportar() > 0, "{no_es:?}");
            assert_eq!(exportar(), SIN_ESA_PAGINA, "{no_es:?}");
        }
    }

    #[test]
    fn un_pdf_con_contrasena_no_se_agrega() {
        reiniciar();
        let (mut documento, _) = base(1);
        documento
            .trailer
            .set("Encrypt", dictionary! { "Filter" => "Standard" });
        assert_eq!(agregar(&bytes(&mut documento)), CON_CONTRASENA);
    }

    #[test]
    fn las_salidas_se_arman_pagina_por_pagina() {
        reiniciar();
        assert_eq!(exportar(), SIN_PAGINAS);
        assert_eq!(pagina(0, 1, 0), SIN_PAGINAS);
        assert_eq!(agregar(&pdf(2)), 2);
        assert_eq!(nueva_salida(1, 1), 0);
        assert_eq!(exportar(), SIN_PAGINAS);
        assert_eq!(pagina(0, 3, 0), 1);
        assert_eq!(exportar(), SIN_ESA_PAGINA);
        ESTADO.with_borrow(|estado| assert!(estado.lista.is_empty()));
    }

    #[test]
    fn lo_que_no_se_entiende_da_error() {
        reiniciar();
        for (vertical, horizontal, formato) in [(2, 0, 0), (0, 3, 0), (0, 0, 3)] {
            assert_eq!(
                numerar(vertical, horizontal, formato, 12.0),
                DEMASIADO_GRANDE
            );
        }
        assert_eq!(numerar(1, 2, 2, 12.0), 0);
        let (puntero, largo) = meter(&[0xff]);
        assert_eq!(marcar(puntero, largo, 48.0, 0.5), TEXTO_IMPOSIBLE);
        assert_eq!(con(nombre, &[0xff]), TEXTO_IMPOSIBLE);
        assert_eq!(con(contenido, b"sin nombre"), TEXTO_IMPOSIBLE);
        assert_eq!(con(nombre, "año.pdf".as_bytes()), 0);
        assert_eq!(con(contenido, b"datos"), 1);
    }

    #[test]
    fn recorrido_completo() {
        reiniciar();
        assert_eq!(agregar(&pdf(3)), 3);
        assert_eq!(agregar(&pdf(1)), 1);
        let (puntero, largo) = meter(&[255; 16]);
        assert_eq!(agregar_pixeles(puntero, largo, 2, 2), 1);

        assert_eq!(nueva_salida(1, 1), 0);
        for (archivo, hoja, giro) in [(0, 2, 90), (1, 1, 0), (2, 1, 0)] {
            assert!(pagina(archivo, hoja, giro) > 0);
        }
        assert_eq!(nueva_salida(1, 1), 1);
        assert_eq!(pagina(0, 1, 0), 1);
        assert_eq!(numerar(1, 1, 2, 12.0), 0);
        let (puntero, largo) = meter(b"Borrador");
        assert_eq!(marcar(puntero, largo, 48.0, 0.3), 0);

        let salidas = [leer_salida(exportar()), leer_salida(exportar())];
        assert_eq!(exportar(), SIN_PAGINAS);
        for (salida, total) in salidas.iter().zip([3, 1]) {
            assert_eq!(
                Document::load_mem(salida).unwrap().page_iter().count(),
                total
            );
        }
        for (indice, salida) in salidas.iter().enumerate() {
            assert_eq!(con(nombre, format!("{indice}.pdf").as_bytes()), 0);
            assert!(con(contenido, salida) > 0);
        }
        assert!(leer_salida(empacar()).starts_with(b"PK"));
    }
}
