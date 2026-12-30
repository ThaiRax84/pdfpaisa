// Habla con el motor: un worker que dibuja de a un pedido y uno nuevo para cada exportación.
import { paraMotor, reconocer } from './entrada.mjs';

const MOTOR = new URL('../motor.mjs', import.meta.url);
const LIMITE_DIBUJO = 15_000;
const LIMITE_EXPORTAR = 5 * 60_000;
const INSERVIBLE = new Set(['tardo-demasiado', 'motor-detenido']);
const CANCELADO = Object.freeze({ ok: false, error: 'cancelado' });

let ultimoId = 0;

const nuevoWorker = () => new Worker(MOTOR, { type: 'module' });

// Contesta una sola vez: con la respuesta del motor o con el motivo por el que no va a llegar.
function preguntar(worker, pedido, limite, transferir = []) {
  const id = ++ultimoId;
  return new Promise((listo) => {
    const terminar = (respuesta) => {
      clearTimeout(reloj);
      worker.removeEventListener('message', alContestar);
      worker.removeEventListener('error', alFallar);
      listo(respuesta);
    };
    const alContestar = ({ data: { id: suyo, ...respuesta } }) => {
      if (suyo === id) terminar(respuesta);
    };
    const alFallar = (error) => {
      console.error(error);
      terminar({ ok: false, error: 'motor-detenido' });
    };
    const reloj = setTimeout(terminar, limite, { ok: false, error: 'tardo-demasiado' });
    worker.addEventListener('message', alContestar);
    worker.addEventListener('error', alFallar);
    worker.postMessage({ id, ...pedido }, transferir);
  });
}

async function enWorkerNuevo(pedido, transferir) {
  const worker = nuevoWorker();
  try {
    return await preguntar(worker, pedido, LIMITE_EXPORTAR, transferir);
  } finally {
    worker.terminate();
  }
}

// Corre los trabajos de a uno, primero los que están a la vista.
function crearCola() {
  const pendientes = [];
  let ocupada = false;

  async function seguir() {
    if (ocupada || !pendientes.length) return;
    const primero = pendientes.findIndex((trabajo) => trabajo.aLaVista);
    const [trabajo] = pendientes.splice(Math.max(primero, 0), 1);
    ocupada = true;
    await trabajo.correr();
    ocupada = false;
    seguir();
  }

  // `signal` solo alcanza a lo que aún no empieza.
  function encolar(tarea, { clave, aLaVista = false, signal } = {}) {
    if (signal?.aborted) return Promise.resolve(CANCELADO);
    return new Promise((listo, fallar) => {
      const trabajo = { clave, aLaVista };
      trabajo.cancelar = () => {
        pendientes.splice(pendientes.indexOf(trabajo), 1);
        signal?.removeEventListener('abort', trabajo.cancelar);
        listo(CANCELADO);
      };
      trabajo.correr = async () => {
        signal?.removeEventListener('abort', trabajo.cancelar);
        await tarea().then(listo, fallar);
      };
      signal?.addEventListener('abort', trabajo.cancelar);
      pendientes.push(trabajo);
      seguir();
    });
  }

  const cancelarDe = (clave) => {
    for (const trabajo of pendientes.filter((otro) => otro.clave === clave)) trabajo.cancelar();
  };

  return { encolar, cancelarDe };
}

function crearDibujante() {
  const cola = crearCola();
  const abiertos = new Set();
  let worker;

  const soltar = () => {
    worker?.terminate();
    worker = undefined;
    abiertos.clear();
  };

  async function hablar(pedido) {
    worker ??= nuevoWorker();
    const respuesta = await preguntar(worker, pedido, LIMITE_DIBUJO);
    if (INSERVIBLE.has(respuesta.error)) soltar();
    return respuesta;
  }

  async function abrirAhora(clave, bytes) {
    const respuesta = await hablar({ accion: 'abrir', archivo: clave, bytes });
    if (respuesta.ok) abiertos.add(clave);
    return respuesta;
  }

  // Después de cambiar de worker se reabre solo el archivo que se vuelve a pedir.
  async function conAbierto(clave, bytes, pedido) {
    if (!abiertos.has(clave)) {
      const abierto = await abrirAhora(clave, bytes);
      if (!abierto.ok) return abierto;
    }
    return hablar(pedido);
  }

  async function cerrarAhora(clave) {
    if (abiertos.delete(clave)) await hablar({ accion: 'cerrar', archivo: clave });
    if (!abiertos.size) soltar();
  }

  return {
    abrir: (clave, bytes) => cola.encolar(() => abrirAhora(clave, bytes), { clave }),
    pedir: (clave, bytes, pedido, opciones) =>
      cola.encolar(() => conAbierto(clave, bytes, pedido), { ...opciones, clave }),
    cerrar(clave) {
      cola.cancelarDe(clave);
      return cola.encolar(() => cerrarAhora(clave), { aLaVista: true });
    },
  };
}

export function crearPedidos() {
  const archivos = new Map();
  const dibujante = crearDibujante();
  let ultimaClave = 0;

  async function agregar(bytes) {
    const conocido = await reconocer(bytes);
    if (!conocido.ok) return conocido;
    const clave = ++ultimaClave;
    const { tipo } = conocido;
    const abierto = tipo === 'pdf' ? await dibujante.abrir(clave, bytes) : { ok: true, paginas: 1 };
    if (!abierto.ok) return abierto;
    archivos.set(clave, { tipo, bytes });
    return { ok: true, clave, tipo, paginas: abierto.paginas };
  }

  function pedirHoja(clave, pedido, opciones) {
    const archivo = archivos.get(clave);
    if (!archivo) return Promise.resolve(CANCELADO);
    return dibujante.pedir(clave, archivo.bytes, { ...pedido, archivo: clave }, opciones);
  }

  async function exportar({ claves, salidas }, { numerar, marca } = {}) {
    const listos = [];
    for (const clave of claves) {
      const preparado = await paraMotor(archivos.get(clave));
      if (!preparado.ok) return { ...preparado, archivo: clave };
      listos.push(preparado.archivo);
    }
    // Los pixeles se acaban de crear y se entregan; los demás bytes se copian porque se conservan.
    const nuevos = listos.filter(({ tipo }) => tipo === 'pixeles');
    const entregados = nuevos.map(({ bytes }) => bytes.buffer);
    const pedido = { accion: 'exportar', archivos: listos, salidas, numerar, marca };
    const respuesta = await enWorkerNuevo(pedido, entregados);
    if (respuesta.archivo === undefined) return respuesta;
    return { ...respuesta, archivo: claves[respuesta.archivo] };
  }

  return {
    agregar,
    dibujar: (clave, pagina, ancho, opciones) =>
      pedirHoja(clave, { accion: 'dibujar', pagina, ancho }, opciones),
    medir: (clave, pagina) => pedirHoja(clave, { accion: 'medir', pagina }),
    // Solo cuando el archivo ya no puede volver: ver `archivosEnUso` en documento.mjs.
    async soltar(clave) {
      if (archivos.delete(clave)) await dibujante.cerrar(clave);
    },
    exportar,
    empacar: (lista) => enWorkerNuevo({ accion: 'empacar', archivos: lista }),
  };
}
