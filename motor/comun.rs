use std::cell::RefCell;

pub const NO_ES_PDF: i32 = -1;
pub const CON_CONTRASENA: i32 = -2;

thread_local! {
    static ENTRADA: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn reservar(n: usize) -> *mut u8 {
    ENTRADA.with_borrow_mut(|entrada| {
        // Se suelta la anterior antes de pedir la nueva para que su espacio se reutilice.
        *entrada = Vec::new();
        *entrada = vec![0; n];
        entrada.as_mut_ptr()
    })
}

/// Se entrega una sola vez, sin copiarla: vive lo que quiera quien la recibe.
pub fn recibida(puntero: *const u8, largo: usize) -> Option<Vec<u8>> {
    ENTRADA.with_borrow_mut(|entrada| {
        (entrada.as_ptr() == puntero && entrada.len() == largo).then(|| std::mem::take(entrada))
    })
}
