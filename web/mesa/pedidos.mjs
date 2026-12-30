// Habla con el motor: un worker que dibuja de a un pedido y uno nuevo para cada exportación.
import { conNumeros } from './documento.mjs';
import { paraMotor, reconocer } from './entrada.mjs';

const MOTOR = new URL('../motor.mjs', import.meta.url);
const LIMITE_DIBUJO = 15_000;
const LIMITE_EXPORTAR = 5 * 60_000;
const INSERVIBLE = new Set(['tardo-demasiado', 'motor-detenido']);
const UNA_HOJA = [[{ archivo: 0, pagina: 1, giro: 0 }]];
const CANCELADO = Object.freeze({ ok: false, error: 'cancelado' });
const SIN_CORTE = new AbortController().signal;

let ultimoId = 0;

const nuevoWorker = () => new Worker(MOTOR, { type: 'module' });

const cortado = (cortes) => cortes.some(({ aborted }) => aborted);

// Contesta una sola vez: con la respuesta del motor o con el motivo por el que no va a llegar.
// Basta con que se corte uno de los `cortes`: `AbortSignal.any` falta en navegadores que sí pueden
// con el motor.
function preguntar(worker, pedido, { limite, cortes, transferir = [] }) {
  const id = ++ultimoId;
  return new Promise((listo) => {
    const terminar = (respuesta) => {
      clearTimeout(reloj);
      worker.removeEventListener('message', alContestar);
      worker.removeEventListener('error', alFallar);
      for (const corte of cortes) corte.removeEventListener('abort', alCortar);
      listo(respuesta);
    };
    const alContestar = ({ data: { id: suyo, ...respuesta } }) => {
      if (suyo === id) terminar(respuesta);
    };
    const alFallar = (error) => {
      console.error(error);
      terminar({ ok: false, error: 'motor-detenido' });
    };
    const alCortar = () => terminar(CANCELADO);
    const reloj = setTimeout(terminar, limite, { ok: false, error: 'tardo-demasiado' });
    worker.addEventListener('message', alContestar);
    worker.addEventListener('error', alFallar);
    for (const corte of cortes) corte.addEventListener('abort', alCortar);
    worker.postMessage({ id, ...pedido }, transferir);
  });
}

async function enWorkerNuevo(pedido, cortes, transferir) {
  if (cortado(cortes)) return CANCELADO;
  const worker = nuevoWorker();
  try {
    return await preguntar(worker, pedido, { limite: LIMITE_EXPORTAR, cortes, transferir });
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

// Al cortarse `corte` termina su worker y contesta «cancelado» a lo que falte.
function crearDibujante(corte) {
  const cola = crearCola();
  const abiertos = new Set();
  let worker;

  const soltar = () => {
    worker?.terminate();
    worker = undefined;
    abiertos.clear();
  };
  corte.addEventListener('abort', soltar);

  async function hablar(pedido) {
    if (corte.aborted) return CANCELADO;
    worker ??= nuevoWorker();
    const respuesta = await preguntar(worker, pedido, { limite: LIMITE_DIBUJO, cortes: [corte] });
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
    abrir: (clave, bytes, signal) => cola.encolar(() => abrirAhora(clave, bytes), { clave, signal }),
    pedir: (clave, bytes, pedido, opciones) =>
      cola.encolar(() => conAbierto(clave, bytes, pedido), { ...opciones, clave }),
    cerrar(clave) {
      cola.cancelarDe(clave);
      return cola.encolar(() => cerrarAhora(clave), { aLaVista: true });
    },
  };
}

// Una imagen entra como un PDF de una hoja: de ahí en adelante todo la trata como a los demás.
async function aPdf(tipo, bytes, cortes) {
  if (cortado(cortes)) return CANCELADO;
  const preparado = await paraMotor({ tipo, bytes });
  if (!preparado.ok) return preparado;
  const { archivo } = preparado;
  // Lo que se acaba de crear se entrega; los bytes de la persona se copian.
  const entregados = archivo.bytes === bytes ? [] : [archivo.bytes.buffer];
  const pedido = { accion: 'exportar', archivos: [archivo], salidas: conNumeros(UNA_HOJA) };
  const { ok, error, salidas } = await enWorkerNuevo(pedido, cortes, entregados);
  return ok ? { ok, bytes: salidas[0] } : { ok, error };
}

// Lo que se suelta entero al vaciar: los bytes, los workers y lo que esté pendiente.
function crearTaller() {
  const control = new AbortController();
  const corte = control.signal;
  return {
    corte,
    archivos: new Map(),
    dibujante: crearDibujante(corte),
    // De a una: cada imagen abierta ocupa cientos de MB.
    conversiones: crearCola(),
    cerrar: () => control.abort(),
  };
}

export function crearPedidos() {
  let taller = crearTaller();
  let ultimaClave = 0;

  // Al cortarse `signal`, lo que haya entrado se suelta y contesta «cancelado».
  async function agregar(original, { signal = SIN_CORTE } = {}) {
    const { archivos, dibujante, conversiones, corte } = taller;
    const cortes = [corte, signal];
    const conocido = await reconocer(original);
    if (!conocido.ok) return conocido;
    const { tipo } = conocido;
    const listo =
      tipo === 'pdf'
        ? { ok: true, bytes: original }
        : await conversiones.encolar(() => aPdf(tipo, original, cortes), { signal });
    if (!listo.ok) return listo;
    const { bytes } = listo;
    const clave = ++ultimaClave;
    const abierto = await dibujante.abrir(clave, bytes, signal);
    if (!abierto.ok) return abierto;
    if (cortado(cortes)) {
      dibujante.cerrar(clave);
      return CANCELADO;
    }
    archivos.set(clave, bytes);
    return { ok: true, clave, tipo, paginas: abierto.paginas };
  }

  function pedirHoja(clave, pedido, opciones) {
    const { archivos, dibujante } = taller;
    const bytes = archivos.get(clave);
    if (!bytes) return Promise.resolve(CANCELADO);
    return dibujante.pedir(clave, bytes, { ...pedido, archivo: clave }, opciones);
  }

  // `numerar.inicio` es el número de la primera hoja; el de cada salida lo decide `conNumeros`.
  // Al cortarse `signal` se termina su worker: el motor no se puede detener a media exportación.
  async function exportar({ claves, salidas }, { numerar, marca } = {}, { signal = SIN_CORTE } = {}) {
    const { archivos, corte } = taller;
    if (!claves.every((clave) => archivos.has(clave))) return CANCELADO;
    const { inicio, ...estilo } = numerar ?? {};
    const pedido = {
      accion: 'exportar',
      archivos: claves.map((clave) => ({ tipo: 'pdf', bytes: archivos.get(clave) })),
      salidas: conNumeros(salidas, inicio),
      numerar: numerar && estilo,
      marca,
    };
    const respuesta = await enWorkerNuevo(pedido, [corte, signal]);
    if (respuesta.archivo === undefined) return respuesta;
    return { ...respuesta, archivo: claves[respuesta.archivo] };
  }

  return {
    agregar,
    dibujar: (clave, pagina, ancho, opciones) =>
      pedirHoja(clave, { accion: 'dibujar', pagina, ancho }, opciones),
    medir: (clave, pagina, opciones) => pedirHoja(clave, { accion: 'medir', pagina }, opciones),
    // Solo cuando el archivo ya no puede volver: ver `archivosEnUso` en documento.mjs.
    async soltar(clave) {
      if (taller.archivos.delete(clave)) await taller.dibujante.cerrar(clave);
    },
    // Lo que estaba en curso contesta «cancelado». No se puede deshacer: la pantalla pregunta antes.
    vaciar() {
      taller.cerrar();
      taller = crearTaller();
    },
    exportar,
    empacar: (lista, { signal = SIN_CORTE } = {}) =>
      enWorkerNuevo({ accion: 'empacar', archivos: lista }, [taller.corte, signal]),
  };
}
