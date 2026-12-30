import bytesArmar from './armar.mjs';
import bytesDibujar from './dibujar.mjs';

const MEMORIA_MAXIMA = 256 * 1024 * 1024;

const compilar = async () => {
  try {
    return await Promise.all([bytesArmar, bytesDibujar].map((bytes) => WebAssembly.compile(bytes)));
  } catch (error) {
    console.error(error);
    return null;
  }
};
const compilados = compilar();
const instancias = new Map();

const instancia = (modulo) => {
  if (!instancias.has(modulo)) instancias.set(modulo, new WebAssembly.Instance(modulo).exports);
  return instancias.get(modulo);
};

// El puntero se pide antes de crear la vista: reservar puede cambiar memory.buffer.
const meter = (motor, bytes) => {
  const puntero = motor.reservar(bytes.length) >>> 0;
  new Uint8Array(motor.memory.buffer, puntero, bytes.length).set(bytes);
  return puntero;
};

const fallo = (error) => ({ ok: false, error });
const esNatural = (numero) => Number.isInteger(numero) && numero >= 1 && numero <= 0x7fffffff;

function contar(motor, { bytes }) {
  const paginas = motor.contar(meter(motor, bytes), bytes.length);
  return paginas < 0 ? fallo(paginas) : { ok: true, paginas };
}

function dibujar(motor, { bytes, pagina, ancho }) {
  if (!esNatural(pagina)) return fallo(-3);
  if (!esNatural(ancho)) return fallo(-4);
  const escritos = motor.dibujar(meter(motor, bytes), bytes.length, pagina, ancho);
  if (escritos < 0) return fallo(escritos);
  const imagen = new Uint8Array(motor.memory.buffer, motor.imagen() >>> 0, escritos).slice();
  return { ok: true, ancho: motor.ancho(), alto: motor.alto(), imagen };
}

const ACCIONES = {
  contar: { pieza: 0, correr: contar },
  dibujar: { pieza: 1, correr: dibujar },
};

function ejecutar({ correr }, modulo, pedido) {
  if (!(pedido.bytes instanceof Uint8Array)) return fallo(-1);
  try {
    const motor = instancia(modulo);
    const respuesta = correr(motor, pedido);
    // La memoria de WebAssembly no encoge: la instancia grande se suelta entera.
    if (motor.memory.buffer.byteLength > MEMORIA_MAXIMA) instancias.delete(modulo);
    return respuesta;
  } catch (error) {
    console.error(error);
    instancias.delete(modulo);
    return fallo('motor-detenido');
  }
}

async function atender({ id, accion, ...pedido }) {
  const modulos = await compilados;
  const pedida = ACCIONES[accion];
  const respuesta = modulos
    ? ejecutar(pedida, modulos[pedida.pieza], pedido)
    : fallo('navegador-sin-soporte');
  postMessage({ id, ...respuesta }, respuesta.imagen ? [respuesta.imagen.buffer] : []);
}

addEventListener('message', ({ data }) => {
  if (!Object.hasOwn(ACCIONES, data?.accion)) throw new TypeError(`acción desconocida: ${data?.accion}`);
  atender(data);
});
