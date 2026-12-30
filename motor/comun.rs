#[cfg(target_arch = "wasm32")]
use std::alloc::{GlobalAlloc, Layout, System};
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

/// Pide la memoria al navegador en pedazos grandes. El reparto de Rust la pide de 64 KB en 64 KB, y
/// cada pedido cuesta más mientras más hay: con miles de objetos se iba casi todo el tiempo en eso.
#[cfg(target_arch = "wasm32")]
struct EnPedazos;

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static REPARTO: EnPedazos = EnPedazos;

#[cfg(target_arch = "wasm32")]
fn en_pedazos(pedir: impl FnOnce() -> *mut u8) -> *mut u8 {
    const PAGINA: usize = 1 << 16;
    let paginas = || core::arch::wasm32::memory_size(0);
    let antes = paginas();
    let puntero = pedir();
    if paginas() > antes && !puntero.is_null() {
        let pedazo = (antes * PAGINA / 4).clamp(1 << 20, 16 << 20);
        if let Ok(pedazo) = Layout::array::<u8>(pedazo) {
            // SAFETY: el pedazo mide más que cero y se suelta con la forma con la que se pidió:
            // queda libre para los pedidos que siguen.
            unsafe {
                let libre = System.alloc(pedazo);
                if !libre.is_null() {
                    System.dealloc(libre, pedazo);
                }
            }
        }
    }
    puntero
}

// Sin `inline(never)`, el compilador mezcla el reparto con quien lo usa, da por hecho que nadie más
// lee junto a lo pedido y borra lo que el reparto anotó ahí: se detiene al soltar.
//
// SAFETY: todo lo contesta el reparto de siempre, con los mismos argumentos.
#[cfg(target_arch = "wasm32")]
unsafe impl GlobalAlloc for EnPedazos {
    #[inline(never)]
    unsafe fn alloc(&self, forma: Layout) -> *mut u8 {
        en_pedazos(|| unsafe { System.alloc(forma) })
    }

    #[inline(never)]
    unsafe fn alloc_zeroed(&self, forma: Layout) -> *mut u8 {
        en_pedazos(|| unsafe { System.alloc_zeroed(forma) })
    }

    #[inline(never)]
    unsafe fn realloc(&self, puntero: *mut u8, forma: Layout, largo: usize) -> *mut u8 {
        en_pedazos(|| unsafe { System.realloc(puntero, forma, largo) })
    }

    #[inline(never)]
    unsafe fn dealloc(&self, puntero: *mut u8, forma: Layout) {
        unsafe { System.dealloc(puntero, forma) }
    }
}
