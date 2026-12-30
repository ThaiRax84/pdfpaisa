#[path = "../../comun.rs"]
mod comun;

use comun::{CON_CONTRASENA, NO_ES_PDF};
use lopdf::{Document, Error};

// Sin importaciones no hay azar: se entregan ceros. lopdf lo pide al comprobar contraseñas, para
// unos bytes que no compara, y este motor nunca cifra. Para cifrar haría falta azar de verdad.
#[unsafe(no_mangle)]
unsafe extern "Rust" fn __getrandom_v03_custom(
    destino: *mut u8,
    largo: usize,
) -> Result<(), getrandom::Error> {
    // SAFETY: getrandom garantiza que `destino` admite `largo` bytes.
    unsafe { destino.write_bytes(0, largo) };
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn contar(puntero: *const u8, largo: usize) -> i32 {
    paginas(puntero, largo).unwrap_or_else(|error| error)
}

fn paginas(puntero: *const u8, largo: usize) -> Result<i32, i32> {
    let bytes = comun::recibida(puntero, largo).ok_or(NO_ES_PDF)?;
    let documento = Document::load_mem(&bytes).map_err(clasificar)?;
    // lopdf carga sin descifrar el que pide contraseña y le deja puesto el /Encrypt.
    if documento.is_encrypted() {
        return Err(CON_CONTRASENA);
    }
    match i32::try_from(documento.page_iter().count()) {
        Ok(0) | Err(_) => Err(NO_ES_PDF),
        Ok(total) => Ok(total),
    }
}

fn clasificar(error: Error) -> i32 {
    match error {
        Error::InvalidPassword | Error::Decryption(_) | Error::UnsupportedSecurityHandler(_) => {
            CON_CONTRASENA
        }
        _ => NO_ES_PDF,
    }
}
