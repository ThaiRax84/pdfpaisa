// Las opciones de descarga y la vista previa de la hoja con su número y su marca de agua.
import { cadaN, porRangos, soloElegidas, todoJunto, unaPorHoja } from '../mesa/documento.mjs';
import { plural } from './avisos.mjs';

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
const FORMAS = {
  n: { formato: 'numero', rotulo: (numero) => `${numero}` },
  de: { formato: 'total', rotulo: (numero, total) => `${numero} de ${total}` },
  pag: { formato: 'pagina', rotulo: (numero, total) => `Página ${numero} de ${total}` },
};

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
  if (opciones.modo === 'cada' && !(opciones.cada >= 1)) {
    return conError('Escribe cuántas hojas lleva cada PDF.');
  }
  try {
    return { salidas: MODOS[opciones.modo](mesa, opciones), error: '' };
  } catch (error) {
    if (!(error instanceof RangeError)) throw error;
    return conError(error.message);
  }
}

// Lo que `exportar` recibe para escribir el número y la marca.
export function sellosPara({ numerar, lugar, forma, inicio, tam, marcar, marca, marcaTam, marcaOpa }) {
  return {
    numerar: numerar
      ? {
          vertical: LUGARES[lugar[0]],
          horizontal: LUGARES[lugar[1]],
          formato: FORMAS[forma].formato,
          tamano: tam,
          inicio,
        }
      : undefined,
    marca:
      marcar && marca.trim()
        ? { texto: marca.normalize('NFC'), tamano: marcaTam, opacidad: marcaOpa / 100 }
        : undefined,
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

function pintarNumero(grupo, { ancho, alto }, { lugar, forma, inicio, tam }, { orden, total }) {
  const [x, ancla] = {
    i: [MARGEN, 'start'],
    c: [ancho / 2, 'middle'],
    d: [ancho - MARGEN, 'end'],
  }[lugar[1]];
  crearSvg(grupo, 'text', {
    x,
    y: lugar[0] === 'a' ? MARGEN + MAYUSCULA * tam : alto - MARGEN,
    'text-anchor': ancla,
    'font-family': LETRA,
    'font-size': tam,
    fill: GRIS_NUMERO,
  }).textContent = FORMAS[forma].rotulo(inicio + orden, inicio + total - 1);
}

// `puesto` es el lugar de la hoja en la descarga; sin él, no va y no lleva nada.
export function pintarSellos(grupo, opciones, medida, puesto) {
  grupo.replaceChildren();
  if (!puesto) return;
  const { marca } = sellosPara(opciones);
  if (marca) pintarMarca(grupo, medida, marca);
  if (opciones.numerar) pintarNumero(grupo, medida, opciones, puesto);
}

// Cambia cuando cambia algo de lo que `pintarSellos` dibuja.
export function claveDeSellos(opciones, puesto) {
  if (!puesto) return '';
  const { numerar, lugar, forma, inicio, tam } = opciones;
  const numero = numerar && [lugar, forma, tam, inicio + puesto.orden, inicio + puesto.total - 1];
  return JSON.stringify([numero, sellosPara(opciones).marca]);
}

const entero = (campo, minimo, maximo, siFalta) => {
  const valor = Number.parseInt(campo.value, 10);
  return Number.isFinite(valor) ? Math.min(maximo, Math.max(minimo, valor)) : siFalta;
};

// Por nombre o identificador del control: qué cambia en las opciones.
const CAMBIOS = {
  modo: (campo) => ({ modo: campo.value }),
  formato: (campo) => ({ formato: campo.value }),
  ppp: (campo) => ({ ppp: Number(campo.value) }),
  lugar: (campo) => ({ lugar: campo.value }),
  cada: (campo) => ({ modo: 'cada', cada: Number.parseInt(campo.value, 10) }),
  rangos: (campo) => ({ modo: 'rangos', rangos: campo.value }),
  'con-numero': (campo) => ({ numerar: campo.checked }),
  marcar: (campo) => ({ marcar: campo.checked }),
  'num-forma': (campo) => ({ forma: campo.value }),
  'num-inicio': (campo) => ({ inicio: entero(campo, 0, 99999, 1) }),
  'num-tam': (campo) => ({ tam: entero(campo, 6, 36, 11) }),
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

// `lamina` entrega la imagen y la medida de una hoja, o nada mientras las consigue.
export function crearPanel({ leer, hacer, lamina }) {
  const $ = (selector) => document.querySelector(selector);
  const formulario = $('#opciones');
  const rangos = $('#rangos');
  const bajar = $('#descargar');
  const botonPanel = $('.b-panel');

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

  function pintarAyuda({ formato, modo, rangos: escritos }, error) {
    const ayuda = $('#ayuda-rangos');
    const malRango = modo === 'rangos' && Boolean(error) && Boolean(escritos.trim());
    rangos.setAttribute('aria-invalid', malRango);
    $('#cada').setAttribute('aria-invalid', modo === 'cada' && Boolean(error));
    ayuda.classList.toggle('mal', malRango || (modo !== 'rangos' && Boolean(error)));
    const sinError =
      formato !== 'pdf'
        ? 'Sale una imagen por hoja.'
        : modo === 'rangos'
          ? 'Cada coma empieza otro PDF. «8-» llega hasta la última.'
          : 'También puedes cortar entre dos hojas, sobre la mesa.';
    ayuda.textContent = error || sinError;
  }

  function pintarCerca(opciones, mesa, salidas) {
    const van = salidas.flat();
    if (!van.length) return;
    const elegida = van.findIndex(({ clave }) => mesa.elegidas.has(clave));
    const orden = elegida >= 0 ? elegida : Math.min(1, van.length - 1);
    const hoja = van[orden];
    const dibujo = lamina(hoja);
    if (!dibujo) return;
    const medida = comoSeVe(dibujo.medida, hoja.giro);
    const x = { i: 0, c: medida.ancho / 2 - CERCA.ancho / 2, d: medida.ancho - CERCA.ancho }[opciones.lugar[1]];
    const y = opciones.lugar[0] === 'a' ? 0 : medida.alto - CERCA.alto;
    const cerca = $('#cerca');
    cerca.setAttribute('viewBox', `${x} ${y} ${CERCA.ancho} ${CERCA.alto}`);
    pintarPagina(cerca.querySelector('.c'), dibujo.medida, hoja.giro, dibujo.url);
    pintarSellos(cerca.querySelector('.s'), opciones, medida, { orden, total: van.length });
    $('#cerca-pie').textContent = `Hoja ${mesa.hojas.indexOf(hoja) + 1} de cerca`;
  }

  function pintar({ salidas, error }) {
    const { mesa, opciones, porAbrir, abriendo } = leer();
    pintarModos(opciones, mesa.elegidas.size);
    pintarAyuda(opciones, error);
    $('#detalle-numerar').hidden = !opciones.numerar;
    $('#detalle-marcar').hidden = !opciones.marcar;
    $('#con-numero').checked = opciones.numerar;
    $('#marcar').checked = opciones.marcar;
    $('#o-tam').textContent = `${opciones.marcaTam} pt`;
    $('#o-opa').textContent = `${opciones.marcaOpa} %`;
    if (opciones.numerar) pintarCerca(opciones, mesa, salidas);
    const faltan = porAbrir > 0 || Boolean(abriendo);
    bajar.disabled = faltan || Boolean(error) || !salidas.flat().length;
    bajar.textContent = faltan ? 'Faltan hojas por abrir' : error ? 'Descargar' : rotuloDeBajar(opciones, salidas);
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

  return {
    pintar,
    abrir,
    abierto: () => document.body.classList.contains('con-panel'),
    enfocarBajar: () => bajar.focus(),
    reiniciar: () => formulario.reset(),
  };
}
