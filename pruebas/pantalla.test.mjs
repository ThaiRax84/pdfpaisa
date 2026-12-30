// La pantalla en un Chrome de verdad, con ratón, teclado y descargas reales. Pide dist/ ya construido.
// La última prueba revisa lo que pidió y dejó el navegador en todas las anteriores.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { after, before, test } from 'node:test';
import { crc32, deflateSync } from 'node:zlib';
import { RAIZ } from '../herramientas/comun.mjs';
import { abrirChrome } from './chrome.mjs';
import { dentroDelZip, hojasDe } from './leer.mjs';
import { armarPdf, flujo, pdfDePaginas } from './telefono/pdf.mjs';

const CTRL = 2;
const TECLAS = {
  Tab: [9],
  Enter: [13, '\r'],
  ' ': [32, ' '],
  ArrowLeft: [37],
  ArrowRight: [39],
  Delete: [46],
  r: [82, 'r'],
  c: [67, 'c'],
  z: [90, 'z'],
};

const carpeta = mkdtempSync(join(tmpdir(), 'pdfpaisa-pantalla-'));
const origenes = [];
const pedidos = [];
const nombres = new Map();
let servidor;
let chrome;
let empezadas = 0;

async function servir() {
  const proceso = spawn(process.execPath, [join(RAIZ, 'herramientas', 'servir.mjs'), join(RAIZ, 'dist')], {
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const lineas = createInterface({ input: proceso.stdout });
  const [direccion] = await once(lineas, 'line');
  lineas.on('line', () => {});
  origenes.push(new URL(direccion).origin);
  return { proceso, direccion };
}

before(async () => {
  servidor = await servir();
  chrome = await abrirChrome();
  // Cada página deja sus escuchas puestas.
  chrome.eventos.setMaxListeners(0);
  // Los workers nacen detenidos para oír sus pedidos desde el primero; al service worker solo se
  // le suelta aquí.
  chrome.eventos.on('Target.attachedToTarget', ({ sessionId, targetInfo }) => {
    chrome.enviar('Network.enable', {}, sessionId);
    if (targetInfo.type !== 'worker') chrome.enviar('Runtime.runIfWaitingForDebugger', {}, sessionId);
  });
  chrome.eventos.on('Network.requestWillBeSent', ({ request }) => pedidos.push(request.url));
  chrome.eventos.on('Browser.downloadWillBegin', ({ guid, suggestedFilename }) => {
    empezadas += 1;
    nombres.set(guid, suggestedFilename);
  });
  chrome.eventos.on('Browser.downloadProgress', ({ guid, state }) => {
    if (state !== 'completed') return;
    chrome.eventos.emit('bajado', { nombre: nombres.get(guid), bytes: readFileSync(join(carpeta, guid)) });
  });
  await chrome.enviar('Browser.setDownloadBehavior', {
    behavior: 'allowAndName',
    downloadPath: carpeta,
    eventsEnabled: true,
  });
});

after(async () => {
  await chrome?.cerrar();
  servidor?.proceso.kill();
  rmSync(carpeta, { recursive: true, force: true });
});

const archivo = (nombre, bytes) => {
  const ruta = join(carpeta, nombre);
  writeFileSync(ruta, bytes);
  return ruta;
};

// Un PNG gris de ese tamaño.
function png(ancho, alto) {
  const trozo = (tipo, datos) => {
    const cuerpo = Buffer.concat([Buffer.from(tipo), datos]);
    const [largo, suma] = [Buffer.alloc(4), Buffer.alloc(4)];
    largo.writeUInt32BE(datos.length);
    suma.writeUInt32BE(crc32(cuerpo));
    return Buffer.concat([largo, cuerpo, suma]);
  };
  const cabeza = Buffer.alloc(13);
  cabeza.writeUInt32BE(ancho);
  cabeza.writeUInt32BE(alto, 4);
  cabeza[8] = 8; // ocho bits por punto, en gris
  const filas = Buffer.alloc((ancho + 1) * alto, 0x80);
  for (let fila = 0; fila < alto; fila++) filas[fila * (ancho + 1)] = 0;
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    trozo('IHDR', cabeza),
    trozo('IDAT', deflateSync(filas)),
    trozo('IEND', Buffer.alloc(0)),
  ]);
}

const hasta = (condicion) => `new Promise((listo) => {
  const mirar = () => { if (${condicion}) { observador.disconnect(); listo(true); } };
  const observador = new MutationObserver(mirar);
  observador.observe(document, { subtree: true, childList: true, characterData: true, attributes: true });
  mirar();
})`;

const CON_HOJAS = (cuantas) =>
  hasta(`document.querySelectorAll('.hoja').length === ${cuantas} && !document.querySelector('.ceja.cargando')`);

async function abrir(direccion = servidor.direccion, { alCargar } = {}) {
  const pagina = await chrome.abrirPagina({ antesDelWorker: '0' });
  await pagina.enviar('Emulation.setDeviceMetricsOverride', {
    width: 1440,
    height: 900,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await pagina.enviar('Page.bringToFront');
  if (alCargar) await pagina.enviar('Page.addScriptToEvaluateOnNewDocument', { source: alCargar });
  await pagina.navegar(direccion);
  return pagina;
}

// Por el selector de archivos, como quien los elige en la ventana del sistema.
async function elegirArchivos(pagina, rutas, cuantasHojas) {
  const { root } = await pagina.enviar('DOM.getDocument');
  const { nodeId } = await pagina.enviar('DOM.querySelector', { nodeId: root.nodeId, selector: '#selector' });
  await pagina.enviar('DOM.setFileInputFiles', { nodeId, files: rutas });
  await pagina.evaluar(CON_HOJAS(cuantasHojas));
}

// Con un nombre que el disco no admitiría, el archivo se arma dentro de la página.
const meter = (pagina, nombre, bytes) =>
  pagina.evaluar(`(() => {
    const dt = new DataTransfer();
    dt.items.add(new File([new Uint8Array([${[...bytes]}])], ${JSON.stringify(nombre)}));
    const selector = document.querySelector('#selector');
    selector.files = dt.files;
    selector.dispatchEvent(new Event('change', { bubbles: true }));
  })()`);

const cajaDe = (pagina, selector) =>
  pagina.evaluar(`(() => {
    const nodo = document.querySelector(${JSON.stringify(selector)});
    nodo.scrollIntoView({ block: 'nearest' });
    const { left, top, width, height } = nodo.getBoundingClientRect();
    return { x: left + width / 2, y: top + height / 2, left, width };
  })()`);

const raton = (pagina, type, x, y) =>
  pagina.enviar('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 });

async function clic(pagina, selector) {
  const { x, y } = await cajaDe(pagina, selector);
  await raton(pagina, 'mouseMoved', x, y);
  await raton(pagina, 'mousePressed', x, y);
  await raton(pagina, 'mouseReleased', x, y);
}

async function arrastrar(pagina, desde, a) {
  const de = await cajaDe(pagina, desde);
  const destino = await cajaDe(pagina, a);
  const x = destino.left + destino.width / 4;
  await raton(pagina, 'mousePressed', de.x, de.y);
  for (const paso of [0.25, 0.5, 0.75, 1]) {
    await raton(pagina, 'mouseMoved', de.x + (x - de.x) * paso, de.y + (destino.y - de.y) * paso);
  }
  await raton(pagina, 'mouseReleased', x, destino.y);
}

async function tecla(pagina, key, modifiers = 0) {
  const [windowsVirtualKeyCode, text] = TECLAS[key];
  const escribe = text && !modifiers;
  const comun = { key, windowsVirtualKeyCode, modifiers };
  await pagina.enviar('Input.dispatchKeyEvent', {
    ...comun,
    type: escribe ? 'keyDown' : 'rawKeyDown',
    text: escribe ? text : undefined,
  });
  await pagina.enviar('Input.dispatchKeyEvent', { ...comun, type: 'keyUp' });
}

async function bajar(accion) {
  const llega = once(chrome.eventos, 'bajado');
  await accion();
  const [bajado] = await llega;
  return bajado;
}

// Los workers vivos, lo que se les pide y cuántos exportaron a la vez. Lo que pida la acción de
// `retener` no les llega hasta `soltarRetenido`, como si el motor tardara.
const VIGILAR = `
  window.vivos = new Set();
  window.exportan = () => [...vivos].filter(({ exporta }) => exporta).length;
  window.juntos = 0;
  window.pedidos = [];
  window.Worker = class extends Worker {
    constructor(...datos) { super(...datos); vivos.add(this); }
    terminate() { vivos.delete(this); super.terminate(); }
    postMessage(pedido, transferidos) {
      const { accion, archivo } = pedido;
      this.exporta ||= accion === 'exportar';
      window.juntos = Math.max(juntos, exportan());
      const seguir = () => super.postMessage(pedido, transferidos);
      if (accion === window.retener) window.soltarRetenido = seguir;
      else seguir();
      pedidos.push({ accion, archivo });
      document.documentElement.dataset.pedido = accion;
    }
  };`;
const PIDIO = (accion) => hasta(`document.documentElement.dataset.pedido === '${accion}'`);
const MINIATURAS = (cuantas) => hasta(`document.querySelectorAll('.hoja image').length === ${cuantas}`);
const TERMINA = hasta(`!document.querySelector('#revisa').hidden || !document.querySelector('#hecho').hidden`);

// Un PDF de una hoja con un campo de texto que dice «hola»; `dibujo` es cómo se ve.
const conCampo = (dibujo) =>
  armarPdf([
    '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 90 90] /Contents 4 0 R /Annots [5 0 R] >>',
    flujo('0 0 9 9 re f'),
    `<< /Type /Annot /Subtype /Widget /FT /Tx /T (campo) /V (hola) /Rect [10 10 80 80] ${dibujo ? '/AP << /N 6 0 R >>' : ''} >>`,
    ...(dibujo ? [flujo(dibujo, '/Type /XObject /Subtype /Form /BBox [0 0 70 70]')] : []),
  ]);

const hoja = (n) => `.hoja:nth-child(${n}) .papel`;
const HOJAS = `[...document.querySelectorAll('.hoja')].map((h) => h.getAttribute('aria-label'))`;

// Dos PDF y una imagen; se quita una hoja, se gira otra y la imagen pasa al principio.
async function casoUno(pagina) {
  await elegirArchivos(
    pagina,
    [
      archivo('Uno.pdf', pdfDePaginas([[300, 400], [310, 400], [320, 400]])),
      archivo('Dos.pdf', pdfDePaginas([[330, 400], [340, 400]])),
      archivo('Foto.png', png(120, 80)),
    ],
    6,
  );
  await clic(pagina, hoja(2));
  await clic(pagina, '[data-accion="quitar"]');
  await pagina.evaluar(CON_HOJAS(5));
  await clic(pagina, hoja(3));
  await clic(pagina, '[data-accion="girar-der"]');
  await clic(pagina, '[data-accion="ninguna"]');
  await arrastrar(pagina, hoja(5), hoja(1));
  const quedan = await pagina.evaluar(HOJAS);
  assert.deepEqual(quedan.map((nombre) => nombre.replace(/^Hoja \d de 5, /, '')), [
    'archivo C, hoja 1',
    'archivo A, hoja 1',
    'archivo A, hoja 3',
    'archivo B, hoja 1, girada a la derecha',
    'archivo B, hoja 2',
  ]);
  const { nombre, bytes } = await bajar(() => clic(pagina, '#descargar'));
  assert.equal(nombre, 'PDF unido.pdf');
  const [foto, ...paginas] = hojasDe(bytes);
  assert.equal(foto.ancho / foto.alto, 1.5);
  assert.deepEqual(
    paginas.map(({ ancho, giro }) => [ancho, giro]),
    [[300, 0], [320, 0], [330, 90], [340, 0]],
  );
}

test('1. dos PDF y una imagen: quitar, girar, mover y bajar salen como quedaron', async () => {
  const pagina = await abrir();
  await casoUno(pagina);
  assert.deepEqual(pagina.errores, []);
});

test('2. cortar en dos lugares baja un ZIP con tres PDF', async () => {
  const pagina = await abrir();
  const medidas = [300, 310, 320, 330, 340].map((ancho) => [ancho, 400]);
  await elegirArchivos(pagina, [archivo('Cinco.pdf', pdfDePaginas(medidas))], 5);
  await clic(pagina, '.hoja:nth-child(2) .tijera');
  await clic(pagina, '.hoja:nth-child(4) .tijera');
  assert.equal(await pagina.evaluar(`document.querySelector('#rangos').value`), '1-2, 3-4, 5');
  const { nombre, bytes } = await bajar(() => clic(pagina, '#descargar'));
  assert.equal(nombre, 'Cinco.zip');
  const dentro = dentroDelZip(bytes);
  assert.equal(dentro.length, 3);
  assert.deepEqual(
    dentro.map(([, pdf]) => hojasDe(Buffer.from(pdf)).map(({ ancho }) => ancho)),
    [[300, 310], [320, 330], [340]],
  );
});

test('3. un campo sin dibujo no baja solo: avisa y baja al aceptar', async () => {
  const pagina = await abrir();
  const formulario = armarPdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents 4 0 R /Annots [<< /Subtype /Widget /FT /Tx /V (hola) /Rect [1 1 8 8] >>] >>',
    flujo('0 0 9 9 re f'),
  ]);
  await elegirArchivos(pagina, [archivo('Solicitud.pdf', formulario)], 1);
  const antes = empezadas;
  await clic(pagina, '#descargar');
  await pagina.evaluar(hasta(`!document.querySelector('#revisa').hidden`));
  const aviso = await pagina.evaluar(`document.querySelector('#revisa').innerText`);
  assert.match(aviso, /Revisa tu formulario\.\s*Hay 1 campo/);
  assert.equal(empezadas, antes);
  const { nombre, bytes } = await bajar(() => clic(pagina, '[data-accion="descargar-ya"]'));
  assert.equal(nombre, 'Solicitud.pdf');
  assert.equal(hojasDe(bytes).length, 1);
});

test('4. un nombre de archivo con etiquetas sale como texto y no crea nada', async () => {
  const pagina = await abrir();
  const nombre = '<img src=x onerror="window.colado=1">';
  await meter(pagina, `${nombre}.pdf`, pdfDePaginas([[300, 400]]));
  await pagina.evaluar(CON_HOJAS(1));
  await meter(pagina, `${nombre}.roto`, Buffer.from('%PDF-roto'));
  await pagina.evaluar(hasta(`document.querySelector('.nota.mal')`));
  await clic(pagina, '[data-accion="elegir-doc"]');
  await clic(pagina, '[data-accion="ver"]');
  const visto = await pagina.evaluar(`({
    ceja: document.querySelector('.ceja .rotulo').textContent,
    nota: document.querySelector('.nota h2').textContent,
    visor: document.querySelector('#ver-titulo').textContent,
    imagenes: document.querySelectorAll('img').length,
    colado: window.colado ?? null,
  })`);
  assert.equal(visto.ceja, nombre);
  assert.ok(visto.nota.includes(`${nombre}.roto`), visto.nota);
  assert.ok(visto.visor.includes(`${nombre}.pdf`), visto.visor);
  assert.deepEqual([visto.imagenes, visto.colado], [0, null]);
});

test('5. vaciar pregunta, no deja hojas y el motor suelta los archivos', async () => {
  const pagina = await abrir(servidor.direccion, { alCargar: VIGILAR });
  await elegirArchivos(pagina, [archivo('Tres.pdf', pdfDePaginas([[300, 400], [310, 400], [320, 400]]))], 3);
  await pagina.evaluar(hasta(`document.querySelectorAll('.hoja image').length === 3`));
  await clic(pagina, '[data-accion="vaciar"]');
  await clic(pagina, '#d-vaciar [data-cierra]');
  assert.equal(await pagina.evaluar(`document.querySelectorAll('.hoja').length`), 3);
  assert.equal(await pagina.evaluar('window.vivos.size'), 1);
  await clic(pagina, '[data-accion="vaciar"]');
  await clic(pagina, '[data-accion="vaciar-ya"]');
  const quedo = await pagina.evaluar(`({
    hojas: document.querySelectorAll('.hoja').length,
    cejas: document.querySelectorAll('.ceja').length,
    vacia: document.body.classList.contains('sin-hojas'),
    workers: window.vivos.size,
  })`);
  assert.deepEqual(quedo, { hojas: 0, cejas: 0, vacia: true, workers: 0 });
});

test('6. solo con el teclado: elegir, mover, girar, cortar, quitar y deshacer', async () => {
  const pagina = await abrir();
  const medidas = [300, 310, 320, 330].map((ancho) => [ancho, 400]);
  await elegirArchivos(pagina, [archivo('Cuatro.pdf', pdfDePaginas(medidas))], 4);
  for (let i = 0; i < 40 && !(await pagina.evaluar(`document.activeElement.matches('.hoja')`)); i++) {
    await tecla(pagina, 'Tab');
  }
  const mesa = () =>
    pagina.evaluar(`[...document.querySelectorAll('.hoja')].map((h) => [
      Number(h.querySelector('.origen').textContent.split('hoja ')[1]),
      h.getAttribute('aria-selected') === 'true' ? 'elegida' : '',
      h.getAttribute('aria-label').includes('girada') ? 'girada' : '',
      h === document.activeElement ? 'foco' : '',
    ].filter(Boolean).join(' '))`);
  const quedaron = async (esperada) => assert.deepEqual(await mesa(), esperada);

  await tecla(pagina, ' ');
  await quedaron(['1 elegida foco', '2', '3', '4']);
  await tecla(pagina, ' ');
  await tecla(pagina, 'ArrowRight');
  await tecla(pagina, 'r');
  await quedaron(['1', '2 elegida girada foco', '3', '4']);
  await tecla(pagina, 'ArrowRight', CTRL);
  await quedaron(['1', '3', '2 elegida girada foco', '4']);
  await tecla(pagina, 'c');
  assert.equal(await pagina.evaluar(`document.querySelector('#rangos').value`), '1-3, 4');
  await tecla(pagina, 'Delete');
  await quedaron(['1', '3', '4 foco']);
  await tecla(pagina, 'z', CTRL);
  await quedaron(['1', '3', '2 girada', '4 foco']);
  assert.deepEqual(pagina.errores, []);
});

test('en el celular, la hoja con el foco no queda debajo de las barras', async () => {
  const pagina = await abrir();
  await pagina.enviar('Emulation.setDeviceMetricsOverride', {
    width: 390,
    height: 844,
    deviceScaleFactor: 1,
    mobile: false,
  });
  const medidas = Array.from({ length: 12 }, () => [612, 792]);
  await elegirArchivos(pagina, [archivo('Doce.pdf', pdfDePaginas(medidas))], 12);
  for (let i = 0; i < 40 && !(await pagina.evaluar(`document.activeElement.matches('.hoja')`)); i++) {
    await tecla(pagina, 'Tab');
  }
  const libre = () =>
    pagina.evaluar(`(() => {
      const caja = (selector) => document.querySelector(selector).getBoundingClientRect();
      const { top, bottom } = document.activeElement.getBoundingClientRect();
      return top >= caja('.cabecera').bottom && bottom <= caja('.herramientas').top;
    })()`);
  for (const flecha of [...Array(11).fill('ArrowRight'), ...Array(11).fill('ArrowLeft')]) {
    await tecla(pagina, flecha);
    assert.ok(await libre(), await pagina.evaluar(`document.activeElement.getAttribute('aria-label')`));
  }
});

test('7. sin servidor la página abre y hace el caso 1', async () => {
  const aparte = await servir();
  try {
    const pagina = await abrir(aparte.direccion);
    await pagina.evaluar(hasta(`document.querySelector('#sin-red').textContent === 'Ya puedes desconectarte'`));
    const salida = once(aparte.proceso, 'exit');
    aparte.proceso.kill();
    await salida;
    await assert.rejects(fetch(aparte.direccion));
    await pagina.recargar();
    await casoUno(pagina);
    assert.deepEqual(pagina.errores, []);
  } finally {
    aparte.proceso.kill();
  }
});

test('9. con 2,000 hojas, elegir y girar responden en menos de 100 ms', async (t) => {
  const pagina = await abrir();
  const medidas = Array.from({ length: 2000 }, () => [612, 792]);
  await elegirArchivos(pagina, [archivo('Muchas.pdf', pdfDePaginas(medidas))], 2000);
  await pagina.evaluar(hasta(`document.querySelector('.hoja:nth-child(5) image')`));
  // Del clic a que el cuadro siguiente queda pintado.
  const medir = (selector) =>
    pagina.evaluar(`new Promise((listo) => {
      const nodo = document.querySelector(${JSON.stringify(selector)});
      const antes = performance.now();
      nodo.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      requestAnimationFrame(() => setTimeout(() => listo(performance.now() - antes)));
    })`);
  const [elegir, girar] = [[], []];
  for (const n of [1, 2, 3, 4, 5]) {
    elegir.push(await medir(hoja(n)));
    girar.push(await medir('[data-accion="girar-der"]'));
  }
  const resumen = (tiempos) => tiempos.map((ms) => Math.round(ms)).join(', ');
  t.diagnostic(`elegir: ${resumen(elegir)} ms`);
  t.diagnostic(`girar: ${resumen(girar)} ms`);
  assert.ok(Math.max(...elegir, ...girar) < 100, `elegir ${resumen(elegir)}; girar ${resumen(girar)}`);
  const miniaturas = await pagina.evaluar(`document.querySelectorAll('.hoja image').length`);
  assert.ok(miniaturas <= 120, `${miniaturas} miniaturas`);
});

test('10. cancelar termina el worker de esa descarga y la siguiente sale bien', async () => {
  const pagina = await abrir(servidor.direccion, { alCargar: VIGILAR });
  await elegirArchivos(pagina, [archivo('Lento.pdf', pdfDePaginas([[300, 400], [310, 400]]))], 2);
  await pagina.evaluar(MINIATURAS(2));
  const antes = empezadas;

  await pagina.evaluar(`window.retener = 'exportar'`);
  await clic(pagina, '#descargar');
  await pagina.evaluar(PIDIO('exportar'));
  assert.equal(await pagina.evaluar('exportan()'), 1);
  await clic(pagina, '[data-accion="cancelar-armado"]');
  assert.equal(await pagina.evaluar('exportan()'), 0);
  await pagina.evaluar(`window.retener = ''`);
  const { bytes } = await bajar(() => clic(pagina, '#descargar'));
  assert.deepEqual(hojasDe(bytes).map(({ ancho }) => ancho), [300, 310]);
  assert.equal(empezadas, antes + 1);
  assert.equal(await pagina.evaluar('juntos'), 1);

  // Al sacar imágenes se corta entre hoja y hoja, y se suelta el PDF de paso.
  await clic(pagina, '[data-accion="seguir"]');
  await clic(pagina, '.opcion:has([value="png"])');
  await pagina.evaluar(`pedidos.length = 0; window.retener = 'dibujar'`);
  await clic(pagina, '#descargar');
  await pagina.evaluar(PIDIO('dibujar'));
  await clic(pagina, '[data-accion="cancelar-armado"]');
  await pagina.evaluar('soltarRetenido()');
  await pagina.evaluar(PIDIO('cerrar'));
  const pedido = await pagina.evaluar('pedidos.map(({ accion }) => accion)');
  assert.deepEqual(pedido, ['exportar', 'abrir', 'medir', 'dibujar', 'cerrar']);
  assert.equal(empezadas, antes + 1);

  // Lo mismo al cancelar una imagen que se está abriendo: volverla PDF también es exportar.
  await pagina.evaluar(`window.retener = 'exportar'`);
  await meter(pagina, 'Foto.png', png(120, 80));
  await pagina.evaluar(PIDIO('exportar'));
  await clic(pagina, '.ceja.cargando .fuera');
  assert.equal(await pagina.evaluar('exportan()'), 0);
  assert.equal(await pagina.evaluar(`document.querySelectorAll('.ceja').length`), 1);
});

test('11. los cortes siguen a sus hojas al quitar, deshacer y agregar', async () => {
  const pagina = await abrir();
  const medidas = [300, 310, 320, 330, 340, 350].map((ancho) => [ancho, 400]);
  await elegirArchivos(pagina, [archivo('Seis.pdf', pdfDePaginas(medidas))], 6);
  const cortes = () => pagina.evaluar(`document.querySelector('#rangos').value`);
  const anchos = async () => {
    const { bytes } = await bajar(() => clic(pagina, '#descargar'));
    return dentroDelZip(bytes).map(([, pdf]) => hojasDe(Buffer.from(pdf)).map(({ ancho }) => ancho));
  };
  await clic(pagina, '.hoja:nth-child(2) .tijera');
  await clic(pagina, '.hoja:nth-child(4) .tijera');
  await clic(pagina, hoja(3));
  await clic(pagina, '[data-accion="quitar"]');
  await pagina.evaluar(CON_HOJAS(5));
  assert.equal(await cortes(), '1-2, 3, 4-5');
  assert.deepEqual(await anchos(), [[300, 310], [330], [340, 350]]);

  await clic(pagina, '[data-accion="deshacer"]');
  await pagina.evaluar(CON_HOJAS(6));
  assert.equal(await cortes(), '1-2, 3-4, 5-6');
  await clic(pagina, '[data-accion="rehacer"]');
  await pagina.evaluar(CON_HOJAS(5));
  assert.equal(await cortes(), '1-2, 3, 4-5');

  // Con el cursor en los rangos, el campo también dice los que quedaron.
  await clic(pagina, '#rangos');
  await elegirArchivos(pagina, [archivo('Otro.pdf', pdfDePaginas([[360, 400]]))], 6);
  assert.equal(await cortes(), '1-2, 3, 4-6');
  await clic(pagina, '[data-accion="seguir"]');
  assert.deepEqual(await anchos(), [[300, 310], [330], [340, 350, 360]]);
});

test('12. un PNG de un campo sin dibujo pregunta antes de bajar', async () => {
  const pagina = await abrir(servidor.direccion, { alCargar: VIGILAR });
  await elegirArchivos(pagina, [archivo('Vacío.pdf', conCampo())], 1);
  await pagina.evaluar(MINIATURAS(1));
  await clic(pagina, '.opcion:has([value="png"])');
  const antes = empezadas;
  await clic(pagina, '#descargar');
  await pagina.evaluar(TERMINA);
  const aviso = await pagina.evaluar(`document.querySelector('#revisa-avisos').innerText`);
  assert.match(aviso, /Revisa tu formulario\.\s*Hay 1 campo/);
  assert.doesNotMatch(aviso, /ya no se podrá llenar/);
  assert.equal(empezadas, antes);
  await pagina.evaluar(`window.retener = 'dibujar'`);
  await clic(pagina, '[data-accion="descargar-ya"]');
  await pagina.evaluar(PIDIO('dibujar'));
  assert.equal(await pagina.evaluar('document.activeElement.dataset.accion'), 'cancelar-armado');
  const { nombre } = await bajar(() => pagina.evaluar('soltarRetenido()'));
  assert.equal(nombre, 'Vacío.png');
});

test('13. un formulario pregunta antes de bajar en PDF, no en PNG', async () => {
  const pagina = await abrir();
  await elegirArchivos(pagina, [archivo('Solicitud.pdf', conCampo('BT (hola) Tj ET'))], 1);
  const antes = empezadas;
  await clic(pagina, '#descargar');
  await pagina.evaluar(TERMINA);
  const aviso = await pagina.evaluar(`document.querySelector('#revisa-avisos').innerText`);
  assert.match(
    aviso,
    /^El formulario ya no se podrá llenar\.\s*Se ve igual, pero sus campos quedan fijos\. Si te falta llenarlo, hazlo antes en el archivo original\.$/,
  );
  assert.equal(empezadas, antes);
  await bajar(() => clic(pagina, '[data-accion="descargar-ya"]'));
  const listo = await pagina.evaluar(`document.querySelector('#hecho').innerText`);
  assert.doesNotMatch(listo, /formulario/);

  await clic(pagina, '[data-accion="seguir"]');
  await clic(pagina, '.opcion:has([value="png"])');
  const { nombre } = await bajar(() => clic(pagina, '#descargar'));
  assert.equal(nombre, 'Solicitud.png');
});

test('8. nada se pidió a otro sitio y no quedan cookies ni almacenamiento', async () => {
  const pagina = await abrir();
  const ajenos = pedidos.filter(
    (url) => !/^(blob|data):/.test(url) && !origenes.includes(new URL(url).origin),
  );
  assert.ok(pedidos.length > 0);
  assert.deepEqual(ajenos, []);
  const { cookies } = await chrome.enviar('Storage.getCookies');
  assert.deepEqual(cookies, []);
  const guardado = await pagina.evaluar(`(async () => ({
    cookie: document.cookie,
    local: localStorage.length,
    sesion: sessionStorage.length,
    bases: (await indexedDB.databases()).length,
  }))()`);
  assert.deepEqual(guardado, { cookie: '', local: 0, sesion: 0, bases: 0 });
});
