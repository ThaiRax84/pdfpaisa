use crate::errores::Resultado;

pub struct Entrada<'a> {
    pub nombre: &'a str,
    pub bytes: &'a [u8],
}

pub fn empacar(entradas: &[Entrada]) -> Resultado<Vec<u8>> {
    todo!()
}
