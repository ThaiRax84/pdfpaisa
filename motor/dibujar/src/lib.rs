#[path = "../../comun.rs"]
mod comun;

use comun::{CON_CONTRASENA, NO_ES_PDF};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::Pixmap;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use std::cell::RefCell;

const SIN_ESA_PAGINA: i32 = -3;
const DEMASIADO_GRANDE: i32 = -4;
const TOPE_PIXELES: u32 = 12_000_000;

thread_local! {
    static IMAGEN: RefCell<Option<Pixmap>> = const { RefCell::new(None) };
}

#[unsafe(no_mangle)]
pub extern "C" fn dibujar(puntero: *const u8, largo: usize, pagina: usize, ancho: u32) -> i32 {
    // Se suelta la imagen anterior antes de dibujar para que su espacio se reutilice.
    IMAGEN.set(None);
    match pintar(puntero, largo, pagina, ancho) {
        Ok(pixmap) => {
            // El tope de pixeles garantiza que los bytes caben en un i32.
            let escritos = pixmap.data_as_u8_slice().len() as i32;
            IMAGEN.set(Some(pixmap));
            escritos
        }
        Err(error) => error,
    }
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

fn pintar(puntero: *const u8, largo: usize, pagina: usize, ancho: u32) -> Result<Pixmap, i32> {
    let bytes = comun::recibida(puntero, largo).ok_or(NO_ES_PDF)?;
    let pdf = Pdf::new(bytes).map_err(|error| match error {
        LoadPdfError::Decryption(_) => CON_CONTRASENA,
        LoadPdfError::Invalid => NO_ES_PDF,
    })?;
    let paginas = pdf.pages();
    if paginas.is_empty() {
        return Err(NO_ES_PDF);
    }
    let pagina = pagina
        .checked_sub(1)
        .and_then(|indice| paginas.get(indice))
        .ok_or(SIN_ESA_PAGINA)?;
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
    let (puntos_ancho, puntos_alto) = pagina.render_dimensions();
    if !puntos_ancho.is_finite() || !puntos_alto.is_finite() {
        return Err(NO_ES_PDF);
    }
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
