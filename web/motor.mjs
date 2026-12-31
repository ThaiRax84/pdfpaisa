import bytesArmar from './armar.mjs';
import bytesDibujar from './dibujar.mjs';

const MEMORIA_MAXIMA = 256 * 1024 * 1024;
const GIROS = new Set([0, 90, 180, 270]);
// En el orden de los `enum` del motor.
const VERTICALES = ['arriba', 'abajo'];
const HORIZONTALES = ['izquierda', 'centro', 'derecha'];
const FORMATOS = ['numero', 'total', 'pagina'];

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
// Los PDF abiertos para dibujar: por clave, sus bytes y su instancia.
const abiertos = new Map();

const nueva = (modulo) => new WebAssembly.Instance(modulo).exports;
const memoria = (motor) => motor.memory.buffer.byteLength;

// El puntero se pide antes de crear la vista: reservar puede cambiar memory.buffer.
const meter = (motor, bytes) => {
  const puntero = motor.reservar(bytes.length) >>> 0;
  new Uint8Array(motor.memory.buffer, puntero, bytes.length).set(bytes);
  return puntero;
};

const copiar = (motor, puntero, largo) =>
  new Uint8Array(motor.memory.buffer, puntero >>> 0, largo >>> 0).slice();

const fallo = (error) => ({ ok: false, error });
const esNatural = (numero) => Number.isInteger(numero) && numero >= 1 && numero <= 0x7fffffff;

function contar(motor, { bytes }) {
  const paginas = motor.contar(meter(motor, bytes), bytes.length);
  return paginas < 0 ? fallo(paginas) : { ok: true, paginas };
}

function revisarDibujo({ pagina, ancho }) {
  if (!esNatural(pagina)) return fallo(-3);
  if (!esNatural(ancho)) return fallo(-4);
}

function leerDibujo(motor, escritos) {
  if (escritos < 0) return fallo(escritos);
  const imagen = copiar(motor, motor.imagen(), escritos);
  return { ok: true, ancho: motor.ancho(), alto: motor.alto(), imagen };
}

function dibujar(motor, pedido) {
  const { bytes, pagina, ancho } = pedido;
  return (
    revisarDibujo(pedido) ??
    leerDibujo(motor, motor.dibujar(meter(motor, bytes), bytes.length, pagina, ancho))
  );
}

const dibujarAbierto = (motor, pedido) =>
  revisarDibujo(pedido) ??
  leerDibujo(motor, motor.dibujar_abierto(pedido.pagina, pedido.ancho));

function medir(motor, { pagina }) {
  if (!esNatural(pagina)) return fallo(-3);
  const ancho = motor.ancho_puntos(pagina);
  return ancho < 0 ? fallo(ancho) : { ok: true, ancho, alto: motor.alto_puntos(pagina) };
}

// Los que reciben el PDF completo comparten una instancia por módulo.
const conBytes = (correr) => (modulo, pedido) => {
  if (!(pedido.bytes instanceof Uint8Array)) return fallo(-1);
  const motor = instancias.get(modulo) ?? nueva(modulo);
  // Se aparta mientras trabaja: si el motor se detiene, esa instancia no vuelve.
  instancias.delete(modulo);
  const respuesta = correr(motor, pedido);
  // La memoria de WebAssembly no encoge: la instancia grande se suelta entera.
  if (memoria(motor) <= MEMORIA_MAXIMA) instancias.set(modulo, motor);
  return respuesta;
};

function abrirGuardado(modulo, guardado) {
  const motor = nueva(modulo);
  const paginas = motor.abrir(meter(motor, guardado.bytes), guardado.bytes.length);
  if (paginas >= 0) guardado.motor = motor;
  return paginas;
}

function abrir(modulo, { archivo, bytes }) {
  abiertos.delete(archivo);
  if (!(bytes instanceof Uint8Array)) return fallo(-1);
  const guardado = { bytes };
  const paginas = abrirGuardado(modulo, guardado);
  if (paginas < 0) return fallo(paginas);
  abiertos.set(archivo, guardado);
  // Qué objeto es cada hoja, en dos números de 32 bits: el que arma la pide para no escoger las suyas.
  const numeros = copiar(guardado.motor, guardado.motor.hojas(), 8 * paginas);
  return { ok: true, paginas, numeros };
}

const conAbierto = (correr) => (modulo, pedido) => {
  const guardado = abiertos.get(pedido.archivo);
  if (!guardado) return fallo(-1);
  if (!guardado.motor) {
    const paginas = abrirGuardado(modulo, guardado);
    if (paginas < 0) return fallo(paginas);
  }
  const { motor } = guardado;
  guardado.motor = undefined;
  const respuesta = correr(motor, pedido);
  // Lo que pesa el archivo no cuenta: si no, uno grande se volvería a abrir en cada página.
  if (memoria(motor) <= MEMORIA_MAXIMA + guardado.bytes.length) guardado.motor = motor;
  return respuesta;
};

function cerrar(_, { archivo }) {
  abiertos.delete(archivo);
  return { ok: true };
}

const AGREGAR = {
  pdf: (motor, { bytes, numeros }) => {
    // Sin lista no tiene hojas; el motor dice primero si el archivo está dañado o tiene contraseña.
    const lista = numeros instanceof Uint8Array ? numeros : new Uint8Array();
    const hojas = motor.con_hojas(meter(motor, lista), lista.length);
    return hojas < 0 ? hojas : motor.agregar_pdf(meter(motor, bytes), bytes.length);
  },
  jpg: (motor, { bytes }) => motor.agregar_jpg(meter(motor, bytes), bytes.length),
  pixeles: (motor, { bytes, ancho, alto }) => {
    if (!esNatural(ancho) || !esNatural(alto)) return -8;
    return motor.agregar_pixeles(meter(motor, bytes), bytes.length, ancho, alto);
  },
};

// El motor ya tiene los suyos; aquí solo ocuparían memoria. Dos archivos pueden ser los mismos bytes.
function soltar({ bytes: { buffer } }, siguientes) {
  if (!siguientes.some(({ bytes }) => bytes?.buffer === buffer)) buffer.transfer?.(0);
}

function agregarArchivos(motor, archivos) {
  for (const [i, archivo] of archivos.entries()) {
    const codigo = archivo.bytes instanceof Uint8Array ? AGREGAR[archivo.tipo](motor, archivo) : -1;
    if (codigo < 0) return { ...fallo(codigo), archivo: i };
    soltar(archivo, archivos.slice(i + 1));
  }
}

function elegirHojas(motor, salidas, total) {
  for (const { hojas, inicio, total: ultimo } of salidas) {
    const numeros = [inicio, ultimo].every((numero) => numero === 0 || esNatural(numero));
    const nuevaSalida = numeros ? motor.nueva_salida(inicio, ultimo) : -4;
    if (nuevaSalida < 0) return fallo(nuevaSalida);
    for (const { archivo, pagina, giro } of hojas) {
      // Un número fuera de rango daría la vuelta al pasar al motor y elegiría otra página.
      const existe = Number.isInteger(archivo) && archivo >= 0 && archivo < total;
      const valida = existe && esNatural(pagina) && GIROS.has(giro);
      const codigo = valida ? motor.pagina(archivo, pagina, giro) : -3;
      if (codigo < 0) return { ...fallo(codigo), archivo };
    }
  }
}

function numerar(motor, { vertical, horizontal, formato, tamano }) {
  const orden = [
    VERTICALES.indexOf(vertical),
    HORIZONTALES.indexOf(horizontal),
    FORMATOS.indexOf(formato),
  ];
  const codigo = orden.every((i) => i >= 0) ? motor.numerar(...orden, tamano) : -4;
  if (codigo < 0) return fallo(codigo);
}

function marcar(motor, { texto, tamano, opacidad }) {
  // Un acento puede llegar suelto, junto a su letra, y el motor solo escribe letras completas.
  const bytes = new TextEncoder().encode(texto.normalize('NFC'));
  const codigo = motor.marcar(meter(motor, bytes), bytes.length, tamano, opacidad);
  if (codigo < 0) return fallo(codigo);
}

function exportar(motor, pedido) {
  const { archivos, salidas } = pedido;
  const error =
    agregarArchivos(motor, archivos) ||
    elegirHojas(motor, salidas, archivos.length) ||
    (pedido.numerar && numerar(motor, pedido.numerar)) ||
    (pedido.marca && marcar(motor, pedido.marca));
  if (error) return error;
  const formularios = motor.formularios() === 1;
  const hechas = [];
  let dudas = false;
  let camposSinDibujo = 0;
  do {
    const largo = motor.exportar();
    if (largo < 0) return fallo(largo);
    hechas.push(copiar(motor, motor.salida(), largo));
    dudas ||= motor.dudas() === 1;
    camposSinDibujo += motor.campos_sin_dibujo();
  } while (hechas.length < salidas.length);
  return { ok: true, salidas: hechas, formularios, dudas, camposSinDibujo };
}

function empacar(motor, { archivos }) {
  for (const { nombre, bytes } of archivos) {
    if (!(bytes instanceof Uint8Array)) return fallo(-1);
    const texto = new TextEncoder().encode(nombre);
    let codigo = motor.nombre(meter(motor, texto), texto.length);
    if (codigo >= 0) codigo = motor.contenido(meter(motor, bytes), bytes.length);
    if (codigo < 0) return fallo(codigo);
  }
  const largo = motor.empacar();
  return largo < 0 ? fallo(largo) : { ok: true, bytes: copiar(motor, motor.salida(), largo) };
}

// Exportar y empacar dejan estado en el motor: cada pedido estrena instancia.
const enNueva = (correr) => (modulo, pedido) => correr(nueva(modulo), pedido);

const ACCIONES = {
  contar: { pieza: 0, correr: conBytes(contar) },
  dibujar: { pieza: 1, correr: conBytes(dibujar) },
  abrir: { pieza: 1, correr: abrir },
  medir: { pieza: 1, correr: conAbierto(medir) },
  cerrar: { pieza: 1, correr: cerrar },
  exportar: { pieza: 0, correr: enNueva(exportar) },
  empacar: { pieza: 0, correr: enNueva(empacar) },
};
const DIBUJAR_ABIERTO = { pieza: 1, correr: conAbierto(dibujarAbierto) };

// `dibujar` sin bytes y con archivo es el de un PDF ya abierto.
const accionDe = ({ accion, archivo, bytes }) =>
  accion === 'dibujar' && bytes === undefined && archivo !== undefined
    ? DIBUJAR_ABIERTO
    : ACCIONES[accion];

function ejecutar({ correr }, modulo, pedido) {
  try {
    return correr(modulo, pedido);
  } catch (error) {
    console.error(error);
    return fallo('motor-detenido');
  }
}

async function atender({ id, ...pedido }) {
  const modulos = await compilados;
  const pedida = accionDe(pedido);
  const respuesta = modulos
    ? ejecutar(pedida, modulos[pedida.pieza], pedido)
    : fallo('navegador-sin-soporte');
  const { imagen, bytes, numeros, salidas = [] } = respuesta;
  const entregados = [imagen, bytes, numeros, ...salidas].filter(Boolean).map((arreglo) => arreglo.buffer);
  postMessage({ id, ...respuesta }, entregados);
}

addEventListener('message', ({ data }) => {
  if (!Object.hasOwn(ACCIONES, data?.accion)) throw new TypeError(`acción desconocida: ${data?.accion}`);
  atender(data);
});
