// Las notas sobre la mesa, los textos de error y lo que se dice en voz alta.
const DURA_LO_DICHO = 5000;

export const plural = (n, uno, varios) => `${n} ${n === 1 ? uno : varios}`;

export const copiaDe = (plantilla) =>
  document.getElementById(plantilla).content.firstElementChild.cloneNode(true);

const conContrasena = (nombre) => [
  `«${nombre}» tiene contraseña`,
  'PDF Paisa todavía no abre archivos con contraseña. Quítasela en el programa donde la pusiste y vuelve a agregarlo.',
];

// Por momento y código: el título y qué hacer.
const TEXTOS = {
  agregar: {
    '-1': (nombre) => [
      `«${nombre}» está dañado y no se pudo abrir`,
      'Vuelve a descargarlo de donde lo sacaste o pide otra copia, y agrégalo de nuevo. Lo demás en la mesa sigue igual.',
    ],
    '-2': conContrasena,
    '-4': (nombre) => [
      `«${nombre}» es demasiado grande para abrirlo`,
      'Hazlo más chico o pártelo en varios archivos y vuelve a agregarlo.',
    ],
    '-8': (nombre) => [
      `«${nombre}» no es una imagen que podamos abrir`,
      'Guárdala de nuevo como JPG o PNG y agrégala otra vez.',
    ],
    vacio: (nombre) => [
      `«${nombre}» está vacío`,
      'Vuelve a descargarlo de donde lo sacaste o pide otra copia, y agrégalo de nuevo.',
    ],
    'tipo-desconocido': (nombre) => [
      `«${nombre}» no es PDF, JPG ni PNG`,
      'Guárdalo como PDF desde el programa donde lo hiciste y vuelve a agregarlo.',
    ],
    'sin-heic': (nombre) => [
      'Este navegador no abre fotos HEIC',
      `Conviértela a JPG o ábrela en Safari. Archivo: «${nombre}».`,
    ],
  },
  // Una hoja que no se pudo dibujar no tiene texto propio.
  dibujar: {},
  exportar: {
    '-2': conContrasena,
    '-4': () => ['El archivo que saldría es demasiado grande', 'Divídelo en partes.'],
    '-5': () => [
      'No se pudo limpiar el PDF por completo, así que no lo descargamos',
      'Ábrelo en tu lector de PDF, guárdalo como un PDF nuevo y agrégalo otra vez.',
    ],
    '-6': () => [
      'Hay letras que no se pueden escribir en la marca de agua',
      'Usa letras, números y signos comunes.',
    ],
    '-7': () => ['No hay hojas que descargar', 'Agrega un archivo o elige al menos una hoja.'],
  },
};

const EN_CUALQUIER_MOMENTO = {
  'tardo-demasiado': ['Tardó demasiado y lo detuvimos', 'Prueba con menos hojas o con un archivo más ligero.'],
  'motor-detenido': ['El motor se detuvo con este archivo', 'Vuelve a guardarlo como un PDF nuevo y agrégalo otra vez.'],
};

function textoDe(codigo, momento, nombre) {
  const propio = TEXTOS[momento][codigo];
  if (propio) {
    const [titulo, texto] = propio(nombre ?? 'Un archivo');
    const falta = nombre && !`${titulo}${texto}`.includes(nombre);
    return [titulo, falta ? `${texto} Archivo: «${nombre}».` : texto];
  }
  const comun = EN_CUALQUIER_MOMENTO[codigo];
  if (comun) return [comun[0], nombre ? `${comun[1]} Archivo: «${nombre}».` : comun[1]];
  console.error(codigo);
  return ['No se pudo. Recarga la página e inténtalo otra vez', nombre ? `Archivo: «${nombre}».` : ''];
}

export function crearAvisos() {
  const notas = document.querySelector('#notas');
  const dicho = document.querySelector('#dicho');
  const superficie = document.querySelector('#superficie');
  let reloj;

  function boton(nota, [rotulo, alPulsar]) {
    const nuevo = document.createElement('button');
    nuevo.type = 'button';
    nuevo.className = 'simple';
    nuevo.textContent = rotulo;
    nuevo.addEventListener('click', () => {
      nota.remove();
      alPulsar?.();
    });
    return nuevo;
  }

  function nota({ titulo, texto, mal = false, botones = [['Entendido']] }) {
    const nueva = copiaDe('t-nota');
    nueva.classList.toggle('mal', mal);
    nueva.setAttribute('role', mal ? 'alert' : 'status');
    nueva.querySelector('h2').textContent = titulo;
    nueva.querySelector('p').textContent = texto;
    const par = nueva.querySelector('.par');
    par.append(...botones.map((uno) => boton(nueva, uno)));
    par.hidden = !botones.length;
    notas.append(nueva);
    superficie.scrollTop = 0;
  }

  // `cancelado` es lo que la persona pidió: no se le avisa.
  function fallo(codigo, momento, nombre) {
    if (codigo === 'cancelado') return;
    if (codigo === 'navegador-sin-soporte') return sinSoporte();
    const [titulo, texto] = textoDe(codigo, momento, nombre);
    nota({ titulo, texto, mal: true });
  }

  function sinSoporte() {
    if (document.body.classList.contains('sin-soporte')) return;
    document.body.classList.add('sin-soporte');
    for (const boton of document.querySelectorAll('.utiles button')) boton.disabled = true;
    notas.replaceChildren();
    nota({
      titulo: 'Este navegador no puede abrir PDF Paisa',
      texto: 'Actualízalo, o abre esta página en una versión reciente de Chrome, Edge, Firefox o Safari. No se abrió ningún archivo.',
      botones: [],
    });
  }

  // Contesta si la persona quiere abrirlo; al cortarse `corte`, que no.
  const preguntarPesado = ({ name, size }, enTelefono, corte) =>
    new Promise((listo) => {
      const peso = `Pesa ${Math.round(size / 1024 / 1024)} MB y puede cerrar la página a medio trabajo.`;
      corte.addEventListener('abort', () => listo(false), { once: true });
      nota({
        titulo: `«${name}» es demasiado grande${enTelefono ? ' para este celular' : ''}`,
        texto: enTelefono ? `${peso} Mejor ábrelo en una computadora.` : peso,
        botones: [
          ['Abrir de todos modos', () => listo(true)],
          ['No abrir', () => listo(false)],
        ],
      });
    });

  function decir(texto) {
    dicho.textContent = texto;
    clearTimeout(reloj);
    reloj = setTimeout(() => (dicho.textContent = ''), DURA_LO_DICHO);
  }

  function limpiar() {
    notas.replaceChildren();
    dicho.textContent = '';
  }

  return { nota, fallo, sinSoporte, preguntarPesado, decir, limpiar };
}
