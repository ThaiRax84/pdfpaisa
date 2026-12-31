#[path = "../../comun.rs"]
mod comun;

use comun::{CON_CONTRASENA, NO_ES_PDF};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::object::dict::keys::{KIDS, PAGE, SUBTYPE, TYPE, USER_UNIT};
use hayro::hayro_syntax::object::{Dict, Name};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::Pixmap;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use std::cell::RefCell;
use std::collections::HashSet;

const SIN_ESA_PAGINA: i32 = -3;
const DEMASIADO_GRANDE: i32 = -4;
const TOPE_PIXELES: u32 = 12_000_000;

thread_local! {
    static ABIERTO: RefCell<Option<Abierto>> = const { RefCell::new(None) };
    static IMAGEN: RefCell<Option<Pixmap>> = const { RefCell::new(None) };
}

struct Abierto {
    pdf: Pdf,
    /// El lugar de cada hoja entre las que encontró hayro.
    lugares: Vec<usize>,
    /// Número y generación de cada una, como los lee `armar`.
    numeros: Vec<[u32; 2]>,
}

#[unsafe(no_mangle)]
pub extern "C" fn dibujar(puntero: *const u8, largo: usize, pagina: usize, ancho: u32) -> i32 {
    entregar(|| pintar(&leer(puntero, largo)?, pagina, ancho))
}

/// Deja el PDF abierto para dibujar muchas páginas sin volver a leerlo. Devuelve sus páginas.
#[unsafe(no_mangle)]
pub extern "C" fn abrir(puntero: *const u8, largo: usize) -> i32 {
    // Se suelta el anterior antes de leer para que su espacio se reutilice.
    ABIERTO.set(None);
    match leer(puntero, largo) {
        Ok(abierto) => {
            // En 32 bits de memoria no caben más de i32::MAX páginas.
            let paginas = abierto.lugares.len() as i32;
            ABIERTO.set(Some(abierto));
            paginas
        }
        Err(error) => error,
    }
}

/// Dos `u32` por cada hoja del PDF abierto: su número de objeto y su generación.
#[unsafe(no_mangle)]
pub extern "C" fn hojas() -> *const u32 {
    ABIERTO.with_borrow(|abierto| {
        abierto
            .as_ref()
            .map_or(std::ptr::null(), |abierto| abierto.numeros.as_ptr().cast())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn dibujar_abierto(pagina: usize, ancho: u32) -> i32 {
    entregar(|| con_abierto(|abierto| pintar(abierto, pagina, ancho)))
}

/// Ancho de la hoja como se ve, en puntos; un número negativo es un error.
#[unsafe(no_mangle)]
pub extern "C" fn ancho_puntos(pagina: usize) -> f64 {
    con_abierto(|abierto| medida(abierto, pagina)).map_or_else(f64::from, |(ancho, _)| ancho)
}

#[unsafe(no_mangle)]
pub extern "C" fn alto_puntos(pagina: usize) -> f64 {
    con_abierto(|abierto| medida(abierto, pagina)).map_or_else(f64::from, |(_, alto)| alto)
}

#[unsafe(no_mangle)]
pub extern "C" fn imagen() -> *const u8 {
    IMAGEN.with_borrow(|imagen| {
        imagen
            .as_ref()
            .map_or(std::ptr::null(), |p| p.data_as_u8_slice().as_ptr())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ancho() -> u32 {
    IMAGEN.with_borrow(|imagen| imagen.as_ref().map_or(0, |p| u32::from(p.width())))
}

#[unsafe(no_mangle)]
pub extern "C" fn alto() -> u32 {
    IMAGEN.with_borrow(|imagen| imagen.as_ref().map_or(0, |p| u32::from(p.height())))
}

fn entregar(pintar: impl FnOnce() -> Result<Pixmap, i32>) -> i32 {
    // Se suelta la imagen anterior antes de dibujar para que su espacio se reutilice.
    IMAGEN.set(None);
    match pintar() {
        Ok(pixmap) => {
            // El tope de pixeles garantiza que los bytes caben en un i32.
            let escritos = pixmap.data_as_u8_slice().len() as i32;
            IMAGEN.set(Some(pixmap));
            escritos
        }
        Err(error) => error,
    }
}

fn leer(puntero: *const u8, largo: usize) -> Result<Abierto, i32> {
    let bytes = comun::recibida(puntero, largo).ok_or(NO_ES_PDF)?;
    let pdf = Pdf::new(bytes).map_err(|error| match error {
        LoadPdfError::Decryption(_) => CON_CONTRASENA,
        LoadPdfError::Invalid => NO_ES_PDF,
    })?;
    let (lugares, numeros): (Vec<usize>, Vec<[u32; 2]>) =
        numerar(&pdf).ok_or(NO_ES_PDF)?.into_iter().unzip();
    if lugares.is_empty() {
        return Err(NO_ES_PDF);
    }
    Ok(Abierto {
        pdf,
        lugares,
        numeros,
    })
}

/// `None` si de alguna hoja no se sabe qué objeto es: `armar` podría sacar otra.
fn numerar(pdf: &Pdf) -> Option<Vec<(usize, [u32; 2])>> {
    let mut vistos = HashSet::new();
    let hojas = pdf.pages().iter().map(Page::raw).enumerate();
    // Sin árbol, hayro cuenta como hojas también las notas: traen `Subtype` y no dicen ser una hoja.
    let dice_ser_hoja = |hoja: &Dict<'_>| hoja.get::<Name<'_>>(TYPE).as_deref() == Some(PAGE);
    hojas
        .filter(|(_, hoja)| !hoja.contains_key(SUBTYPE) || dice_ser_hoja(hoja))
        .map(|(lugar, hoja)| {
            let id = hoja.obj_id()?;
            let es_ella = pdf.xref().get::<Dict<'_>>(id).as_ref() == Some(hoja);
            let sirve = es_ella && !hoja.contains_key(KIDS) && vistos.insert(id);
            let generacion = u32::try_from(id.gen_number).ok()?;
            sirve.then_some((lugar, [id.obj_number, generacion]))
        })
        .collect()
}

fn con_abierto<T>(usar: impl FnOnce(&Abierto) -> Result<T, i32>) -> Result<T, i32> {
    ABIERTO.with_borrow(|abierto| usar(abierto.as_ref().ok_or(NO_ES_PDF)?))
}

fn hoja(abierto: &Abierto, pagina: usize) -> Result<&Page<'_>, i32> {
    pagina
        .checked_sub(1)
        .and_then(|indice| abierto.pdf.pages().get(*abierto.lugares.get(indice)?))
        .ok_or(SIN_ESA_PAGINA)
}

fn medida(abierto: &Abierto, pagina: usize) -> Result<(f64, f64), i32> {
    let hoja = hoja(abierto, pagina)?;
    let (ancho, alto) = dimensiones(hoja)?;
    // hayro no aplica UserUnit: sin él los puntos por pulgada saldrían mal.
    let unidad = hoja.raw().get::<f32>(USER_UNIT).filter(|&u| u > 0.0);
    let unidad = f64::from(unidad.unwrap_or(1.0));
    Ok((f64::from(ancho) * unidad, f64::from(alto) * unidad))
}

fn dimensiones(pagina: &Page) -> Result<(f32, f32), i32> {
    let (ancho, alto) = pagina.render_dimensions();
    if ancho.is_finite() && alto.is_finite() {
        Ok((ancho, alto))
    } else {
        Err(NO_ES_PDF)
    }
}

fn pintar(abierto: &Abierto, pagina: usize, ancho: u32) -> Result<Pixmap, i32> {
    let pagina = hoja(abierto, pagina)?;
    let ajustes = ajustar(pagina, ancho)?;
    Ok(render(
        pagina,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &ajustes,
    ))
}

fn ajustar(pagina: &Page, ancho: u32) -> Result<PixmapSettings, i32> {
    let (puntos_ancho, puntos_alto) = dimensiones(pagina)?;
    let (ancho, alto) = medir(puntos_ancho, puntos_alto, ancho).ok_or(DEMASIADO_GRANDE)?;
    Ok(PixmapSettings {
        x_scale: escala(puntos_ancho, ancho),
        y_scale: escala(puntos_alto, alto),
        bg_color: WHITE,
    })
}

fn medir(puntos_ancho: f32, puntos_alto: f32, ancho: u32) -> Option<(u16, u16)> {
    let ancho = u16::try_from(ancho).ok().filter(|&ancho| ancho > 0)?;
    let alto = (f64::from(puntos_alto) * f64::from(ancho) / f64::from(puntos_ancho))
        .round()
        .max(1.0);
    if alto > f64::from(u16::MAX) {
        return None;
    }
    let alto = alto as u16;
    (u32::from(ancho) * u32::from(alto) <= TOPE_PIXELES).then_some((ancho, alto))
}

// hayro trunca al convertir a pixeles: se sube la escala hasta que salga la medida exacta.
fn escala(puntos: f32, pixeles: u16) -> f32 {
    let mut escala = f32::from(pixeles) / puntos;
    while ((puntos * escala) as u16) < pixeles {
        escala = escala.next_up();
    }
    escala
}

#[cfg(test)]
#[path = "../../casos.rs"]
mod casos;

#[cfg(test)]
mod pruebas {
    use super::*;

    // Un PDF con una página por cada caja; cada una lleva negro su cuarto de abajo a la izquierda.
    fn pdf(cajas: &[(u32, u32, &str)]) -> Vec<u8> {
        let hijos: Vec<String> = (0..cajas.len())
            .map(|i| format!("{} 0 R", 3 + 2 * i))
            .collect();
        let mut objetos = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!(
                "<< /Type /Pages /Kids [{}] /Count {} >>",
                hijos.join(" "),
                cajas.len()
            ),
        ];
        for (i, (ancho, alto, extra)) in cajas.iter().enumerate() {
            let contenido = format!("0 g 0 0 {} {} re f", ancho / 2, alto / 2);
            objetos.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {ancho} {alto}] {extra} /Contents {} 0 R >>",
                4 + 2 * i
            ));
            objetos.push(format!(
                "<< /Length {} >>\nstream\n{contenido}\nendstream",
                contenido.len()
            ));
        }
        let mut salida = "%PDF-1.7\n".to_string();
        let mut posiciones = String::new();
        for (i, cuerpo) in objetos.iter().enumerate() {
            posiciones += &format!("{:010} 00000 n \n", salida.len());
            salida += &format!("{} 0 obj\n{cuerpo}\nendobj\n", i + 1);
        }
        let total = objetos.len() + 1;
        let tabla = salida.len();
        salida += &format!("xref\n0 {total}\n0000000000 65535 f \n{posiciones}");
        salida += &format!("trailer\n<< /Size {total} /Root 1 0 R >>\nstartxref\n{tabla}\n%%EOF\n");
        salida.into_bytes()
    }

    fn meter(bytes: &[u8]) -> *const u8 {
        let destino = comun::reservar(bytes.len());
        // SAFETY: reservar entrega lugar para exactamente `bytes.len()` bytes.
        unsafe { destino.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
        destino
    }

    fn abrir_bytes(bytes: &[u8]) -> i32 {
        abrir(meter(bytes), bytes.len())
    }

    fn pixeles() -> Vec<u8> {
        IMAGEN.with_borrow(|imagen| {
            imagen
                .as_ref()
                .map_or_else(Vec::new, |p| p.data_as_u8_slice().to_vec())
        })
    }

    #[test]
    fn abierto_dibuja_lo_mismo_que_dibujar() {
        let bytes = pdf(&[(200, 200, ""), (400, 200, "/Rotate 90")]);
        assert_eq!(abrir_bytes(&bytes), 2);
        for pagina in [1, 2, 1] {
            let escritos = dibujar_abierto(pagina, 50);
            let abierta = (ancho(), alto(), pixeles());
            assert_eq!(dibujar(meter(&bytes), bytes.len(), pagina, 50), escritos);
            assert_eq!((ancho(), alto(), pixeles()), abierta);
        }
    }

    #[test]
    fn sigue_abierto_aunque_llegue_otra_entrada() {
        assert_eq!(abrir_bytes(&pdf(&[(100, 100, "")])), 1);
        meter(b"otra cosa");
        assert_eq!(dibujar_abierto(1, 10), 10 * 10 * 4);
    }

    #[test]
    fn errores_al_abrir_y_al_dibujar_abierto() {
        assert_eq!(dibujar_abierto(1, 10), NO_ES_PDF);
        assert_eq!(abrir_bytes(&pdf(&[(100, 100, "")])), 1);
        assert_eq!(dibujar_abierto(0, 10), SIN_ESA_PAGINA);
        assert_eq!(dibujar_abierto(2, 10), SIN_ESA_PAGINA);
        assert_eq!(dibujar_abierto(1, 0), DEMASIADO_GRANDE);
        assert_eq!(dibujar_abierto(1, 3465), DEMASIADO_GRANDE);
        assert_eq!(ancho(), 0);
        // Uno que no abre suelta el anterior.
        assert_eq!(abrir_bytes(b"esto no es un PDF"), NO_ES_PDF);
        assert_eq!(dibujar_abierto(1, 10), NO_ES_PDF);
        let bytes = pdf(&[(100, 100, "")]);
        assert_eq!(abrir(meter(&bytes), bytes.len() - 1), NO_ES_PDF);
    }

    #[test]
    fn mide_la_hoja_como_se_ve() {
        let bytes = pdf(&[
            (612, 792, ""),
            (612, 792, "/Rotate 270"),
            (612, 792, "/CropBox [10 20 310 420]"),
            (100, 200, "/UserUnit 3"),
        ]);
        assert_eq!(abrir_bytes(&bytes), 4);
        let medidas = [
            (612.0, 792.0),
            (792.0, 612.0),
            (300.0, 400.0),
            (300.0, 600.0),
        ];
        for (i, (ancho, alto)) in medidas.into_iter().enumerate() {
            assert_eq!((ancho_puntos(i + 1), alto_puntos(i + 1)), (ancho, alto));
        }
        assert_eq!(ancho_puntos(5), f64::from(SIN_ESA_PAGINA));
        assert_eq!(alto_puntos(0), f64::from(SIN_ESA_PAGINA));
    }

    fn lista(paginas: i32) -> Vec<[u32; 2]> {
        let paginas = usize::try_from(paginas).unwrap();
        // SAFETY: `hojas` entrega dos `u32` por cada hoja del que se acaba de abrir.
        unsafe { std::slice::from_raw_parts(hojas().cast(), paginas) }.to_vec()
    }

    #[test]
    fn la_lista_dice_que_objeto_es_cada_hoja_que_se_dibuja() {
        for caso in casos::casos() {
            let paginas = abrir_bytes(caso.pdf.as_bytes());
            let esperadas = match caso.hojas {
                Ok(hojas) => hojas,
                Err(error) => {
                    assert_eq!(paginas, error, "{}", caso.nombre);
                    assert!(hojas().is_null());
                    continue;
                }
            };
            let numeros: Vec<[u32; 2]> = esperadas.iter().map(|una| [una.numero, 0]).collect();
            assert_eq!(lista(paginas), numeros, "{}", caso.nombre);
            for (pagina, una) in (1..).zip(&esperadas) {
                let medida = [ancho_puntos(pagina), alto_puntos(pagina)];
                assert_eq!(medida, una.medida.map(f64::from), "{}", caso.nombre);
                let dice = con_abierto(|abierto| {
                    let dice = hoja(abierto, pagina)?.page_stream().unwrap();
                    Ok(String::from_utf8_lossy(dice).into_owned())
                });
                assert_eq!(dice.unwrap().trim(), una.contenido, "{}", caso.nombre);
            }
        }
    }

    #[test]
    #[ignore = "pide la muestra de PDF de pdf.js"]
    fn muestra_leida_por_el_que_dibuja() {
        let leer = |_: &str, bytes: &[u8]| {
            let paginas = abrir_bytes(bytes);
            if paginas < 0 {
                return format!("{paginas}");
            }
            let de_cada_una = (1..)
                .zip(lista(paginas))
                .map(|(pagina, [numero, generacion])| {
                    let contenido = con_abierto(|abierto| {
                        let dice = hoja(abierto, pagina)?.page_stream();
                        Ok(casos::huella(dice.unwrap_or_default()))
                    });
                    format!("{numero} {generacion} {}", contenido.unwrap())
                });
            de_cada_una.collect::<Vec<_>>().join(";")
        };
        let hechos = casos::con_la_muestra(leer);
        let renglones = hechos.into_iter().map(|(nombre, leido)| {
            format!("{nombre}\t{}\n", leido.unwrap_or("se cayó".to_string()))
        });
        std::fs::write(casos::LEIDO, String::from_iter(renglones)).unwrap();
    }
}
