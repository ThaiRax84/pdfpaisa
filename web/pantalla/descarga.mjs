// Lo que se baja: armar el PDF o las imágenes, avisar antes de entregarlo y decir en qué va.
import { paraExportar } from '../mesa/documento.mjs';
import { descargar, hojaAImagen, nombreDeSalida, soltarDescargas } from '../mesa/salida.mjs';
import { copiaDe, plural } from './avisos.mjs';

const PARTES = { para: '#listo-para', armando: '#caja-armando', revisa: '#revisa', hecho: '#hecho' };
const CANCELADO = { ok: false, error: 'cancelado' };

// Lo que la persona tiene que saber antes de bajar lo que se armó.
function porRevisar({ camposSinDibujo, dudas, formularios }, esPdf) {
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
  // En una imagen no hay campos que llenar: ahí este aviso no dice nada.
  if (formularios && esPdf) {
    lista.push([
      'El formulario ya no se podrá llenar.',
      'Se ve igual, pero sus campos quedan fijos. Si te falta llenarlo, hazlo antes en el archivo original.',
    ]);
  }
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
    for (const boton of document.querySelectorAll('[data-opcion]')) boton.disabled = cual === 'armando';
    document.body.classList.toggle('armando', cual === 'armando');
    // En el celular, el aviso y el resultado toman el lugar de las opciones.
    document.body.classList.toggle('hecho', cual === 'hecho' || cual === 'revisa');
  }

  // El botón que se acaba de usar se esconde: el foco pasa a «Cancelar».
  function mostrarArmando() {
    mostrar('armando');
    $('[data-accion="cancelar-armado"]').focus();
  }

  // Sin total, la barra no promete cuánto falta.
  function avance(texto, hechas, total) {
    $('#armando-texto').textContent = texto;
    const barra = $('#armando-barra');
    if (total === undefined) return barra.removeAttribute('value');
    barra.max = total;
    barra.value = hechas;
  }

  function preguntar(lista, corte) {
    const parrafos = lista.map(([titulo, texto]) => {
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
        mostrarArmando();
        listo(true);
      };
      corte.addEventListener('abort', () => listo(false), { once: true });
    });
  }

  async function enZip(lista, base, corte) {
    const empacado = await pedidos.empacar(lista, { signal: corte });
    if (!empacado.ok) return empacado;
    return {
      ok: true,
      datos: empacado.bytes,
      nombre: nombreDeSalida(base, 'zip'),
      cuantos: plural(lista.length, 'archivo', 'archivos'),
    };
  }

  function enPdf({ salidas: hechos }, { salidas, base }, corte) {
    if (hechos.length === 1) {
      const cuantos = plural(salidas[0].length, 'hoja', 'hojas');
      return { ok: true, datos: hechos[0], nombre: nombreDeSalida(base, 'pdf'), cuantos };
    }
    const lista = hechos.map((bytes, i) => ({ nombre: nombreDeSalida(base, 'pdf', i + 1, hechos.length), bytes }));
    return enZip(lista, base, corte);
  }

  // `clave` es la del PDF ya armado: lleva las hojas en su orden y con su giro puesto.
  async function imagenesDe(clave, { salidas, formato, ppp, base }, corte) {
    const hojas = salidas.flat();
    const hechas = [];
    for (const [i, { archivo }] of hojas.entries()) {
      if (corte.aborted) return CANCELADO;
      avance(`Armando las imágenes: hoja ${i + 1} de ${hojas.length}`, i, hojas.length);
      const hoja = { archivo: clave, pagina: i + 1, giro: 0 };
      const imagen = await hojaAImagen(pedidos, hoja, { ppp, tipo: formato, signal: corte });
      if (!imagen.ok) return { ...imagen, archivo };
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
    return enZip(lista, base, corte);
  }

  // El PDF armado es de paso, no llega a la mesa: de ahí salen las imágenes para que se vean igual
  // que en el PDF y con sus mismos avisos.
  async function enImagenes({ salidas: [pdf] }, trabajo, corte) {
    const agregado = await pedidos.agregar(pdf, { signal: corte });
    if (!agregado.ok) return agregado;
    try {
      return await imagenesDe(agregado.clave, trabajo, corte);
    } finally {
      await pedidos.soltar(agregado.clave);
    }
  }

  async function armar(trabajo, corte) {
    const { formato, salidas, sellos } = trabajo;
    const esPdf = formato === 'pdf';
    const pedido = paraExportar(esPdf ? salidas : [salidas.flat()]);
    const armado = await pedidos.exportar(pedido, sellos, { signal: corte });
    if (!armado.ok) return armado;
    const lista = porRevisar(armado, esPdf);
    if (lista.length && !(await preguntar(lista, corte))) return CANCELADO;
    return (esPdf ? enPdf : enImagenes)(armado, trabajo, corte);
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

  function entregar({ datos, nombre, cuantos }) {
    descargar(datos, nombre);
    mostrar('hecho');
    $('#hecho-titulo').textContent = 'Descarga lista';
    $('#hecho-texto').textContent = `«${nombre}», ${cuantos}`;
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
    mostrarArmando();
    avance(queArma(trabajo));
    const hecho = await intentar(trabajo, corte);
    if (corte.aborted) return;
    if (hecho.ok) return entregar(hecho);
    reposo();
    avisos.fallo(hecho.error, 'exportar', trabajo.nombreDe(hecho.archivo));
  }

  return {
    bajar,
    reposo,
    // Lo ya entregado también salió de los archivos, y sus textos llevan el nombre.
    vaciar() {
      reposo();
      soltarDescargas();
      for (const texto of ['#hecho-texto', '#armando-texto', '#revisa-avisos']) $(texto).replaceChildren();
    },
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
