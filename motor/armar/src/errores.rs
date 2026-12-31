pub const NO_ES_PDF: i32 = -1;
pub const CON_CONTRASENA: i32 = -2;
pub const SIN_ESA_PAGINA: i32 = -3;
pub const DEMASIADO_GRANDE: i32 = -4;
pub const QUEDO_ALGO: i32 = -5;
pub const TEXTO_IMPOSIBLE: i32 = -6;
pub const SIN_PAGINAS: i32 = -7;
pub const NO_ES_IMAGEN: i32 = -8;

pub type Resultado<T> = Result<T, i32>;
