use std::cell::RefCell;
use std::sync::Arc;

pub const NO_ES_PDF: i32 = -1;
pub const CON_CONTRASENA: i32 = -2;

thread_local! {
    static ENTRADA: RefCell<Arc<Vec<u8>>> = RefCell::default();
}

#[unsafe(no_mangle)]
pub extern "C" fn reservar(n: usize) -> *mut u8 {
    ENTRADA.with_borrow_mut(|entrada| {
        // Se suelta la anterior antes de pedir la nueva para que su espacio se reutilice.
        *entrada = Arc::default();
        let mut bytes = vec![0; n];
        let puntero = bytes.as_mut_ptr();
        *entrada = Arc::new(bytes);
        puntero
    })
}

pub fn recibida(puntero: *const u8, largo: usize) -> Option<Arc<Vec<u8>>> {
    ENTRADA.with_borrow(|entrada| {
        (entrada.as_ptr() == puntero && entrada.len() == largo).then(|| Arc::clone(entrada))
    })
}
