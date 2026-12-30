// La cuadrícula: las hojas con sus miniaturas, cortarlas, arrastrarlas, verlas en grande y el teclado.
import { aImagen, anchoAPpp } from '../mesa/salida.mjs';
import { copiaDe, plural } from './avisos.mjs';
import { borrarPagina, claveDeSellos, comoSeVe, pintarPagina, pintarSellos, salidasDe } from './panel.mjs';

const CONSERVADAS = 120;
// Antes de medir una hoja se le guarda el hueco de una carta.
const CARTA = { ancho: 612, alto: 792 };
const CANCELADO = { ok: false, error: 'cancelado' };
const GIRADA = { 0: '', 90: ', girada a la derecha', 180: ', de cabeza', 270: ', girada a la izquierda' };
const SE_ANIMAN = 150;
const PRESION_LARGA = 380;

const columnasDe = (lista) => getComputedStyle(lista).gridTemplateColumns.split(' ').length;

// De cada archivo que saldría, el lugar en la mesa de su primera y su última hoja.
function tramosDe(salidas, hojas) {
  const lugar = new Map(hojas.map(({ clave }, i) => [clave, i + 1]));
  return salidas.map((salida) => [lugar.get(salida[0].clave), lugar.get(salida.at(-1).clave)]);
}

const enTexto = (tramos) => tramos.map(([a, b]) => (a === b ? `${a}` : `${a}-${b}`)).join(', ');

// Un solo tramo con todas las hojas es lo mismo que no cortar.
function enOpciones(tramos, total) {
  const entero = tramos.length === 1 && tramos[0][0] === 1 && tramos[0][1] === total;
  return entero || !tramos.length ? { modo: 'todo' } : { modo: 'rangos', rangos: enTexto(tramos) };
}

// Corta, o vuelve a pegar, después de la hoja del lugar `i`. Los cortes son el texto de los rangos:
// devuelve las opciones que quedan, o solo lo que hay que decir si ahí no se puede.
export function cortarDespues({ hojas }, { salidas, error }, modo, i) {
  const [p, n] = [i + 1, hojas.length];
  if (p >= n) return { dicho: 'La última hoja no tiene nada después para cortar.' };
  const tramos = tramosDe(error || modo === 'elegidas' ? [hojas] : salidas, hojas);
  const partido = tramos.findIndex(([a, b]) => a <= p && p < b);
  let dicho;
  if (partido >= 0) {
    const [a, b] = tramos[partido];
    tramos.splice(partido, 1, [a, p], [p + 1, b]);
    dicho = `Corte después de la hoja ${p}. Salen ${tramos.length} PDF.`;
  } else {
    const antes = tramos.findIndex(([, b]) => b === p);
    const luego = tramos.findIndex(([a]) => a === p + 1);
    if (antes < 0 || luego < 0) return { dicho: 'Ahí no hay corte: una de esas hojas no se va a descargar.' };
    tramos[antes] = [tramos[antes][0], tramos[luego][1]];
    tramos.splice(luego, 1);
    dicho = `Las hojas ${p} y ${p + 1} quedan en el mismo PDF.`;
  }
  return { dicho, cambio: { formato: 'pdf', ...enOpciones(tramos, n) } };
}

// Los cortes son de las hojas. Al quitar, cada tramo pierde las que salieron; al agregar, las nuevas
// entran donde esté la última. Al mover o girar siguen las mismas y el corte se queda en su lugar.
// Devuelve las opciones que cambian: un texto que todavía dice lo mismo, o que no vale, no se toca.
export function seguirHojas(antes, despues, opciones) {
  const total = despues.hojas.length;
  if (opciones.modo !== 'rangos' || total === antes.hojas.length) return {};
  const { salidas, error } = salidasDe(antes, opciones);
  if (error) return {};
  const [habia, hay] = [antes, despues].map(({ hojas }) => new Set(hojas.map(({ clave }) => clave)));
  const ultima = antes.hojas.at(-1);
  const nuevas = despues.hojas.filter(({ clave }) => !habia.has(clave));
  const siguen = salidas.map((salida) => [
    ...salida.filter(({ clave }) => hay.has(clave)),
    ...(salida.at(-1) === ultima ? nuevas : []),
  ]);
  const quedan = enOpciones(tramosDe(siguen.filter(({ length }) => length), despues.hojas), total);
  const escrito = salidasDe(despues, opciones);
  const dice = escrito.error ? '' : enTexto(tramosDe(escrito.salidas, despues.hojas));
  return dice === quedan.rangos ? {} : quedan;
}

// Para cada hoja que va: su lugar en la descarga, en qué archivo cae y si ahí empieza o termina.
function repartoDe({ salidas, error }, { formato, modo }) {
  const orden = new Map();
  let total = 0;
  salidas.forEach((salida, g) =>
    salida.forEach(({ clave }, j) => {
      const suyo = orden.get(clave);
      if (suyo) suyo.otros.push(g + 1);
      else orden.set(clave, { orden: total, g, primera: j === 0, ultima: j === salida.length - 1, otros: [] });
      total += 1;
    }),
  );
  const cortes = (salidas.length > 1 || modo === 'rangos') && !error;
  return { orden, total, cortes, conCortes: cortes && formato === 'pdf', error, modo };
}

// Las imágenes de las hojas: se piden al acercarse a la vista y se conservan las más cercanas.
function crearMiniaturas({ pedidos, leer, nodoDe, alCambiar, alFallar }) {
  const medidas = new Map(); // de cada página, en puntos y sin el giro de la mesa
  const imagenes = new Map();
  const pendientes = new Map();
  const cercanas = new Set();
  const rotas = new Set();
  const avisados = new Set();

  const observador = new IntersectionObserver(
    (entradas) => {
      for (const { target, isIntersecting } of entradas) {
        const { clave } = target.dataset;
        if (isIntersecting) {
          cercanas.add(clave);
        } else {
          cercanas.delete(clave);
          if (cortar(clave)) alCambiar(clave);
        }
      }
      repartir();
    },
    { rootMargin: '600px 0px', scrollMargin: '600px 0px' },
  );

  function cortar(clave) {
    pendientes.get(clave)?.abort();
    return pendientes.delete(clave);
  }

  function soltar(clave) {
    URL.revokeObjectURL(imagenes.get(clave));
    imagenes.delete(clave);
    alCambiar(clave);
  }

  // Pide las que faltan de las más cercanas y suelta las que sobran, de las más lejanas.
  function repartir() {
    const lugares = new Map(leer().mesa.hojas.map((hoja, i) => [hoja.clave, { hoja, i }]));
    const vistas = [...cercanas].filter((clave) => lugares.has(clave));
    const centro = vistas.reduce((suma, clave) => suma + lugares.get(clave).i, 0) / (vistas.length || 1);
    const lejania = (clave) =>
      lugares.has(clave) ? Math.abs(lugares.get(clave).i - centro) : Number.MAX_SAFE_INTEGER;
    const queridas = vistas.sort((a, b) => lejania(a) - lejania(b)).slice(0, CONSERVADAS);
    for (const clave of queridas) {
      if (!imagenes.has(clave) && !pendientes.has(clave) && !rotas.has(clave)) cargar(lugares.get(clave).hoja);
    }
    const sobran = imagenes.size - CONSERVADAS;
    if (sobran > 0) {
      [...imagenes.keys()].sort((a, b) => lejania(b) - lejania(a)).slice(0, sobran).forEach(soltar);
    }
  }

  async function medir({ clave, archivo, pagina }) {
    if (!medidas.has(clave)) {
      const respuesta = await pedidos.medir(archivo, pagina);
      if (!respuesta.ok) return respuesta;
      medidas.set(clave, { ancho: respuesta.ancho, alto: respuesta.alto });
      alCambiar(clave);
    }
    return { ok: true, medida: medidas.get(clave) };
  }

  // `comoVa` recibe la medida ya sabida y dice cuántos pixeles lleva cada punto y si urge.
  async function dibujar(hoja, comoVa, signal) {
    const medido = await medir(hoja);
    if (signal.aborted) return CANCELADO;
    if (!medido.ok) return medido;
    const { escala, aLaVista } = comoVa(medido.medida);
    const ancho = anchoAPpp(medido.medida, 72 * escala);
    const dibujo = await pedidos.dibujar(hoja.archivo, hoja.pagina, ancho, { aLaVista, signal });
    if (signal.aborted) return CANCELADO;
    if (!dibujo.ok) return dibujo;
    try {
      return { ok: true, imagen: await aImagen(dibujo, 'png') };
    } catch (error) {
      console.error(error);
      return { ok: false, error: 'sin-imagen' };
    }
  }

  async function cargar(hoja) {
    const { clave, archivo } = hoja;
    const control = new AbortController();
    const comoMiniatura = (medida) => {
      const nodo = nodoDe(clave);
      const { top, bottom } = nodo.getBoundingClientRect();
      return {
        escala: (nodo.clientWidth * Math.min(devicePixelRatio, 2)) / medida.ancho,
        aLaVista: bottom > 0 && top < innerHeight,
      };
    };
    pendientes.set(clave, control);
    alCambiar(clave);
    const hecha = await dibujar(hoja, comoMiniatura, control.signal);
    if (control.signal.aborted) return;
    pendientes.delete(clave);
    if (hecha.ok) imagenes.set(clave, URL.createObjectURL(hecha.imagen));
    else if (hecha.error !== 'cancelado') rotas.add(clave);
    alCambiar(clave);
    if (imagenes.size > CONSERVADAS) repartir();
    // Una nota por archivo basta, aunque le fallen muchas hojas.
    if (!rotas.has(clave) || avisados.has(archivo)) return;
    avisados.add(archivo);
    alFallar(archivo, hecha.error);
  }

  return {
    de: (clave) => ({
      medida: medidas.get(clave) ?? CARTA,
      url: imagenes.get(clave),
      abriendo: pendientes.has(clave),
    }),
    dibujar,
    observar: (nodo) => observador.observe(nodo),
    retirar(nodo) {
      const { clave } = nodo.dataset;
      observador.unobserve(nodo);
      cercanas.delete(clave);
      cortar(clave);
    },
    olvidar(archivo) {
      const suyas = (claves) => [...claves].filter((clave) => clave.startsWith(`${archivo}:`));
      for (const clave of suyas(imagenes.keys())) {
        URL.revokeObjectURL(imagenes.get(clave));
        imagenes.delete(clave);
      }
      for (const clave of suyas(medidas.keys())) medidas.delete(clave);
    },
    vaciar() {
      for (const clave of [...pendientes.keys()]) cortar(clave);
      for (const url of imagenes.values()) URL.revokeObjectURL(url);
      for (const guardado of [medidas, imagenes, cercanas, rotas, avisados]) guardado.clear();
    },
  };
}

// Una hoja dibujada a su tamaño en la pantalla, no ampliada de su miniatura. De a una: al pedir otra,
// la anterior se cancela y se suelta.
function crearNitida({ miniaturas, alCambiar }) {
  let actual = {};

  function soltar() {
    actual.control?.abort();
    URL.revokeObjectURL(actual.url);
    actual = {};
  }

  // `escalaPara` recibe la medida de la hoja y dice cuánto mide en la pantalla cada uno de sus puntos.
  // Si es la misma y al mismo tamaño, se queda la que hay.
  async function pedir(hoja, escalaPara) {
    const { clave } = hoja;
    const pixeles = (medida) => escalaPara(medida) * devicePixelRatio;
    const escala = pixeles(miniaturas.de(clave).medida);
    if (actual.clave === clave && actual.escala === escala) return;
    soltar();
    const este = { clave, escala, abriendo: true, control: new AbortController() };
    actual = este;
    const comoVa = (medida) => ({ escala: pixeles(medida), aLaVista: true });
    const hecha = await miniaturas.dibujar(hoja, comoVa, este.control.signal);
    if (actual !== este) return;
    este.abriendo = false;
    if (hecha.ok) este.url = URL.createObjectURL(hecha.imagen);
    else console.error(`Sin la hoja ${clave} nítida: ${hecha.error}`);
    alCambiar();
  }

  // Mientras llega se usa su miniatura.
  function de({ clave }) {
    const { medida, url: chica } = miniaturas.de(clave);
    const suya = actual.clave === clave ? actual : {};
    const url = suya.url ?? chica;
    return { medida, url, abriendo: !url && Boolean(suya.abriendo) };
  }

  return {
    pedir,
    de,
    soltar,
    // Cambió la miniatura de una hoja.
    cambio: (clave) => actual.clave === clave && alCambiar(),
  };
}

// La hoja más cercana al punto: primero su renglón, buscando por mitades, y luego su columna.
function destinoEn(lista, x, y) {
  const hojas = lista.children;
  const columnas = columnasDe(lista);
  const caja = (i) => hojas[i].getBoundingClientRect();
  let [desde, hasta] = [0, Math.ceil(hojas.length / columnas) - 1];
  while (desde < hasta) {
    const medio = (desde + hasta) >> 1;
    if (caja(medio * columnas).bottom < y) desde = medio + 1;
    else hasta = medio;
  }
  const arriba = caja(desde * columnas).top;
  if (desde > 0 && arriba - y > y - caja((desde - 1) * columnas).bottom) desde -= 1;
  const centro = (i) => caja(i).left + caja(i).width / 2;
  let mejor = desde * columnas;
  for (let i = mejor + 1; i < Math.min((desde + 1) * columnas, hojas.length); i++) {
    if (Math.abs(x - centro(i)) < Math.abs(x - centro(mejor))) mejor = i;
  }
  return { lugar: mejor, despues: x > centro(mejor) };
}

// Con ratón se arrastra de una vez; con el dedo, tras presionar un momento.
function crearArrastre({ lista, superficie, leer, hacer, nodoDe }) {
  let arrastre = null;
  let acabaDeArrastrar = false;
  const marcadas = () => lista.querySelectorAll('.caer-antes, .caer-despues');

  function iniciar() {
    const { mesa } = leer();
    const claves = mesa.elegidas.has(arrastre.clave)
      ? mesa.hojas.filter(({ clave }) => mesa.elegidas.has(clave)).map(({ clave }) => clave)
      : [arrastre.clave];
    const fantasma = document.createElement('div');
    fantasma.className = 'fantasma';
    const cuantas = document.createElement('p');
    cuantas.textContent = plural(claves.length, 'hoja', 'hojas');
    fantasma.append(nodoDe(arrastre.clave).querySelector('.papel > svg').cloneNode(true), cuantas);
    document.body.append(fantasma);
    for (const clave of claves) nodoDe(clave).classList.add('arrastrada');
    Object.assign(arrastre, { activo: true, claves, fantasma });
    acabaDeArrastrar = true;
    llevar();
  }

  function marcar() {
    for (const nodo of marcadas()) nodo.classList.remove('caer-antes', 'caer-despues');
    const { lugar, despues } = destinoEn(lista, arrastre.x, arrastre.y);
    arrastre.antesDe = lugar + (despues ? 1 : 0);
    lista.children[lugar].classList.add(despues ? 'caer-despues' : 'caer-antes');
  }

  // En el celular la mesa llega hasta debajo de las barras.
  const entreBarras = () => ({
    top: document.querySelector('.cabecera').getBoundingClientRect().bottom,
    bottom: document.querySelector('.herramientas').getBoundingClientRect().top,
  });

  // Cerca de la orilla la mesa se recorre sola, un paso por cuadro mientras el puntero siga ahí.
  function rodar() {
    const angosto = matchMedia('(max-width: 900px)').matches;
    const { top, bottom } = angosto ? entreBarras() : superficie.getBoundingClientRect();
    const paso = arrastre.y < top + 50 ? -14 : arrastre.y > bottom - 50 ? 14 : 0;
    arrastre.cuadro =
      paso &&
      requestAnimationFrame(() => {
        (angosto ? document.scrollingElement : superficie).scrollTop += paso;
        marcar();
        rodar();
      });
  }

  function llevar() {
    arrastre.fantasma.style.transform = `translate(${arrastre.x + 10}px, ${arrastre.y + 10}px)`;
    marcar();
    if (!arrastre.cuadro) rodar();
  }

  function soltar(cancela) {
    if (!arrastre) return;
    const { activo, reloj, cuadro, fantasma, claves, antesDe } = arrastre;
    clearTimeout(reloj);
    arrastre = null;
    if (!activo) return;
    cancelAnimationFrame(cuadro);
    fantasma.remove();
    for (const nodo of lista.querySelectorAll('.arrastrada')) nodo.classList.remove('arrastrada');
    for (const nodo of marcadas()) nodo.classList.remove('caer-antes', 'caer-despues');
    if (!cancela) hacer('soltar-en', { claves, antesDe });
  }

  lista.addEventListener('pointerdown', (evento) => {
    acabaDeArrastrar = false;
    const nodo = evento.target.closest('.papel')?.closest('.hoja');
    if (!nodo || evento.button) return;
    const { clientX: x, clientY: y, pointerType: tipo } = evento;
    arrastre = { clave: nodo.dataset.clave, x, y, tipo, activo: false };
    if (tipo !== 'mouse') arrastre.reloj = setTimeout(iniciar, PRESION_LARGA);
  });
  addEventListener('pointermove', ({ clientX: x, clientY: y }) => {
    if (!arrastre) return;
    if (arrastre.activo) {
      Object.assign(arrastre, { x, y });
      return llevar();
    }
    const lejos = Math.hypot(x - arrastre.x, y - arrastre.y);
    if (arrastre.tipo !== 'mouse') {
      if (lejos > 10) soltar(true);
    } else if (lejos > 6) {
      Object.assign(arrastre, { x, y });
      iniciar();
    }
  });
  addEventListener('pointerup', () => soltar(false));
  addEventListener('pointercancel', () => soltar(true));
  addEventListener('touchmove', (evento) => arrastre?.activo && evento.preventDefault(), { passive: false });
  addEventListener('contextmenu', (evento) => arrastre?.tipo === 'touch' && evento.preventDefault());
  addEventListener('keydown', (evento) => evento.key === 'Escape' && arrastre?.activo && soltar(true));

  // El clic que cierra un arrastre no elige la hoja.
  return { acabaDeArrastrar: () => acabaDeArrastrar };
}

function crearVisor({ leer, miniaturas, sellar, hacer }) {
  const dialogo = document.querySelector('#d-ver');
  const caja = document.querySelector('#ver-hoja');
  const svg = caja.querySelector('svg');
  const titulo = document.querySelector('#ver-titulo');
  const nitida = crearNitida({ miniaturas, alCambiar: pintar });
  let lugar = 0;

  function pintar() {
    const hoja = leer().mesa.hojas[lugar];
    const { medida, url, abriendo } = nitida.de(hoja);
    const vista = comoSeVe(medida, hoja.giro);
    svg.setAttribute('viewBox', `0 0 ${vista.ancho} ${vista.alto}`);
    const fondo = svg.querySelector('rect');
    fondo.setAttribute('width', vista.ancho);
    fondo.setAttribute('height', vista.alto);
    pintarPagina(svg.querySelector('.c'), medida, hoja.giro, url);
    sellar(svg.querySelector('.s'), hoja, lugar, vista);
    caja.querySelector('.espera').hidden = !abriendo;
  }

  // Lo que mide cada punto cuando la hoja llena el diálogo.
  const escalaCon = (giro) => (medida) => {
    const vista = comoSeVe(medida, giro);
    return Math.min(caja.clientWidth / vista.ancho, caja.clientHeight / vista.alto);
  };

  function ver(cual) {
    const { mesa, archivos } = leer();
    const total = mesa.hojas.length;
    if (!total) return;
    lugar = (cual + total) % total;
    const hoja = mesa.hojas[lugar];
    const { nombre } = archivos.get(hoja.archivo);
    titulo.textContent = `Hoja ${lugar + 1} de ${total}. ${nombre}, hoja ${hoja.pagina}`;
    if (!dialogo.open) dialogo.showModal();
    nitida.pedir(hoja, escalaCon(hoja.giro));
    pintar();
  }

  dialogo.addEventListener('click', ({ target }) => {
    const boton = target.closest('[data-ver]');
    if (boton) ver(lugar + Number(boton.dataset.ver));
  });
  dialogo.addEventListener('keydown', ({ key }) => {
    if (key === 'ArrowLeft') ver(lugar - 1);
    if (key === 'ArrowRight') ver(lugar + 1);
  });
  dialogo.addEventListener('close', () => {
    nitida.soltar();
    borrarPagina(svg);
    titulo.textContent = '';
    hacer('ver-cerrado', leer().mesa.hojas[lugar]?.clave);
  });

  addEventListener('resize', () => dialogo.open && ver(lugar));

  return { ver, cerrar: () => dialogo.close(), cambio: nitida.cambio };
}

// La sucesión más larga de nodos que ya van en orden: esos no se mueven.
function yaEnOrden(nodos, lugarDe) {
  const finales = []; // finales[n]: dónde acaba la mejor sucesión de n + 1 nodos
  const previo = [];
  nodos.forEach((nodo, i) => {
    let [desde, hasta] = [0, finales.length];
    while (desde < hasta) {
      const medio = (desde + hasta) >> 1;
      if (lugarDe(nodos[finales[medio]]) < lugarDe(nodo)) desde = medio + 1;
      else hasta = medio;
    }
    previo[i] = finales[desde - 1];
    finales[desde] = i;
  });
  const quietos = new Set();
  for (let i = finales.at(-1); i !== undefined; i = previo[i]) quietos.add(nodos[i]);
  return quietos;
}

// Deja los nodos en ese orden moviendo solo los que cambiaron.
function colocar(lista, nodos) {
  const actuales = new Map([...lista.children].map((nodo, i) => [nodo, i]));
  const quietos = yaEnOrden(nodos.filter((nodo) => actuales.has(nodo)), (nodo) => actuales.get(nodo));
  let siguiente = null;
  for (let i = nodos.length - 1; i >= 0; i--) {
    if (!quietos.has(nodos[i])) lista.insertBefore(nodos[i], siguiente);
    siguiente = nodos[i];
  }
}

const deslizar = (antes) => {
  for (const [nodo, previa] of antes) {
    if (!nodo.isConnected) continue;
    const { left, top } = nodo.getBoundingClientRect();
    const [x, y] = [previa.left - left, previa.top - top];
    if (!x && !y) continue;
    nodo.animate([{ transform: `translate(${x}px, ${y}px)` }, { transform: 'none' }], {
      duration: 190,
      easing: 'cubic-bezier(.2,.7,.3,1)',
    });
  }
};

// Cómo se pone en el nodo cada dato de una hoja; solo se toca lo que cambió.
const PONER = {
  posicion(nodo, posicion) {
    nodo.querySelector('b').textContent = posicion;
    nodo.setAttribute('aria-posinset', posicion);
  },
  cuantas: (nodo, cuantas) => nodo.setAttribute('aria-setsize', cuantas),
  elegida: (nodo, elegida) => nodo.setAttribute('aria-selected', elegida),
  conFoco: (nodo, conFoco) => (nodo.tabIndex = conFoco ? 0 : -1),
  nombre: (nodo, nombre) => nodo.setAttribute('aria-label', nombre),
  noVa: (nodo, noVa) => nodo.classList.toggle('no-va', noVa),
  sigue: (nodo, sigue) => nodo.classList.toggle('sigue', sigue),
  corte: (nodo, corte) => nodo.classList.toggle('corte', corte),
  costilla: (nodo, texto) => (nodo.querySelector('.costilla').textContent = texto),
  origen: (nodo, texto) => (nodo.querySelector('.origen').textContent = texto),
  color: (nodo, clase) => (nodo.querySelector('.pie').className = `pie ${clase}`),
  caja: (nodo, caja) => nodo.querySelector('.papel > svg').setAttribute('viewBox', caja),
  abriendo: (nodo, abriendo) => (nodo.querySelector('.espera').hidden = !abriendo),
  pagina: (nodo, _, { medida, giro, url }) => pintarPagina(nodo.querySelector('.c'), medida, giro, url),
  sellos: (nodo, _, { sellos, vista, puesto }) => pintarSellos(nodo.querySelector('.s'), sellos, vista, puesto),
};

const MUEVEN = new Set(['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End']);
const TECLAS = {
  ' ': (foco, mayus) => [mayus ? 'elegir-hasta' : 'alternar', foco],
  enter: (foco) => ['ver-hoja', foco],
  escape: () => ['ninguna'],
  delete: () => ['quitar-foco'],
  backspace: () => ['quitar-foco'],
  r: (_, mayus) => [mayus ? 'girar-izq' : 'girar-der', { conFoco: true }],
  c: (foco) => ['cortar-en', foco],
  m: () => ['mover', { conFoco: true }],
};

// A qué lugar lleva la tecla desde `i`; fuera de la mesa si no lleva a ninguno.
function vecino(tecla, i, total, columnas) {
  if (tecla === 'Home') return 0;
  if (tecla === 'End') return total - 1;
  if (tecla === 'ArrowLeft') return i - 1;
  if (tecla === 'ArrowRight') return i + 1;
  if (tecla === 'ArrowUp') return i - columnas;
  if (i + columnas < total) return i + columnas;
  return Math.floor(i / columnas) < Math.floor((total - 1) / columnas) ? total - 1 : total;
}

export function crearHojas({ pedidos, leer, hacer }) {
  const lista = document.querySelector('#hojas');
  const superficie = document.querySelector('#superficie');
  const quieto = matchMedia('(prefers-reduced-motion: reduce)');
  const nodos = new Map();
  const pintado = new WeakMap();
  let lugares = new Map();
  let reparto;
  let sellos;

  const nodoDe = (clave) => nodos.get(clave);
  const miniaturas = crearMiniaturas({
    pedidos,
    leer,
    nodoDe,
    alCambiar(clave) {
      repintar(clave);
      visor.cambio(clave);
      deCerca.cambio(clave);
    },
    alFallar: (archivo, error) => hacer('fallo-de-dibujo', { archivo, error }),
  });
  const arrastre = crearArrastre({ lista, superficie, leer, hacer, nodoDe });
  const visor = crearVisor({ leer, miniaturas, sellar, hacer });
  const deCerca = crearNitida({ miniaturas, alCambiar: () => hacer('lamina') });

  // El lugar con el que la hoja se numera; sin reparto válido, el que tiene en la mesa.
  function puestoDe({ clave }, i) {
    const { orden, total, error, modo } = reparto;
    if (error && modo !== 'elegidas') return { orden: i, total: leer().mesa.hojas.length };
    const suyo = orden.get(clave);
    return suyo && { orden: suyo.orden, total };
  }

  function sellar(grupo, hoja, i, vista) {
    pintarSellos(grupo, sellos, vista, puestoDe(hoja, i));
  }

  function datosDe(hoja, i) {
    const { mesa, foco, archivos } = leer();
    const { clave, pagina, giro } = hoja;
    const { nombre, letra, clase } = archivos.get(hoja.archivo);
    const n = mesa.hojas.length;
    const suyo = reparto.orden.get(clave);
    const puesto = puestoDe(hoja, i);
    const elegida = mesa.elegidas.has(clave);
    const { medida, url, abriendo } = miniaturas.de(clave);
    const vista = comoSeVe(medida, giro);
    const enCual = reparto.cortes && suyo ? `, va en el PDF ${suyo.g + 1}` : '';
    const fuera = puesto ? '' : ', no se descarga';
    let costilla = 'No se descarga';
    if (suyo) {
      const otros = suyo.otros.length ? ` y ${suyo.otros.join(', ')}` : '';
      costilla = suyo.primera ? `PDF ${suyo.g + 1}${otros}` : '';
    }
    return {
      campos: {
        posicion: i + 1,
        cuantas: n,
        elegida,
        conFoco: clave === foco,
        nombre: `Hoja ${i + 1} de ${n}, hoja ${pagina} de ${nombre}${GIRADA[giro]}${enCual}${fuera}`,
        noVa: !puesto && !(reparto.modo === 'elegidas' && !mesa.elegidas.size),
        sigue: Boolean(suyo) && !suyo.ultima,
        corte: reparto.conCortes && Boolean(suyo?.ultima) && i < n - 1,
        costilla,
        origen: `${letra}, hoja ${pagina}`,
        color: clase,
        abriendo,
        caja: `0 0 ${vista.ancho} ${vista.alto}`,
        pagina: `${url} ${giro} ${medida.ancho} ${medida.alto}`,
        // Sin imagen la hoja es un hueco en blanco: no lleva número ni marca.
        sellos: url ? `${claveDeSellos(sellos, puesto)} ${vista.ancho} ${vista.alto}` : '',
      },
      sellos,
      medida,
      giro,
      url,
      vista,
      puesto: url ? puesto : undefined,
    };
  }

  function pintarHoja(hoja, i) {
    const nodo = nodos.get(hoja.clave);
    const datos = datosDe(hoja, i);
    const previos = pintado.get(nodo) ?? {};
    for (const [campo, valor] of Object.entries(datos.campos)) {
      if (previos[campo] !== valor) PONER[campo](nodo, valor, datos);
    }
    pintado.set(nodo, datos.campos);
  }

  function repintar(clave) {
    const i = lugares.get(clave);
    if (i !== undefined && nodos.has(clave)) pintarHoja(leer().mesa.hojas[i], i);
  }

  function crear(clave) {
    const nodo = copiaDe('t-hoja');
    nodo.dataset.clave = clave;
    nodos.set(clave, nodo);
    miniaturas.observar(nodo);
    return nodo;
  }

  function retirar(clave) {
    const nodo = nodos.get(clave);
    miniaturas.retirar(nodo);
    nodo.remove();
    nodos.delete(clave);
  }

  function pintar(plan, { animar = false } = {}) {
    const { mesa, opciones } = leer();
    reparto = repartoDe(plan, opciones);
    sellos = plan.sellos;
    lugares = new Map(mesa.hojas.map(({ clave }, i) => [clave, i]));
    for (const clave of [...nodos.keys()]) if (!lugares.has(clave)) retirar(clave);
    const antes =
      animar && !quieto.matches && mesa.hojas.length < SE_ANIMAN
        ? [...nodos.values()].map((nodo) => [nodo, nodo.getBoundingClientRect()])
        : [];
    colocar(lista, mesa.hojas.map(({ clave }) => nodos.get(clave) ?? crear(clave)));
    mesa.hojas.forEach(pintarHoja);
    lista.classList.toggle('con-cortes', reparto.conCortes);
    deslizar(antes);
  }

  lista.addEventListener('click', ({ target, shiftKey }) => {
    const nodo = target.closest('.hoja');
    if (arrastre.acabaDeArrastrar() || !nodo) return;
    const { clave } = nodo.dataset;
    if (target.closest('.tijera')) return hacer('cortar-en', clave);
    if (!target.closest('.papel')) return;
    nodo.focus({ preventScroll: true });
    hacer(shiftKey ? 'elegir-hasta' : 'alternar', clave);
  });
  lista.addEventListener('dblclick', ({ target }) => {
    const nodo = target.closest('.papel')?.closest('.hoja');
    if (nodo) hacer('ver-hoja', nodo.dataset.clave);
  });
  lista.addEventListener('focusin', ({ target }) => hacer('foco', target.closest('.hoja').dataset.clave));
  lista.addEventListener('keydown', (evento) => {
    const { mesa, foco } = leer();
    const i = lugares.get(foco);
    if (i === undefined) return;
    const { key, shiftKey, altKey } = evento;
    const conControl = evento.ctrlKey || evento.metaKey;
    let pedido;
    if (MUEVEN.has(key)) {
      evento.preventDefault();
      if (conControl) {
        if (!key.startsWith('Arrow')) return;
        pedido = [key === 'ArrowLeft' || key === 'ArrowUp' ? 'antes' : 'despues', { conFoco: true }];
      } else {
        const destino = mesa.hojas[vecino(key, i, mesa.hojas.length, columnasDe(lista))];
        if (!destino) return;
        pedido = ['ir', { clave: destino.clave, seguido: shiftKey }];
      }
    } else {
      const tecla = key.toLowerCase();
      if (conControl && tecla === 'a') pedido = ['todas'];
      else if (!conControl && !altKey) pedido = TECLAS[tecla]?.(foco, shiftKey);
      if (!pedido) return;
      evento.preventDefault();
    }
    hacer(...pedido);
  });

  return {
    pintar,
    repintar,
    ver: (clave) => visor.ver(lugares.get(clave) ?? 0),
    // Medida e imagen de una hoja para verla en otro lado, donde cada punto suyo mide `escala`.
    lamina(hoja, escala) {
      deCerca.pedir(hoja, () => escala);
      return deCerca.de(hoja);
    },
    enfocar: (clave) => nodos.get(clave)?.focus({ preventScroll: true }),
    asomar: (clave) => nodos.get(clave)?.scrollIntoView({ block: 'nearest' }),
    tieneFoco: () => lista.contains(document.activeElement),
    olvidar(archivo) {
      miniaturas.olvidar(archivo);
      deCerca.soltar();
    },
    vaciar() {
      visor.cerrar();
      deCerca.soltar();
      for (const clave of [...nodos.keys()]) retirar(clave);
      miniaturas.vaciar();
    },
  };
}
