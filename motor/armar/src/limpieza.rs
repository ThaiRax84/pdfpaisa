use crate::errores::Resultado;
use lopdf::{Document, ObjectId};

pub fn limpiar(documento: &mut Document, paginas: &[ObjectId]) {
    todo!()
}

pub fn revisar(bytes: &[u8], esperadas: usize) -> Resultado<()> {
    todo!()
}

pub fn jpg_sin_datos(jpg: &[u8]) -> Resultado<Vec<u8>> {
    todo!()
}
