use crate::errores::Resultado;
use lopdf::{Document, ObjectId};

pub enum Vertical {
    Arriba,
    Abajo,
}

pub enum Horizontal {
    Izquierda,
    Centro,
    Derecha,
}

pub enum Formato {
    Numero,
    NumeroDeTotal,
    PaginaNumeroDeTotal,
}

pub struct Numeracion {
    pub vertical: Vertical,
    pub horizontal: Horizontal,
    pub formato: Formato,
    pub inicio: u32,
    pub tamano: f32,
}

pub struct Marca {
    pub texto: String,
    pub tamano: f32,
    pub opacidad: f32,
}

pub fn numerar(documento: &mut Document, paginas: &[ObjectId], numeracion: &Numeracion) -> Resultado<()> {
    todo!()
}

pub fn marcar(documento: &mut Document, paginas: &[ObjectId], marca: &Marca) -> Resultado<()> {
    todo!()
}
