// Lo que se baja: armar el PDF o las imágenes, avisar antes de entregarlo y decir en qué va.
import { paraExportar } from '../mesa/documento.mjs';
import { descargar, hojaAImagen, nombreDeSalida } from '../mesa/salida.mjs';
import { copiaDe, plural } from './avisos.mjs';

const PARTES = { para: '#listo-para', armando: '#caja-armando', revisa: '#revisa', hecho: '#hecho' };
const CANCELADO = { ok: false, error: 'cancelado' };
const CAMPOS_FIJOS = ['El formulario ya no se podrá llenar.', 'Se ve igual, pero sus campos quedan fijos.'];

// Lo que la persona tiene que saber de lo que se armó.
function porRevisar({ camposSinDibujo, dudas, formularios }) {
  const lista = [];
  if (camposSinDibujo > 0) {
    const campos =
      camposSinDibujo === 1
        ? 'Hay 1 campo que puede verse vacío o con un dato viejo.'
        : `Hay ${camposSinDibujo} campos que pueden verse vacíos o con un dato viejo.`;
    lista.push(['Revisa tu formulario.', `${campos} Compara la descarga con tu original antes de usarla.`]);
  }
  if (dudas) {
    lista.push(['Revisa el archivo antes de borrar tu original.', 'Una parte del PDF no se pudo leer completa.']);
  }
  if (formularios) lista.push(CAMPOS_FIJOS);
  return lista;
}

const queArma = ({ formato, salidas }) => {
  if (formato !== 'pdf') return 'Armando las imágenes';
  return salidas.length === 1 ? 'Armando el PDF' : `Armando ${salidas.length} PDF`;
};

export function crearDescarga({ pedidos, avisos }) {
  const $ = (selector) => document.querySelector(selector);
  let actual = new AbortController();
  let estado = 'para';
  let aceptar;

  function mostrar(cual) {
    estado = cual;
    for (const [nombre, parte] of Object.entries(PARTES)) $(parte).hidden = nombre !== cual;
    $('#campos').disabled = cual === 'armando';
    document.body.classList.toggle('armando', cual === 'armando');
    // En el celular, el aviso y el resultado toman el lugar de las opciones.
    document.body.classList.toggle('hecho', cual === 'hecho' || cual === 'revisa');
  }

  // Sin total, la barra no promete cuánto falta.
  function avance(texto, hechas, total) {
    $('#armando-texto').textContent = texto;
    const barra = $('#armando-barra');
    if (total === undefined) return barra.removeAttribute('value');
    barra.max = total;
    barra.value = hechas;
  }

  function preguntar(armado, corte) {
    const parrafos = porRevisar(armado).map(([titulo, texto]) => {
      const parrafo = copiaDe('t-aviso');
      parrafo.querySelector('strong').textContent = titulo;
      parrafo.querySelector('span').textContent = texto;
      return parrafo;
    });
    $('#revisa-avisos').replaceChildren(...parrafos);
    mostrar('revisa');
    $('[data-accion="descargar-ya"]').focus();
    return new Promise((listo) => {
      aceptar = () => {
        mostrar('armando');
        listo(true);
      };
      corte.addEventListener('abort', () => listo(false), { once: true });
    });
  }

  async function enZip(lista, base) {
    const empacado = await pedidos.empacar(lista);
    if (!empacado.ok) return empacado;
    return {
      ok: true,
      datos: empacado.bytes,
      nombre: nombreDeSalida(base, 'zip'),
      cuantos: plural(lista.length, 'archivo', 'archivos'),
    };
  }

  function enPdf({ salidas: hechos }, { salidas, base }) {
    if (hechos.length === 1) {
      const cuantos = plural(salidas[0].length, 'hoja', 'hojas');
      return { ok: true, datos: hechos[0], nombre: nombreDeSalida(base, 'pdf'), cuantos };
    }
    const lista = hechos.map((bytes, i) => ({ nombre: nombreDeSalida(base, 'pdf', i + 1, hechos.length), bytes }));
    return enZip(lista, base);
  }

  async function enImagenes(hojas, { formato, ppp, base }, corte) {
    const hechas = [];
    for (const [i, hoja] of hojas.entries()) {
      avance(`Armando las imágenes: hoja ${i + 1} de ${hojas.length}`, i, hojas.length);
      const imagen = await hojaAImagen(pedidos, hoja, { ppp, tipo: formato });
      if (corte.aborted) return CANCELADO;
      if (!imagen.ok) return { ...imagen, archivo: hoja.archivo };
      hechas.push(imagen.datos);
    }
    if (hechas.length === 1) {
      return { ok: true, datos: hechas[0], nombre: nombreDeSalida(base, formato), cuantos: '1 archivo' };
    }
    const lista = await Promise.all(
      hechas.map(async (imagen, i) => ({
        nombre: nombreDeSalida(base, formato, i + 1, hechas.length),
        bytes: new Uint8Array(await imagen.arrayBuffer()),
      })),
    );
    return enZip(lista, base);
  }

  // El número y la marca los escribe el motor en un PDF de paso, que no llega a la mesa, y de ahí
  // salen las imágenes: así salen iguales que en el PDF.
  async function deSellado(pdf, trabajo, corte) {
    const agregado = await pedidos.agregar(pdf);
    if (!agregado.ok) return agregado;
    const { clave, paginas } = agregado;
    try {
      const hojas = Array.from({ length: paginas }, (_, i) => ({ archivo: clave, pagina: i + 1, giro: 0 }));
      return await enImagenes(hojas, trabajo, corte);
    } finally {
      await pedidos.soltar(clave);
    }
  }

  async function armar(trabajo, corte) {
    const { formato, salidas, sellos } = trabajo;
    const esPdf = formato === 'pdf';
    if (!esPdf && !sellos.numerar && !sellos.marca) return enImagenes(salidas.flat(), trabajo, corte);
    const armado = await pedidos.exportar(paraExportar(esPdf ? salidas : [salidas.flat()]), sellos);
    if (corte.aborted) return CANCELADO;
    if (!armado.ok) return armado;
    // En una imagen no hay campos que llenar: ahí ese aviso no dice nada.
    const visto = { ...armado, formularios: esPdf && armado.formularios };
    const hayQuePreguntar = visto.camposSinDibujo > 0 || visto.dudas;
    if (hayQuePreguntar && !(await preguntar(visto, corte))) return CANCELADO;
    const hecho = await (esPdf ? enPdf(armado, trabajo) : deSellado(armado.salidas[0], trabajo, corte));
    return { ...hecho, formularios: visto.formularios };
  }

  // La falta de memoria llega como excepción: el panel no se puede quedar armando.
  async function intentar(trabajo, corte) {
    try {
      return await armar(trabajo, corte);
    } catch (error) {
      console.error(error);
      return { ok: false, error: 'no-se-armo' };
    }
  }

  function entregar({ datos, nombre, cuantos, formularios }) {
    descargar(datos, nombre);
    mostrar('hecho');
    const fijos = formularios ? ` ${CAMPOS_FIJOS.join(' ')}` : '';
    $('#hecho-titulo').textContent = 'Descarga lista';
    $('#hecho-texto').textContent =
      `«${nombre}» está en tus descargas. ${cuantos}, sin autor, fechas ni ubicación.${fijos}`;
    $('[data-accion="seguir"]').focus();
  }

  function reposo() {
    actual.abort();
    mostrar('para');
  }

  async function bajar(trabajo) {
    actual.abort();
    actual = new AbortController();
    const corte = actual.signal;
    mostrar('armando');
    avance(queArma(trabajo));
    $('[data-accion="cancelar-armado"]').focus();
    const hecho = await intentar(trabajo, corte);
    // El motor no se puede detener a media exportación: lo que llegue de una cancelada se tira.
    if (corte.aborted) return;
    if (hecho.ok) return entregar(hecho);
    reposo();
    avisos.fallo(hecho.error, 'exportar', trabajo.nombreDe(hecho.archivo));
  }

  return {
    bajar,
    reposo,
    aceptar: () => aceptar?.(),
    // Un aviso pendiente ya no vale si la mesa o las opciones cambiaron.
    descartarAviso() {
      if (estado === 'revisa') reposo();
    },
    // Con la descarga lista, cambiar las opciones vuelve a ofrecer bajar.
    descartarResultado() {
      if (estado !== 'armando' && estado !== 'para') reposo();
    },
  };
}
