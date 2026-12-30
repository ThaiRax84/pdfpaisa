use crate::errores::Resultado;
use lopdf::{Document, ObjectId};

pub struct Fuente {
    documento: Document,
    paginas: Vec<ObjectId>,
}

pub struct Eleccion {
    pub archivo: usize,
    pub pagina: usize,
    pub giro: i64,
}

pub struct Armado {
    pub documento: Document,
    pub paginas: Vec<ObjectId>,
}

impl Fuente {
    pub fn abrir(bytes: &[u8]) -> Resultado<Self> {
        todo!()
    }

    pub fn de_documento(documento: Document) -> Resultado<Self> {
        todo!()
    }

    pub fn total(&self) -> usize {
        self.paginas.len()
    }

    pub fn tiene_formulario(&self) -> bool {
        todo!()
    }
}

pub fn armar(fuentes: &[Fuente], elegidas: &[Eleccion]) -> Resultado<Armado> {
    todo!()
}

pub fn guardar(armado: Armado) -> Resultado<Vec<u8>> {
    todo!()
}
