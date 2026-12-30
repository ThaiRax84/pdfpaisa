// Las opciones de descarga y la vista previa de la hoja con su número y su marca de agua.
import { cadaN, porRangos, soloElegidas, todoJunto, unaPorHoja } from '../mesa/documento.mjs';
import { plural } from './avisos.mjs';
import { errorDeEntero, errorDeMarca, leerEntero, mostrarError } from './campos.mjs';

// Las mismas medidas, grises y letra con los que escribe el motor (motor/armar/src/sellos.rs): la
// vista previa tiene que coincidir con lo que se descarga.
const MARGEN = 28;
const MAYUSCULA = 0.718;
const BAJO_LINEA = 0.225;
const LETRA = 'Helvetica, Arial, sans-serif';
const GRIS_NUMERO = '#404040';
const GRIS_MARCA = '#808080';

// Del recorte que se ve de cerca, en puntos.
const CERCA = { ancho: 304, alto: 92 };

const LUGARES = { a: 'arriba', b: 'abajo', i: 'izquierda', c: 'centro', d: 'derecha' };
const FORMATOS = { n: 'numero', de: 'total', pag: 'pagina' };
const ROTULOS = {
  numero: (numero) => `${numero}`,
  total: (numero, total) => `${numero} de ${total}`,
  pagina: (numero, total) => `Página ${numero} de ${total}`,
};

// Lo que dice cada texto cuando no se sabe qué número sigue.
const SIN_NUMERO = { numero: 'Número', total: 'Número y total', pagina: 'Página, número y total' };

// Donde puede haber un error: cada uno tiene su lugar junto al campo.
const CON_ERROR = ['elegidas', 'cada', 'rangos', 'num-inicio', 'num-tam', 'marca-texto'];
// Por identificador del campo, el menor y el mayor que admite.
const LIMITES = { cada: [1, 999], 'num-inicio': [0, 99999], 'num-tam': [6, 36] };

export const opcionesIniciales = () => ({
  modo: 'todo',
  cada: 2,
  rangos: '',
  formato: 'pdf',
  ppp: 150,
  numerar: false,
  lugar: 'bc',
  forma: 'n',
  inicio: 1,
  tam: 11,
  marcar: false,
  marca: 'COPIA',
  marcaTam: 120,
  marcaOpa: 20,
});

const MODOS = {
  todo: todoJunto,
  elegidas: soloElegidas,
  una: unaPorHoja,
  cada: (mesa, { cada }) => cadaN(mesa, cada),
  rangos: (mesa, { rangos }) => porRangos(mesa, rangos),
};

// Qué hojas lleva cada archivo que saldría. Con un error, todas van juntas y no se descarga.
export function salidasDe(mesa, opciones) {
  const conError = (error) => ({ salidas: todoJunto(mesa), error });
  if (opciones.modo === 'elegidas' && !mesa.elegidas.size) {
    return { salidas: [[]], error: 'Elige al menos una hoja en la mesa.' };
  }
  const malCada = opciones.modo === 'cada' && errorDeEntero(opciones.cada, LIMITES.cada);
  if (malCada) return conError(malCada);
  try {
    return { salidas: MODOS[opciones.modo](mesa, opciones), error: '' };
  } catch (error) {
    if (!(error instanceof RangeError)) throw error;
    return conError(error.message);
  }
}

// Lo que `exportar` recibe para escribir el número y la marca.
function sellosPara({ numerar, lugar, forma, inicio, tam, marcar, marca, marcaTam, marcaOpa }) {
  return {
    numerar: numerar
      ? {
          vertical: LUGARES[lugar[0]],
          horizontal: LUGARES[lugar[1]],
          formato: FORMATOS[forma],
          tamano: tam,
          inicio,
        }
      : undefined,
    marca: marcar
      ? { texto: marca.normalize('NFC'), tamano: marcaTam, opacidad: marcaOpa / 100 }
      : undefined,
  };
}

const sinErrores = (errores) => !Object.values(errores).some(Boolean);

// Lo que se descargaría y, por campo, lo que está mal. Lo que no se va a usar no cuenta, y un sello
// con algo mal no se pone: la vista previa no inventa otro.
export function planDe(mesa, opciones) {
  const { modo, numerar, inicio, tam, marcar, marca } = opciones;
  const { salidas, error } = salidasDe(mesa, opciones);
  const delNumero = numerar && {
    'num-inicio': errorDeEntero(inicio, LIMITES['num-inicio']),
    'num-tam': errorDeEntero(tam, LIMITES['num-tam']),
  };
  const deLaMarca = marcar && { 'marca-texto': errorDeMarca(marca) };
  const errores = { [modo]: error, ...delNumero, ...deLaMarca };
  return {
    salidas,
    error,
    errores,
    vale: sinErrores(errores) && salidas.flat().length > 0,
    sellos: sellosPara({
      ...opciones,
      numerar: numerar && !error && sinErrores(delNumero),
      marcar: marcar && sinErrores(deLaMarca),
    }),
  };
}

export const comoSeVe = ({ ancho, alto }, giro) =>
  giro % 180 ? { ancho: alto, alto: ancho } : { ancho, alto };

const crearSvg = (padre, nombre, atributos) => {
  const nodo = padre.appendChild(document.createElementNS(padre.namespaceURI, nombre));
  for (const [clave, valor] of Object.entries(atributos)) nodo.setAttribute(clave, valor);
  return nodo;
};

// La imagen de la página, girada como en la mesa. `medida` es la del PDF, sin ese giro.
export function pintarPagina(grupo, medida, giro, url) {
  grupo.replaceChildren();
  if (!url) return;
  const { ancho, alto } = comoSeVe(medida, giro);
  crearSvg(grupo, 'image', {
    href: url,
    width: medida.ancho,
    height: medida.alto,
    preserveAspectRatio: 'none',
    transform: `translate(${ancho / 2} ${alto / 2}) rotate(${giro}) translate(${-medida.ancho / 2} ${-medida.alto / 2})`,
  });
}

// Quita la imagen de la página y lo que lleva encima.
export function borrarPagina(svg) {
  for (const grupo of svg.querySelectorAll('g')) grupo.replaceChildren();
}

let regla;
// El largo del texto con letra de un punto. Arial mide lo mismo que la Helvetica del motor.
function largoDe(texto) {
  regla ??= new OffscreenCanvas(1, 1).getContext('2d');
  regla.font = `1000px ${LETRA}`;
  return regla.measureText(texto).width / 1000;
}

function pintarMarca(grupo, { ancho, alto }, { texto, tamano, opacidad }) {
  const diagonal = Math.hypot(ancho, alto);
  const [coseno, seno] = [ancho / diagonal, alto / diagonal];
  const [largo, grueso] = [largoDe(texto), MAYUSCULA + 2 * BAJO_LINEA];
  const cabe = Math.min(
    ancho / (largo * coseno + grueso * seno),
    alto / (largo * seno + grueso * coseno),
  );
  const puesto = Math.min(tamano, cabe);
  crearSvg(grupo, 'text', {
    transform: `translate(${ancho / 2} ${alto / 2}) rotate(${(-Math.atan2(alto, ancho) * 180) / Math.PI})`,
    y: (MAYUSCULA * puesto) / 2,
    'text-anchor': 'middle',
    'font-family': LETRA,
    'font-size': puesto,
    fill: GRIS_MARCA,
    'fill-opacity': opacidad,
  }).textContent = texto;
}

function pintarNumero(grupo, { ancho, alto }, { vertical, horizontal, formato, tamano, inicio }, puesto) {
  const [x, ancla] = {
    izquierda: [MARGEN, 'start'],
    centro: [ancho / 2, 'middle'],
    derecha: [ancho - MARGEN, 'end'],
  }[horizontal];
  crearSvg(grupo, 'text', {
    x,
    y: vertical === 'arriba' ? MARGEN + MAYUSCULA * tamano : alto - MARGEN,
    'text-anchor': ancla,
    'font-family': LETRA,
    'font-size': tamano,
    fill: GRIS_NUMERO,
  }).textContent = ROTULOS[formato](inicio + puesto.orden, inicio + puesto.total - 1);
}

// `puesto` es el lugar de la hoja en la descarga; sin él, no va y no lleva nada.
export function pintarSellos(grupo, { numerar, marca }, medida, puesto) {
  grupo.replaceChildren();
  if (!puesto) return;
  if (marca) pintarMarca(grupo, medida, marca);
  if (numerar) pintarNumero(grupo, medida, numerar, puesto);
}

// Cambia cuando cambia algo de lo que `pintarSellos` dibuja.
export const claveDeSellos = ({ numerar, marca }, puesto) =>
  puesto ? JSON.stringify([marca, numerar && { ...numerar, ...puesto }]) : '';

const enteroDe = (campo) => leerEntero(campo.value, LIMITES[campo.id]);

// Por nombre o identificador del control: qué cambia en las opciones.
const CAMBIOS = {
  modo: (campo) => ({ modo: campo.value }),
  formato: (campo) => ({ formato: campo.value }),
  ppp: (campo) => ({ ppp: Number(campo.value) }),
  lugar: (campo) => ({ lugar: campo.value }),
  cada: (campo) => ({ modo: 'cada', cada: enteroDe(campo) }),
  rangos: (campo) => ({ modo: 'rangos', rangos: campo.value }),
  'con-numero': (campo) => ({ numerar: campo.checked }),
  marcar: (campo) => ({ marcar: campo.checked }),
  'num-forma': (campo) => ({ forma: campo.value }),
  'num-inicio': (campo) => ({ inicio: enteroDe(campo) }),
  'num-tam': (campo) => ({ tam: enteroDe(campo) }),
  'marca-texto': (campo) => ({ marca: campo.value }),
  'marca-tam': (campo) => ({ marcaTam: Number(campo.value) }),
  'marca-opa': (campo) => ({ marcaOpa: Number(campo.value) }),
};

const rotuloDeBajar = ({ formato }, salidas) => {
  const total = salidas.flat().length;
  if (formato === 'pdf') {
    return salidas.length === 1
      ? `Descargar PDF de ${plural(total, 'hoja', 'hojas')}`
      : `Descargar ${salidas.length} PDF en un ZIP`;
  }
  const tipo = formato.toUpperCase();
  return total === 1 ? `Descargar 1 ${tipo}` : `Descargar ${total} ${tipo} en un ZIP`;
};

// `lamina` entrega la medida y la imagen de una hoja dibujada a esa escala, y avisa si llega otra mejor.
export function crearPanel({ leer, hacer, lamina }) {
  const $ = (selector) => document.querySelector(selector);
  const formulario = $('#opciones');
  const rangos = $('#rangos');
  const bajar = $('#descargar');
  const botonPanel = $('.b-panel');
  for (const [campo, [min, max]] of Object.entries(LIMITES)) Object.assign($(`#${campo}`), { min, max });

  function pintarModos({ formato, modo, rangos: escritos }, elegidas) {
    const imagen = formato !== 'pdf';
    formulario.querySelector(`input[name="modo"][value="${modo}"]`).checked = true;
    formulario.querySelector(`input[name="formato"][value="${formato}"]`).checked = true;
    // Volver a poner lo mismo movería el cursor de quien está escribiendo.
    if (rangos.value !== escritos) rangos.value = escritos;
    $('#t-todo').textContent = imagen ? 'Todas las hojas' : 'Todo en un PDF';
    $('#n-elegidas').textContent = elegidas || '';
    for (const renglon of document.querySelectorAll('.solo-pdf')) renglon.hidden = imagen;
    $('#resolucion').hidden = !imagen;
  }

  const ayudaDe = ({ formato, modo }) => {
    if (formato !== 'pdf') return 'Sale una imagen por hoja.';
    return modo === 'rangos'
      ? 'Cada coma empieza otro PDF. «8-» llega hasta la última.'
      : 'También puedes cortar entre dos hojas, sobre la mesa.';
  };

  function pintarErrores(opciones, errores) {
    // Los rangos recién elegidos no están mal: falta escribirlos, y eso lo pide la ayuda.
    const falta = opciones.rangos.trim() ? undefined : errores.rangos;
    const enRojo = falta ? { ...errores, rangos: '' } : errores;
    for (const campo of CON_ERROR) mostrarError(campo, enRojo[campo] ?? '');
    const ocupada = enRojo.rangos || enRojo.elegidas;
    $('#ayuda-rangos').textContent = ocupada ? '' : (falta ?? ayudaDe(opciones));
  }

  // Cada texto se muestra como lo llevará la primera hoja.
  function pintarFormas({ inicio }, { salidas, error }) {
    const ultimo = inicio + salidas.flat().length - 1;
    for (const opcion of $('#num-forma').options) {
      const formato = FORMATOS[opcion.value];
      opcion.textContent =
        error || Number.isNaN(inicio) ? SIN_NUMERO[formato] : ROTULOS[formato](inicio, ultimo);
    }
  }

  function pintarCerca(opciones, mesa, { salidas, sellos }) {
    const van = salidas.flat();
    const cerca = $('#cerca');
    // Con el panel cerrado no mide nada.
    if (!van.length || !cerca.clientWidth) return;
    const elegida = van.findIndex(({ clave }) => mesa.elegidas.has(clave));
    const orden = elegida >= 0 ? elegida : Math.min(1, van.length - 1);
    const hoja = van[orden];
    const dibujo = lamina(hoja, cerca.clientWidth / CERCA.ancho);
    const medida = comoSeVe(dibujo.medida, hoja.giro);
    const x = { i: 0, c: medida.ancho / 2 - CERCA.ancho / 2, d: medida.ancho - CERCA.ancho }[opciones.lugar[1]];
    const y = opciones.lugar[0] === 'a' ? 0 : medida.alto - CERCA.alto;
    cerca.setAttribute('viewBox', `${x} ${y} ${CERCA.ancho} ${CERCA.alto}`);
    pintarPagina(cerca.querySelector('.c'), dibujo.medida, hoja.giro, dibujo.url);
    $('.cerca .espera').hidden = !dibujo.abriendo;
    // Igual que en la mesa: sin imagen no lleva número ni marca.
    const puesto = dibujo.url && { orden, total: van.length };
    pintarSellos(cerca.querySelector('.s'), sellos, medida, puesto);
    $('#cerca-pie').textContent = `Hoja ${mesa.hojas.indexOf(hoja) + 1} de cerca`;
  }

  function pintar(plan) {
    const { mesa, opciones, porAbrir, abriendo } = leer();
    pintarModos(opciones, mesa.elegidas.size);
    pintarErrores(opciones, plan.errores);
    $('#detalle-numerar').hidden = !opciones.numerar;
    $('#detalle-marcar').hidden = !opciones.marcar;
    $('#con-numero').checked = opciones.numerar;
    $('#marcar').checked = opciones.marcar;
    $('#o-tam').textContent = `${opciones.marcaTam} pt`;
    $('#o-opa').textContent = `${opciones.marcaOpa} %`;
    pintarFormas(opciones, plan);
    if (opciones.numerar) pintarCerca(opciones, mesa, plan);
    const faltan = porAbrir > 0 || Boolean(abriendo);
    bajar.disabled = faltan || !plan.vale;
    const listo = plan.vale ? rotuloDeBajar(opciones, plan.salidas) : 'Descargar';
    bajar.textContent = faltan ? 'Faltan hojas por abrir' : listo;
  }

  // En el celular el panel tapa la mesa; en la computadora siempre está a la vista.
  function abrir(abre) {
    document.body.classList.toggle('con-panel', abre);
    botonPanel.setAttribute('aria-expanded', abre);
    if (abre) {
      $('#tablero').scrollIntoView();
      $('.cerrar-panel').focus({ preventScroll: true });
    } else {
      botonPanel.focus();
    }
  }

  const aLaVista = (detalle) => {
    const angosto = matchMedia('(max-width: 900px)').matches;
    $(detalle).closest('.bloque').scrollIntoView({ block: angosto ? 'start' : 'nearest' });
  };

  formulario.addEventListener('input', ({ target }) => {
    const control = target.type === 'radio' ? target.name : target.id;
    hacer('opciones', { cambio: CAMBIOS[control](target), anotar: control === 'modo' });
    if (control === 'modo' && (target.value === 'cada' || target.value === 'rangos')) {
      $(`#${target.value}`).focus();
    }
    if (control === 'con-numero' && target.checked) aLaVista('#detalle-numerar');
    if (control === 'marcar' && target.checked) aLaVista('#detalle-marcar');
  });
  formulario.addEventListener('submit', (evento) => {
    evento.preventDefault();
    if (!bajar.disabled) hacer('descargar');
  });

  // Con otro tamaño de pantalla o de zoom, la hoja de cerca se vuelve a dibujar.
  addEventListener('resize', () => hacer('lamina'));

  return {
    pintar,
    abrir,
    abierto: () => document.body.classList.contains('con-panel'),
    enfocarBajar: () => bajar.focus(),
    reiniciar() {
      formulario.reset();
      borrarPagina($('#cerca'));
    },
  };
}
