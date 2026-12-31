// Arranque de la pantalla. El estado de la mesa vive aquí: cada pieza lo lee y avisa lo que hizo
// la persona.
import {
  agregarArchivo,
  archivosEnUso,
  deshacer,
  elegir,
  elegirNinguna,
  elegirRango,
  elegirTodas,
  girar,
  mesaVacia,
  mover,
  quitarArchivo,
  quitarHojas,
  rehacer,
} from './mesa/documento.mjs';
import { crearPedidos } from './mesa/pedidos.mjs';
import { copiaDe, crearAvisos, plural } from './pantalla/avisos.mjs';
import { errorDeEntero, leerEntero, mostrarError } from './pantalla/campos.mjs';
import { crearDescarga } from './pantalla/descarga.mjs';
import { cortarDespues, crearHojas, seguirHojas } from './pantalla/hojas.mjs';
import { crearPanel, opcionesIniciales, planDe } from './pantalla/panel.mjs';

// Los mismos pasos que guarda la mesa: así cada paso de aquí tiene el suyo allá.
const PASOS = 100;
const PESADO_EN_TELEFONO = 50 * 1024 * 1024;
const PESADO = 200 * 1024 * 1024;
const COLORES = 6;

const SOLO_PDF = 'application/pdf';
const SOLO_IMAGENES = 'image/png,image/jpeg';
const PIDE_ELEGIDAS = {
  quitar: 'Elige las hojas que quieres quitar.',
  extraer: 'Elige las hojas que quieres extraer.',
  ordenar: 'Arrastra las hojas a su lugar.',
  girar: 'Elige las hojas que quieres girar.',
};

const $ = (selector) => document.querySelector(selector);
const angosto = matchMedia('(max-width: 900px)');
const enTelefono = matchMedia('(hover: none) and (pointer: coarse)');

const estadoInicial = () => ({
  mesa: mesaVacia(),
  opciones: opcionesIniciales(),
  // Pasos para deshacer. La mesa guarda sus hojas; los cortes son opciones y se guardan aquí.
  hechos: [],
  deshechos: [],
  foco: null,
  ancla: null,
  archivos: new Map(), // de cada clave: nombre, letra y color
  abriendo: null,
  porAbrir: 0,
});

const estado = estadoInicial();
let lugarDelFoco = 0;
let tanda = new AbortController();
let turno = Promise.resolve();
// Lo que hará, cuando sus archivos queden en la mesa, la herramienta que abrió el selector.
let alCargarlos = null;

const pedidos = crearPedidos();
const avisos = crearAvisos();
const leer = () => estado;
const hacer = (accion, dato) => ACCIONES[accion](dato);
const hojas = crearHojas({ pedidos, leer, hacer });
const panel = crearPanel({ leer, hacer, lamina: hojas.lamina });
const descarga = crearDescarga({ pedidos, avisos });

const planActual = () => planDe(estado.mesa, estado.opciones);
const lugarDe = (buscada) => estado.mesa.hojas.findIndex(({ clave }) => clave === buscada);
const elegidasEnOrden = () =>
  estado.mesa.hojas.filter(({ clave }) => estado.mesa.elegidas.has(clave)).map(({ clave }) => clave);
const clavesDe = (archivo) =>
  estado.mesa.hojas.filter((hoja) => hoja.archivo === archivo).map(({ clave }) => clave);
const conHojas = () => {
  const usados = new Set(estado.mesa.hojas.map(({ archivo }) => archivo));
  return estado.mesa.archivos.filter(({ clave }) => usados.has(clave));
};
const seQuitaron = (n) =>
  `${n === 1 ? 'Se quitó 1 hoja' : `Se quitaron ${n} hojas`}. Puedes deshacerlo.`;

/* ---------- Pintar ---------- */

const letraDe = (i) => String.fromCharCode(65 + (i % 26)).repeat(Math.floor(i / 26) + 1);

function identidadNueva(nombre) {
  const usados = new Set([...estado.archivos.values()].map(({ indice }) => indice));
  let indice = 0;
  while (usados.has(indice)) indice += 1;
  return { nombre, indice, letra: letraDe(indice), clase: `t${indice % COLORES}` };
}

// Sin número de hojas, el archivo todavía se está abriendo.
function ceja({ nombre, letra, clase }, cuantas) {
  const nueva = copiaDe('t-ceja');
  nueva.classList.add(clase);
  const [elegirlo, fuera] = nueva.querySelectorAll('button');
  elegirlo.querySelector('b').textContent = letra;
  elegirlo.querySelector('.rotulo').textContent = nombre.replace(/\.\w+$/, '');
  elegirlo.querySelector('.cuantas').textContent = cuantas ?? '';
  if (cuantas === undefined) {
    nueva.classList.add('cargando');
    elegirlo.setAttribute('aria-label', `${nombre}, archivo ${letra}`);
    fuera.setAttribute('aria-label', `Cancelar ${nombre}`);
    fuera.title = 'Cancelar';
    const barra = nueva.querySelector('progress');
    barra.hidden = false;
    barra.setAttribute('aria-label', `Abriendo ${nombre}`);
  } else {
    const suyas = plural(cuantas, 'hoja', 'hojas');
    elegirlo.title = `Elegir las hojas de ${nombre}`;
    elegirlo.setAttribute('aria-label', `Elegir ${suyas} de ${nombre}, archivo ${letra}`);
    fuera.setAttribute('aria-label', `Quitar ${nombre} de la mesa`);
    fuera.title = 'Quitar de la mesa';
  }
  return nueva;
}

function pintarCejas() {
  const cuentas = new Map();
  for (const { archivo } of estado.mesa.hojas) cuentas.set(archivo, (cuentas.get(archivo) ?? 0) + 1);
  const nuevas = conHojas().map(({ clave }) => {
    const nueva = ceja(estado.archivos.get(clave), cuentas.get(clave));
    nueva.dataset.archivo = clave;
    return nueva;
  });
  if (estado.abriendo) nuevas.push(ceja(estado.abriendo));
  const cejas = $('#cejas');
  const enfocado = cejas.contains(document.activeElement) && document.activeElement;
  cejas.replaceChildren(...nuevas);
  if (!enfocado) return;
  const { archivo } = enfocado.closest('.ceja').dataset;
  cejas.querySelector(`[data-archivo="${archivo}"] .${enfocado.className}`)?.focus();
}

// Al centro, para que las vecinas se asomen a los lados.
const asomarCeja = (cual) =>
  $(`#cejas ${cual}`)?.scrollIntoView({ block: 'nearest', inline: 'center' });
const cejaDe = (archivo) => `[data-archivo="${archivo}"]`;

function pintarBarra() {
  const { mesa, hechos, deshechos } = estado;
  const n = mesa.elegidas.size;
  const cuenta = n ? plural(n, 'elegida', 'elegidas') : plural(mesa.hojas.length, 'hoja', 'hojas');
  // Es una región viva: reescribir lo mismo lo volvería a decir.
  if ($('#cuenta').textContent !== cuenta) $('#cuenta').textContent = cuenta;
  for (const boton of document.querySelectorAll('[data-pide]')) boton.disabled = !n;
  $('[data-accion="todas"]').disabled = n === mesa.hojas.length;
  $('[data-accion="deshacer"]').disabled = !hechos.length;
  $('[data-accion="rehacer"]').disabled = !deshechos.length;
  // La mesa vacía esconde la barra: ahí se deshace desde la hoja de entrada.
  $('#regresar').hidden = !hechos.length;
}

// Si la hoja con el foco ya no está, lo toma la que quedó en su lugar.
function asentarFoco() {
  const { hojas: quedan } = estado.mesa;
  let i = lugarDe(estado.foco);
  if (i < 0) {
    i = Math.max(0, Math.min(lugarDelFoco, quedan.length - 1));
    estado.foco = quedan[i]?.clave ?? null;
  }
  lugarDelFoco = i;
}

function pintar({ animar = false } = {}) {
  const { mesa, abriendo } = estado;
  const hayHojas = mesa.hojas.length > 0 || Boolean(abriendo);
  document.body.classList.toggle('sin-hojas', !hayHojas);
  document.body.classList.toggle('hay-elegidas', mesa.elegidas.size > 0);
  if (!hayHojas && panel.abierto()) panel.abrir(false);
  const teniaFoco = hojas.tieneFoco();
  asentarFoco();
  const plan = planActual();
  hojas.pintar(plan, { animar });
  if (teniaFoco) recobrarFoco();
  pintarCejas();
  pintarBarra();
  panel.pintar(plan);
}

// El botón que se acaba de usar pudo apagarse, esconderse o quitarse.
function sePerdioElFoco() {
  const activo = document.activeElement;
  return activo === document.body || activo.disabled || !activo.getClientRects().length;
}

function recobrarFoco() {
  if (!sePerdioElFoco()) return;
  if (estado.foco) hojas.enfocar(estado.foco);
  else $('.hoja-entrada .fuerte').focus();
}

/* ---------- Cambiar la mesa ---------- */

const cortesDe = ({ modo, rangos }) => ({ modo, rangos });

function anotar(deMesa) {
  estado.hechos = [...estado.hechos, { deMesa, cortes: cortesDe(estado.opciones) }].slice(-PASOS);
  estado.deshechos = [];
}

// Lo que ya no puede volver ni con deshacer se suelta de la memoria.
function ponerMesa(mesa) {
  const antes = archivosEnUso(estado.mesa);
  estado.mesa = mesa;
  const quedan = archivosEnUso(mesa);
  for (const clave of antes) {
    if (quedan.has(clave)) continue;
    pedidos.soltar(clave);
    hojas.olvidar(clave);
    estado.archivos.delete(clave);
  }
  descarga.descartarAviso();
}

function cambiarMesa(mesa) {
  if (mesa === estado.mesa) return false;
  anotar(true);
  Object.assign(estado.opciones, seguirHojas(estado.mesa, mesa, estado.opciones));
  ponerMesa(mesa);
  return true;
}

function cambiarCortes(cambio) {
  anotar(false);
  Object.assign(estado.opciones, cambio);
  descarga.descartarResultado();
}

function regresar(de, a, enLaMesa, dicho) {
  const paso = de.pop();
  if (!paso) return;
  a.push({ deMesa: paso.deMesa, cortes: cortesDe(estado.opciones) });
  Object.assign(estado.opciones, paso.cortes);
  if (paso.deMesa) ponerMesa(enLaMesa(estado.mesa));
  pintar({ animar: true });
  avisos.decir(dicho);
}

function elegirEn(mesa) {
  estado.mesa = mesa;
  if (estado.opciones.modo === 'elegidas') descarga.descartarAviso();
  pintar();
}

// Las teclas sobre una hoja sin elegir actúan solo sobre ella.
function tomarElFoco(pedido) {
  if (!pedido?.conFoco || estado.mesa.elegidas.has(estado.foco)) return;
  estado.ancla = estado.foco;
  elegirEn(elegir(elegirNinguna(estado.mesa), estado.foco));
}

function ponerFoco(clave) {
  const anterior = estado.foco;
  if (clave === anterior) return;
  estado.foco = clave;
  asentarFoco();
  hojas.repintar(anterior);
  hojas.repintar(clave);
}

// Sin elegidas, giran todas.
function girarHojas(pedido, grados) {
  tomarElFoco(pedido);
  const { mesa } = estado;
  const claves = mesa.elegidas.size ? elegidasEnOrden() : mesa.hojas.map(({ clave }) => clave);
  const n = claves.length;
  if (!cambiarMesa(girar(mesa, claves, grados))) return;
  pintar();
  avisos.decir(n === 1 ? 'Se giró 1 hoja.' : `Se giraron ${n} hojas.`);
}

function moverA(claves, posicion) {
  if (!cambiarMesa(mover(estado.mesa, claves, posicion))) return false;
  pintar({ animar: true });
  const [primera, ultima] = [posicion + 1, posicion + claves.length];
  avisos.decir(
    claves.length === 1 ? `Ahora es la hoja ${primera}.` : `Ahora son las hojas ${primera} a ${ultima}.`,
  );
  return true;
}

// `antesDe` es un lugar de la mesa tal como está: ahí caen las que se mueven.
function moverAntesDe(claves, antesDe) {
  const cuales = new Set(claves);
  const quietas = estado.mesa.hojas.slice(0, antesDe).filter(({ clave }) => !cuales.has(clave));
  return moverA(claves, quietas.length);
}

function correr(pedido, paso) {
  tomarElFoco(pedido);
  const claves = elegidasEnOrden();
  if (!claves.length) return;
  const antesDe =
    paso < 0
      ? Math.max(0, lugarDe(claves[0]) - 1)
      : Math.min(estado.mesa.hojas.length, lugarDe(claves.at(-1)) + 2);
  if (!moverAntesDe(claves, antesDe)) {
    avisos.decir(paso < 0 ? 'Ya están al principio.' : 'Ya están al final.');
  }
  hojas.asomar(claves[0]);
}

const lugaresParaMover = (claves) => [1, estado.mesa.hojas.length - claves.length + 1];

function revisarMover() {
  const limites = lugaresParaMover(elegidasEnOrden());
  const error = errorDeEntero(leerEntero($('#mover-a').value, limites), limites);
  mostrarError('mover-a', error);
  $('#f-mover .fuerte').disabled = Boolean(error);
}

function abrirMover(pedido) {
  tomarElFoco(pedido);
  const claves = elegidasEnOrden();
  if (!claves.length) return avisos.decir(PIDE_ELEGIDAS.ordenar);
  const una = claves.length === 1;
  const primero = lugarDe(claves[0]) + 1;
  const [, ultimo] = lugaresParaMover(claves);
  $('#mover-titulo').textContent = una ? `Mover la hoja ${primero}` : `Mover ${claves.length} hojas`;
  $('#mover-pide').textContent = `Que ${una ? 'quede' : 'empiecen'} en el lugar (1 a ${ultimo})`;
  const campo = $('#mover-a');
  campo.max = ultimo;
  campo.value = Math.min(ultimo, primero);
  revisarMover();
  $('#d-mover').showModal();
  campo.select();
}

function moverAlLugarPedido() {
  const claves = elegidasEnOrden();
  moverA(claves, leerEntero($('#mover-a').value, lugaresParaMover(claves)) - 1);
  hojas.asomar(claves[0]);
}

function cortarEn(clave) {
  const { modo } = estado.opciones;
  const { dicho, cambio } = cortarDespues(estado.mesa, planActual(), modo, lugarDe(clave));
  if (cambio) {
    cambiarCortes(cambio);
    pintar();
  }
  avisos.decir(dicho);
}

function quitar(claves) {
  if (!claves.length) return avisos.decir(PIDE_ELEGIDAS.quitar);
  if (!cambiarMesa(quitarHojas(estado.mesa, claves))) return;
  pintar({ animar: true });
  avisos.decir(seQuitaron(claves.length));
}

function quitarDocumento(boton) {
  const { archivo } = boton.closest('.ceja').dataset;
  if (archivo === undefined) {
    const { nombre, cancelar } = estado.abriendo;
    cancelar();
    estado.abriendo = null;
    pintar();
    return avisos.decir(`Se canceló ${nombre}.`);
  }
  const n = clavesDe(Number(archivo)).length;
  cambiarMesa(quitarArchivo(estado.mesa, Number(archivo)));
  pintar({ animar: true });
  avisos.decir(seQuitaron(n));
}

// Por tramos seguidos: `elegirRango` junta cada uno con lo ya elegido.
function conSoloElegidas(mesa, archivo) {
  let elegida = elegirNinguna(mesa);
  let desde = null;
  mesa.hojas.forEach((hoja, i) => {
    if (hoja.archivo !== archivo) return;
    desde ??= hoja.clave;
    if (mesa.hojas[i + 1]?.archivo === archivo) return;
    elegida = elegirRango(elegida, desde, hoja.clave);
    desde = null;
  });
  return elegida;
}

function elegirDocumento(boton) {
  const archivo = Number(boton.closest('.ceja').dataset.archivo);
  const suyas = clavesDe(archivo);
  if (!suyas.length) return;
  const { elegidas } = estado.mesa;
  const yaEstaban = suyas.length === elegidas.size && suyas.every((clave) => elegidas.has(clave));
  elegirEn(yaEstaban ? elegirNinguna(estado.mesa) : conSoloElegidas(estado.mesa, archivo));
  asomarCeja(cejaDe(archivo));
  hojas.asomar(suyas[0]);
}

function extraer() {
  const n = estado.mesa.elegidas.size;
  if (!n) return avisos.decir(PIDE_ELEGIDAS.extraer);
  cambiarCortes({ modo: 'elegidas' });
  if (angosto.matches) panel.abrir(true);
  pintar();
  avisos.decir(`Solo se ${n === 1 ? 'descarga la hoja elegida' : `descargan las ${n} elegidas`}.`);
  panel.enfocarBajar();
}

function cambiarOpciones({ cambio, anotar: conHistoria }) {
  if (conHistoria) cambiarCortes(cambio);
  else Object.assign(estado.opciones, cambio);
  const { formato, modo } = estado.opciones;
  if (formato !== 'pdf' && (modo === 'una' || modo === 'cada')) estado.opciones.modo = 'todo';
  descarga.descartarResultado();
  pintar();
}

// Cambiar de modo es un paso que se deshace; las demás opciones no.
function ponerOpciones(cambio) {
  const { modo } = estado.opciones;
  cambiarOpciones({ cambio, anotar: (cambio.modo ?? modo) !== modo });
}

// En el celular el panel se abre antes de pintar: cerrado, la hoja de cerca no mide nada.
function abrirOpcion(cambio, campo) {
  if (angosto.matches && !panel.abierto()) panel.abrir(true);
  ponerOpciones(cambio);
  panel.enfocarCampo(campo);
}

/* ---------- Bajar ---------- */

function bajar() {
  const { salidas, sellos, vale } = planActual();
  const { opciones, porAbrir, abriendo, archivos } = estado;
  if (!vale || porAbrir || abriendo) return;
  const presentes = conHojas();
  descarga.bajar({
    salidas,
    formato: opciones.formato,
    ppp: opciones.ppp,
    sellos,
    base: presentes.length === 1 ? presentes[0].nombre : 'PDF unido',
    nombreDe: (clave) => archivos.get(clave)?.nombre,
  });
}

/* ---------- Agregar y vaciar ---------- */

const TODO_LO_QUE_ABRE = $('#selector').accept;

function abrirSelector(acepta = TODO_LO_QUE_ABRE, alCargar = null) {
  alCargarlos = alCargar;
  $('#selector').accept = acepta;
  $('#selector').click();
}

async function leerYAgregar(archivo, signal) {
  try {
    return await pedidos.agregar(new Uint8Array(await archivo.arrayBuffer()), { signal });
  } catch (error) {
    console.error(error);
    return { ok: false, error: 'no-se-leyo' };
  }
}

async function agregar(archivo, puestas) {
  const este = identidadNueva(archivo.name);
  const control = new AbortController();
  estado.abriendo = { ...este, cancelar: () => control.abort() };
  pintar();
  asomarCeja('.cargando');
  const respuesta = await leerYAgregar(archivo, control.signal);
  if (control.signal.aborted) return;
  estado.abriendo = null;
  if (respuesta.ok) {
    const { clave, tipo, paginas } = respuesta;
    estado.archivos.set(clave, este);
    cambiarMesa(agregarArchivo(estado.mesa, { clave, nombre: este.nombre, tipo, paginas }));
    puestas.push(...clavesDe(clave));
  } else {
    avisos.fallo(respuesta.error, 'agregar', este.nombre);
  }
  pintar();
}

async function abrirUno(archivo, corte, puestas) {
  if (corte.aborted) return;
  const enPantallaTactil = enTelefono.matches;
  const pesado = archivo.size >= (enPantallaTactil ? PESADO_EN_TELEFONO : PESADO);
  const abre = !pesado || (await avisos.preguntarPesado(archivo, enPantallaTactil, corte));
  if (corte.aborted) return;
  estado.porAbrir -= 1;
  if (abre) await agregar(archivo, puestas);
  else pintar();
}

// Si nadie movió el foco de donde se eligieron los archivos, pasa a la primera hoja nueva. Quien no lo
// tenía en nada, como al soltarlos con el ratón, se queda igual.
function pasarFoco(desde, primera) {
  if (desde === document.body) return;
  if (document.activeElement === desde || sePerdioElFoco()) hojas.enfocar(primera);
  recobrarFoco();
}

function anunciar(puestas, corte, desde, alCargar) {
  if (corte.aborted) return;
  pasarFoco(desde, puestas[0]);
  const n = puestas.length;
  if (!n) return;
  avisos.decir(n === 1 ? 'Se agregó 1 hoja.' : `Se agregaron ${n} hojas.`);
  asomarCeja(cejaDe(estado.mesa.hojas[lugarDe(puestas[0])]?.archivo));
  hojas.asomar(puestas[0]);
  if (estado.mesa.hojas.length) alCargar?.();
}

// De uno en uno y en el orden en que se eligieron.
function recibir(archivos, alCargar) {
  if (!archivos.length || document.body.classList.contains('sin-soporte')) return;
  const { signal } = tanda;
  const desde = document.activeElement;
  const puestas = [];
  estado.porAbrir += archivos.length;
  for (const archivo of archivos) turno = turno.then(() => abrirUno(archivo, signal, puestas));
  turno = turno.then(() => anunciar(puestas, signal, desde, alCargar));
  pintar();
}

function vaciarMesa() {
  $('#d-vaciar').close();
  tanda.abort();
  estado.abriendo?.cancelar();
  tanda = new AbortController();
  turno = Promise.resolve();
  descarga.vaciar();
  pedidos.vaciar();
  Object.assign(estado, estadoInicial());
  hojas.vaciar();
  avisos.limpiar();
  panel.reiniciar();
  pintar();
  // El navegador recuerda el último texto buscado (`RegExp.input`), y era el nombre de un archivo.
  /^/.test('');
  $('.hoja-entrada .fuerte').focus();
}

/* ---------- Lo que hace la persona ---------- */

// Con la mesa vacía, la herramienta primero pide el PDF y al cargarlo hace `alCargar`.
const conHojasPuestas = (hace, alCargar = hace) => (pedido) =>
  estado.mesa.hojas.length ? hace(pedido) : abrirSelector(SOLO_PDF, alCargar);
const pedirElegidas = (para) => () => avisos.decir(PIDE_ELEGIDAS[para]);

const ACCIONES = {
  agregar: () => abrirSelector(),
  fusionar: () => abrirSelector(SOLO_PDF, () => ponerOpciones({ modo: 'todo', formato: 'pdf' })),
  dividir: conHojasPuestas(() => abrirOpcion({ modo: 'cada', formato: 'pdf' }, '#cada')),
  quitar: conHojasPuestas(() => quitar(elegidasEnOrden()), pedirElegidas('quitar')),
  extraer: conHojasPuestas(extraer, pedirElegidas('extraer')),
  mover: conHojasPuestas(abrirMover, pedirElegidas('ordenar')),
  'girar-der': conHojasPuestas((pedido) => girarHojas(pedido, 90), pedirElegidas('girar')),
  'imagen-a-pdf': () => abrirSelector(SOLO_IMAGENES),
  'pdf-a-imagen': conHojasPuestas(() => abrirOpcion({ formato: 'jpg' }, '[name="formato"][value="jpg"]')),
  numerar: conHojasPuestas(() => abrirOpcion({ numerar: true }, '#con-numero')),
  'marca-de-agua': conHojasPuestas(() => abrirOpcion({ marcar: true }, '#marca-texto')),
  ver: conHojasPuestas(() => hojas.ver(elegidasEnOrden()[0])),
  deshacer: () => regresar(estado.hechos, estado.deshechos, deshacer, 'Cambio deshecho.'),
  rehacer: () => regresar(estado.deshechos, estado.hechos, rehacer, 'Cambio rehecho.'),
  vaciar: () => $('#d-vaciar').showModal(),
  'vaciar-ya': vaciarMesa,
  todas: () => elegirEn(elegirTodas(estado.mesa)),
  ninguna: () => elegirEn(elegirNinguna(estado.mesa)),
  alternar(clave) {
    estado.ancla = clave;
    elegirEn(elegir(estado.mesa, clave));
  },
  'elegir-hasta'(clave) {
    if (lugarDe(estado.ancla) < 0) return ACCIONES.alternar(clave);
    elegirEn(elegirRango(estado.mesa, estado.ancla, clave));
  },
  ir({ clave, seguido }) {
    if (seguido) elegirEn(elegirRango(estado.mesa, estado.foco, clave));
    ponerFoco(clave);
    hojas.enfocar(clave);
    hojas.asomar(clave);
  },
  foco: ponerFoco,
  'girar-izq': (pedido) => girarHojas(pedido, -90),
  antes: (pedido) => correr(pedido, -1),
  despues: (pedido) => correr(pedido, 1),
  'soltar-en': ({ claves, antesDe }) => moverAntesDe(claves, antesDe),
  cortar: () => cortarEn(elegidasEnOrden().at(-1)),
  'cortar-en': cortarEn,
  'ver-hoja': (clave) => hojas.ver(clave),
  'ver-cerrado'(clave) {
    if (!clave) return;
    ponerFoco(clave);
    hojas.enfocar(clave);
  },
  'quitar-foco': () => quitar(estado.mesa.elegidas.size ? elegidasEnOrden() : [estado.foco]),
  'quitar-doc': quitarDocumento,
  'elegir-doc': elegirDocumento,
  teclas: () => $('#d-teclas').showModal(),
  panel() {
    panel.abrir(!panel.abierto());
    panel.pintar(planActual());
  },
  opciones: cambiarOpciones,
  descargar: bajar,
  'otra-vez': bajar,
  'descargar-ya': () => descarga.aceptar(),
  'cancelar-armado'() {
    descarga.reposo();
    panel.enfocarBajar();
    avisos.decir('Se canceló la descarga.');
  },
  seguir() {
    descarga.reposo();
    panel.enfocarBajar();
  },
  volver() {
    descarga.reposo();
    if (panel.abierto()) panel.abrir(false);
  },
  lamina: () => panel.pintar(planActual()),
  'fallo-de-dibujo': ({ archivo, error }) =>
    avisos.fallo(error, 'dibujar', estado.archivos.get(archivo)?.nombre),
};

document.addEventListener('click', ({ target }) => {
  const boton = target.closest('[data-accion]');
  if (boton && !boton.disabled) {
    hacer(boton.dataset.accion, boton);
    recobrarFoco();
  } else {
    target.closest('[data-cierra]')?.closest('dialog').close();
  }
});

document.addEventListener('keydown', (evento) => {
  if (!(evento.ctrlKey || evento.metaKey) || $('dialog[open]')) return;
  // En un campo de texto, deshacer es el del navegador.
  if (document.activeElement.matches('input:not([type="radio"], [type="checkbox"]), select')) return;
  const tecla = evento.key.toLowerCase();
  if (tecla !== 'z' && tecla !== 'y') return;
  evento.preventDefault();
  hacer(tecla === 'y' || evento.shiftKey ? 'rehacer' : 'deshacer');
  recobrarFoco();
});

$('#mover-a').addEventListener('input', revisarMover);
$('#f-mover').addEventListener('submit', moverAlLugarPedido);
$('#selector').addEventListener('change', ({ target }) => {
  recibir([...target.files], alCargarlos);
  alCargarlos = null;
  target.value = '';
});
$('#selector').addEventListener('cancel', () => (alCargarlos = null));
$('#cejas').addEventListener(
  'wheel',
  (evento) => {
    if (!evento.deltaX) evento.currentTarget.scrollLeft += evento.deltaY;
  },
  { passive: true },
);

// Archivos soltados en cualquier parte de la ventana.
let dentro = 0;
const traeArchivos = (evento) => evento.dataTransfer?.types.includes('Files');
const soltando = (si) => document.body.classList.toggle('soltando', si);
addEventListener('dragenter', (evento) => {
  if (!traeArchivos(evento)) return;
  dentro += 1;
  soltando(true);
});
addEventListener('dragleave', (evento) => {
  if (!traeArchivos(evento)) return;
  dentro -= 1;
  if (dentro <= 0) {
    dentro = 0;
    soltando(false);
  }
});
addEventListener('dragover', (evento) => traeArchivos(evento) && evento.preventDefault());
addEventListener('drop', (evento) => {
  if (!traeArchivos(evento)) return;
  evento.preventDefault();
  dentro = 0;
  soltando(false);
  recibir([...evento.dataTransfer.files]);
});

/* ---------- Arranque ---------- */

// Un pedido vacío: la respuesta dice si este navegador puede con el motor.
function revisarSoporte() {
  const motor = new Worker('motor.mjs', { type: 'module' });
  motor.addEventListener('message', ({ data }) => {
    motor.terminate();
    if (data.error === 'navegador-sin-soporte') avisos.sinSoporte();
  });
  motor.addEventListener('error', () => {
    motor.terminate();
    avisos.fallo('motor-no-arranco', 'agregar');
  });
  motor.postMessage({ id: 0, accion: 'contar', bytes: new Uint8Array() });
}

async function guardarPrograma() {
  const sinRed = $('#sin-red');
  sinRed.textContent = 'Guardando el programa para usarlo sin internet';
  try {
    await navigator.serviceWorker.register('sw.js');
    await navigator.serviceWorker.ready;
    sinRed.textContent = 'Ya puedes desconectarte';
  } catch (error) {
    sinRed.textContent = '';
    console.error(error);
  }
}

revisarSoporte();
guardarPrograma();
