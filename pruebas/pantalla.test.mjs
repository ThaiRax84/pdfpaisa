// La pantalla en un Chrome de verdad, con ratón, teclado y descargas reales. Pide dist/ ya construido.
// La última prueba revisa lo que pidió y dejó el navegador en todas las anteriores.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { after, before, test } from 'node:test';
import { crc32, deflateSync } from 'node:zlib';
import { RAIZ } from '../herramientas/comun.mjs';
import { abrirChrome, siSigueAbierto } from './chrome.mjs';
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
    siSigueAbierto(chrome.enviar('Network.enable', {}, sessionId));
    if (targetInfo.type === 'worker') return;
    siSigueAbierto(chrome.enviar('Runtime.runIfWaitingForDebugger', {}, sessionId));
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
    'hoja 1 de Foto.png',
    'hoja 1 de Uno.pdf',
    'hoja 3 de Uno.pdf',
    'hoja 1 de Dos.pdf, girada a la derecha',
    'hoja 2 de Dos.pdf',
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
    imagenes: document.querySelectorAll('img:not(.logo)').length,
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
  await medidaDe(pagina, 390, 844);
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
  for (const [ancho, alto] of [[390, 844], [195, 422]]) {
    await medidaDe(pagina, ancho, alto);
    for (const flecha of [...Array(11).fill('ArrowRight'), ...Array(11).fill('ArrowLeft')]) {
      await tecla(pagina, flecha);
      const cual = await pagina.evaluar(`document.activeElement.getAttribute('aria-label')`);
      assert.ok(await libre(), `${ancho}: ${cual}`);
    }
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

// Escribe en un campo como quien lo borra y teclea.
async function escribir(pagina, selector, texto) {
  await pagina.evaluar(`(() => {
    const campo = document.querySelector(${JSON.stringify(selector)});
    campo.focus();
    campo.select();
  })()`);
  await tecla(pagina, 'Delete');
  for (const letra of texto) await pagina.enviar('Input.insertText', { text: letra });
}

// Lo que un campo dice de sí mismo y si su botón se puede usar.
const estadoDe = (pagina, id, boton = '#descargar') =>
  pagina.evaluar(`(() => {
    const campo = document.getElementById('${id}');
    const error = document.getElementById('error-${id}');
    return {
      mal: campo.getAttribute('aria-invalid') === 'true',
      error: error?.checkVisibility() ? error.textContent : '',
      ligado: Boolean(campo.getAttribute('aria-describedby')?.split(' ').includes(error?.id)),
      apagado: document.querySelector('${boton}').disabled,
    };
  })()`);
const BIEN = { mal: false, error: '', ligado: true, apagado: false };
const mal = (error) => ({ mal: true, error, ligado: true, apagado: true });

const SELLOS = `[...document.querySelectorAll('.hoja .s')].map((sellos) => sellos.textContent)`;
const medidaDe = (pagina, ancho, alto, densidad = 1) =>
  pagina.enviar('Emulation.setDeviceMetricsOverride', {
    width: ancho,
    height: alto,
    deviceScaleFactor: densidad,
    mobile: false,
  });

test('14. un número mal escrito se dice y no se cambia; el que no se usa no estorba', async () => {
  const pagina = await abrir();
  await elegirArchivos(pagina, [archivo('Tres.pdf', pdfDePaginas([[300, 400], [310, 400], [320, 400]]))], 3);
  await pagina.evaluar(MINIATURAS(3));
  await clic(pagina, '#con-numero');
  assert.deepEqual(await pagina.evaluar(SELLOS), ['1', '2', '3']);

  const deInicio = mal('Escribe un número entero del 0 al 99999.');
  for (const escrito of ['-5', '2.5', '100000', '1e3', '']) {
    await escribir(pagina, '#num-inicio', escrito);
    assert.deepEqual(await estadoDe(pagina, 'num-inicio'), deInicio, escrito);
    assert.deepEqual(await pagina.evaluar(SELLOS), ['', '', ''], escrito);
    assert.equal(await pagina.evaluar(`document.querySelector('#cerca .s').textContent`), '', escrito);
  }
  await escribir(pagina, '#num-inicio', '0');
  assert.deepEqual(await estadoDe(pagina, 'num-inicio'), BIEN);
  assert.deepEqual(await pagina.evaluar(SELLOS), ['0', '1', '2']);
  await escribir(pagina, '#num-tam', '37');
  assert.deepEqual(await estadoDe(pagina, 'num-tam'), mal('Escribe un número entero del 6 al 36.'));
  assert.deepEqual(await pagina.evaluar(SELLOS), ['', '', '']);

  // Apagado el número, sus dos campos mal escritos ya no cuentan.
  await escribir(pagina, '#num-inicio', '-5');
  await clic(pagina, '#con-numero');
  assert.deepEqual(await estadoDe(pagina, 'num-inicio'), BIEN);
  const entero = await bajar(() => clic(pagina, '#descargar'));
  assert.equal(hojasDe(entero.bytes).length, 3);

  await escribir(pagina, '#cada', '0');
  assert.deepEqual(await estadoDe(pagina, 'cada'), mal('Escribe un número entero del 1 al 999.'));
  await escribir(pagina, '#cada', '2.5');
  assert.deepEqual(await estadoDe(pagina, 'cada'), mal('Escribe un número entero del 1 al 999.'));
  await clic(pagina, '.renglon:has([value="todo"])');
  assert.deepEqual(await estadoDe(pagina, 'cada'), BIEN);
  const todo = await bajar(() => clic(pagina, '#descargar'));
  assert.equal(todo.nombre, 'Tres.pdf');
  await escribir(pagina, '#cada', '2');
  const partido = await bajar(() => clic(pagina, '#descargar'));
  assert.equal(dentroDelZip(partido.bytes).length, 2);
});

test('15. «Mover a» no acepta un lugar que no existe', async () => {
  const pagina = await abrir();
  await elegirArchivos(pagina, [archivo('Tres.pdf', pdfDePaginas([[300, 400], [310, 400], [320, 400]]))], 3);
  await clic(pagina, hoja(1));
  await clic(pagina, '[data-accion="mover"]');
  const boton = '#f-mover [type="submit"]';
  for (const escrito of ['9', '0', '1.5', '']) {
    await escribir(pagina, '#mover-a', escrito);
    assert.deepEqual(
      await estadoDe(pagina, 'mover-a', boton),
      mal('Escribe un número entero del 1 al 3.'),
      escrito,
    );
    await tecla(pagina, 'Enter');
    assert.equal(await pagina.evaluar(`document.querySelector('#d-mover').open`), true);
  }
  // Al volver a abrirlo no queda el error de antes.
  await clic(pagina, '#d-mover [data-cierra]');
  await clic(pagina, '[data-accion="mover"]');
  assert.deepEqual(await estadoDe(pagina, 'mover-a', boton), BIEN);
  await escribir(pagina, '#mover-a', '3');
  await tecla(pagina, 'Enter');
  const orden = await pagina.evaluar(`[...document.querySelectorAll('.origen')].map((o) => o.textContent)`);
  assert.deepEqual(orden, ['A, hoja 2', 'A, hoja 3', 'A, hoja 1']);
});

// Lo que un lector de pantalla diría: los cambios de texto en una región viva.
const ESCUCHAR = `
  window.dicho = [];
  new MutationObserver((cambios) => {
    const vivas = new Set(cambios.map(({ target }) => (target.closest ?? (() => null)).call(target, '[aria-live], [role="status"], [role="alert"]')));
    for (const viva of vivas) {
      if (viva && viva.ariaLive !== 'off' && viva.textContent) dicho.push(viva.textContent);
    }
  }).observe(document, { subtree: true, childList: true });`;

test('16. el error se dice una vez en voz alta, no con cada tecla', async () => {
  const pagina = await abrir(servidor.direccion, { alCargar: ESCUCHAR });
  await elegirArchivos(pagina, [archivo('Una.pdf', pdfDePaginas([[300, 400]]))], 1);
  await clic(pagina, '#con-numero');
  await clic(pagina, '#marcar');
  await pagina.evaluar(`dicho.length = 0`);
  await escribir(pagina, '#num-inicio', '-523');
  assert.deepEqual(await pagina.evaluar(`dicho`), ['Escribe un número entero del 0 al 99999.']);
  await escribir(pagina, '#num-inicio', '7');
  await pagina.evaluar(`dicho.length = 0`);
  await escribir(pagina, '#marca-texto', 'x'.repeat(64));
  assert.deepEqual(await pagina.evaluar(`dicho`), [
    'Escribe el texto de la marca de agua.',
    'La marca de agua lleva hasta 60 letras y tiene 61.',
  ]);
  assert.equal(
    (await estadoDe(pagina, 'marca-texto')).error,
    'La marca de agua lleva hasta 60 letras y tiene 64.',
  );
});

test('17. la marca de agua dice qué letra no admite, cuántas sobran y si está vacía', async () => {
  const pagina = await abrir();
  await elegirArchivos(pagina, [archivo('Una.pdf', pdfDePaginas([[300, 400]]))], 1);
  await pagina.evaluar(MINIATURAS(1));
  await clic(pagina, '#marcar');
  const pegar = async (texto) => {
    await escribir(pagina, '#marca-texto', '');
    await pagina.enviar('Input.insertText', { text: texto });
  };
  const casos = [
    ['COPIA 🙂', 'La marca de agua no admite «🙂». Quítalo para descargar.'],
    ['Łódź', 'La marca de agua no admite «Ł». Quítalo para descargar.'],
    ['equis x\u0301', 'La marca de agua no admite «x\u0301». Quítalo para descargar.'],
    ['COPIA\u200b', 'La marca de agua trae un signo que no se ve. Bórrala y escríbela otra vez para descargar.'],
    ['x'.repeat(500), 'La marca de agua lleva hasta 60 letras y tiene 500.'],
    ['', 'Escribe el texto de la marca de agua.'],
    ['   ', 'Escribe el texto de la marca de agua.'],
  ];
  for (const [texto, error] of casos) {
    await pegar(texto);
    assert.deepEqual(await estadoDe(pagina, 'marca-texto'), mal(error));
    assert.equal(await pagina.evaluar(`document.querySelector('#marca-texto').value`), texto);
    assert.deepEqual(await pagina.evaluar(SELLOS), ['']);
  }
  // Apagada no cuenta, y con un acento suelto que sí se junta con su letra vale.
  await clic(pagina, '#marcar');
  assert.deepEqual(await estadoDe(pagina, 'marca-texto'), BIEN);
  await clic(pagina, '#marcar');
  await pegar('Revisio\u0301n «ñ» 5 €');
  assert.deepEqual(await estadoDe(pagina, 'marca-texto'), BIEN);
  assert.deepEqual(await pagina.evaluar(SELLOS), ['Revisión «ñ» 5 €']);
  const { bytes } = await bajar(() => clic(pagina, '#descargar'));
  assert.equal(hojasDe(bytes).length, 1);
});

// Letra por letra contra el motor de verdad. El uno de antes evita que un acento suelto se junte con
// otra letra; el motor recibe el texto como se lo manda `marcar` en motor.mjs.
test('18. la página y el motor admiten las mismas letras en la marca', async () => {
  const pagina = await abrir();
  const [enLaPagina, enElMotor] = await pagina.evaluar(`(async () => {
    const { errorDeMarca } = await import('./pantalla/campos.mjs');
    const motor = (await WebAssembly.instantiate((await import('./armar.mjs')).default)).instance.exports;
    const meter = (bytes) => {
      const puntero = motor.reservar(bytes.length) >>> 0;
      new Uint8Array(motor.memory.buffer, puntero, bytes.length).set(bytes);
      return puntero;
    };
    const pdf = new Uint8Array([${pdfDePaginas([[9, 9]])}]);
    motor.con_hojas(meter(Uint8Array.of(3, 0, 0, 0, 0, 0, 0, 0)), 8);
    motor.agregar_pdf(meter(pdf), pdf.length);
    // Siempre queda una salida después: el motor suelta el PDF al hacer la última que lo usa.
    const otraSalida = () => { motor.nueva_salida(1, 1); motor.pagina(0, 1, 0); };
    otraSalida();
    otraSalida();
    const loAdmite = (texto) => {
      const bytes = new TextEncoder().encode(texto.normalize('NFC'));
      motor.marcar(meter(bytes), bytes.length, 48, 0.5);
      const largo = motor.exportar();
      if (largo > 0) otraSalida();
      else if (largo !== -6) throw new Error('el motor contestó ' + largo);
      return largo > 0;
    };
    const letras = [...Array.from({ length: 0x10000 }, (_, i) => i), 0x1f642];
    const admitidas = (admite) => letras.filter((letra) => admite('1' + String.fromCodePoint(letra)));
    return [admitidas((texto) => !errorDeMarca(texto)), admitidas(loAdmite)];
  })()`);
  assert.ok(enElMotor.length > 200, `${enElMotor.length} letras`);
  assert.deepEqual(enLaPagina, enElMotor);
});

test('19. con la mesa vacía se pueden regresar las hojas, y no después de vaciar', async () => {
  const pagina = await abrir();
  await medidaDe(pagina, 390, 844);
  const boton = '.hoja-entrada [data-accion="deshacer"]';
  const seVe = (selector) => pagina.evaluar(`Boolean(document.querySelector('${selector}')?.checkVisibility())`);
  assert.equal(await seVe(boton), false);
  await elegirArchivos(pagina, [archivo('Tres.pdf', pdfDePaginas([[300, 400], [310, 400], [320, 400]]))], 3);
  await clic(pagina, hoja(2));
  await clic(pagina, '[data-accion="girar-der"]');
  await clic(pagina, '[data-accion="ninguna"]');
  await clic(pagina, '[data-accion="todas"]');
  await clic(pagina, '[data-accion="quitar"]');
  await pagina.evaluar(CON_HOJAS(0));
  assert.equal(await seVe(boton), true);
  const [regresar, elegir] = await Promise.all([boton, '.hoja-entrada .fuerte'].map((uno) => cajaDe(pagina, uno)));
  assert.deepEqual([regresar.left, regresar.width], [elegir.left, elegir.width]);
  assert.ok(regresar.y > elegir.y);
  assert.equal(await pagina.evaluar(`document.querySelector('${boton}').textContent`), 'Regresar las hojas');
  await clic(pagina, boton);
  await pagina.evaluar(CON_HOJAS(3));
  assert.match((await pagina.evaluar(HOJAS))[1], /girada a la derecha/);
  assert.ok(await pagina.evaluar(`document.activeElement.matches('.hoja')`));

  // Otro archivo después de quitar todo no se lleva los pasos de antes.
  await clic(pagina, '[data-accion="todas"]');
  await clic(pagina, '[data-accion="quitar"]');
  await pagina.evaluar(CON_HOJAS(0));
  await elegirArchivos(pagina, [archivo('Otro.pdf', pdfDePaginas([[360, 400]]))], 1);
  await clic(pagina, '.generales [data-accion="deshacer"]');
  await pagina.evaluar(CON_HOJAS(0));
  await clic(pagina, boton);
  await pagina.evaluar(CON_HOJAS(3));
  await clic(pagina, '.generales [data-accion="deshacer"]');
  assert.doesNotMatch((await pagina.evaluar(HOJAS))[1], /girada/);
  await clic(pagina, '.generales [data-accion="deshacer"]');
  await pagina.evaluar(CON_HOJAS(0));
  assert.equal(await seVe(boton), false);

  await elegirArchivos(pagina, [archivo('Tres.pdf', pdfDePaginas([[300, 400], [310, 400], [320, 400]]))], 3);
  await clic(pagina, '[data-accion="vaciar"]');
  await clic(pagina, '[data-accion="vaciar-ya"]');
  assert.equal(await seVe('.hoja-entrada .fuerte'), true);
  assert.equal(await seVe(boton), false);
  assert.deepEqual(pagina.errores, []);
});

test('20. con poca altura las opciones ocupan la pantalla y el pie va al final', async () => {
  const pagina = await abrir();
  await elegirArchivos(pagina, [archivo('Tres.pdf', pdfDePaginas([[300, 400], [310, 400], [320, 400]]))], 3);
  const cajas = async (ancho, alto) => {
    await medidaDe(pagina, ancho, alto);
    return pagina.evaluar(`(() => {
      const panel = document.querySelector('#panel');
      const campos = document.querySelector('#campos');
      const bajar = document.querySelector('#descargar');
      const { top, height } = panel.getBoundingClientRect();
      return {
        panel: [Math.round(top), Math.round(height)],
        deslizaEntero: campos.scrollHeight <= campos.clientHeight,
        pieALaVista: bajar.getBoundingClientRect().bottom <= innerHeight,
      };
    })()`);
  };
  await medidaDe(pagina, 720, 450);
  await clic(pagina, '[data-accion="panel"].b-panel');
  for (const [ancho, alto] of [[720, 450], [844, 390], [390, 599]]) {
    const visto = await cajas(ancho, alto);
    assert.deepEqual(visto, { panel: [0, alto], deslizaEntero: true, pieALaVista: false }, `${ancho}x${alto}`);
  }
  const { bytes } = await bajar(() => clic(pagina, '#descargar'));
  assert.equal(hojasDe(bytes).length, 3);
  const alto = await cajas(390, 844);
  assert.deepEqual([alto.panel[0] > 0, alto.pieALaVista], [true, true]);
});

test('21. un archivo vacío dice que está vacío', async () => {
  const pagina = await abrir();
  await meter(pagina, 'Recibo.pdf', []);
  await pagina.evaluar(hasta(`document.querySelector('.nota.mal')`));
  assert.deepEqual(
    await pagina.evaluar(`['h2', 'p'].map((parte) => document.querySelector('.nota ' + parte).textContent)`),
    ['«Recibo.pdf» está vacío', 'Vuelve a descargarlo de donde lo sacaste o pide otra copia, y agrégalo de nuevo.'],
  );
});

// El ancho en pixeles de la imagen que se ve de cerca, junto con el que ocupa en la pantalla.
const DE_CERCA = `(async () => {
  const cerca = document.querySelector('#cerca');
  const imagen = new Image();
  imagen.src = cerca.querySelector('image').getAttribute('href');
  await imagen.decode();
  const [, , puntos] = cerca.getAttribute('viewBox').split(' ').map(Number);
  const hoja = Number(cerca.querySelector('image').getAttribute('width'));
  return { hoja, pixeles: imagen.naturalWidth, enPantalla: (hoja * cerca.clientWidth * devicePixelRatio) / puntos };
})()`;

test('22. de cerca, la hoja se dibuja a su tamaño en pantalla y solo la última pedida', async () => {
  const pagina = await abrir(servidor.direccion, { alCargar: VIGILAR });
  await medidaDe(pagina, 1440, 900, 2);
  await elegirArchivos(pagina, [archivo('Tres.pdf', pdfDePaginas([[500, 700], [510, 700], [520, 700]]))], 3);
  await pagina.evaluar(MINIATURAS(3));
  await pagina.evaluar(`window.retener = 'dibujar'`);
  await clic(pagina, '#con-numero');
  // Mientras llega, la miniatura.
  const borrosa = await pagina.evaluar(DE_CERCA);
  assert.equal(borrosa.hoja, 510);
  assert.ok(borrosa.pixeles < borrosa.enPantalla * 0.9, JSON.stringify(borrosa));
  // Se pide otra hoja con la anterior a medias, que no se cancela en el motor pero ya no se usa.
  await clic(pagina, hoja(3));
  await clic(pagina, hoja(3));
  await clic(pagina, hoja(1));
  await pagina.evaluar(`window.retener = ''; pedidos.length = 0; soltarRetenido()`);
  const nitida = `(${DE_CERCA}).then(({ hoja, pixeles, enPantalla }) => hoja === 500 && Math.abs(pixeles - enPantalla) < 3)`;
  await pagina.evaluar(`new Promise((listo) => {
    const mirar = async () => { if (await ${nitida}) { observador.disconnect(); listo(true); } };
    const observador = new MutationObserver(mirar);
    observador.observe(document.querySelector('#cerca .c'), { childList: true });
    mirar();
  })`);
  const dibujadas = await pagina.evaluar(`pedidos.filter(({ accion }) => accion === 'dibujar').length`);
  assert.equal(dibujadas, 1);
  // Escribir en los campos no la vuelve a dibujar.
  await escribir(pagina, '#num-inicio', '12');
  assert.equal(await pagina.evaluar(`pedidos.filter(({ accion }) => accion === 'dibujar').length`), 1);
});

test('23. el texto del número dice lo que llevará la primera hoja', async () => {
  const pagina = await abrir();
  const medidas = Array.from({ length: 12 }, () => [300, 400]);
  await elegirArchivos(pagina, [archivo('Doce.pdf', pdfDePaginas(medidas))], 12);
  await clic(pagina, '#con-numero');
  const textos = () => pagina.evaluar(`[...document.querySelector('#num-forma').options].map((o) => o.textContent)`);
  assert.deepEqual(await textos(), ['1', '1 de 12', 'Página 1 de 12']);
  await escribir(pagina, '#num-inicio', '5');
  assert.deepEqual(await textos(), ['5', '5 de 16', 'Página 5 de 16']);
  await clic(pagina, hoja(3));
  await clic(pagina, '.renglon:has([value="elegidas"])');
  assert.deepEqual(await textos(), ['5', '5 de 5', 'Página 5 de 5']);
  await escribir(pagina, '#num-inicio', '-5');
  for (const texto of await textos()) assert.doesNotMatch(texto, /\d/);
});

test('24. la resolución se entiende sin saber de imprenta y cabe en su lugar', async () => {
  const pagina = await abrir();
  await elegirArchivos(pagina, [archivo('Una.pdf', pdfDePaginas([[300, 400]]))], 1);
  await clic(pagina, '.opcion:has([value="png"])');
  for (const [ancho, alto] of [[1440, 900], [1024, 768], [390, 844]]) {
    await medidaDe(pagina, ancho, alto);
    if (ancho === 390) await clic(pagina, '.b-panel');
    const vistas = await pagina.evaluar(`[...document.querySelectorAll('#resolucion .opcion')].map((opcion) => {
      const lineas = [...opcion.children].filter((parte) => !parte.matches('input'));
      const alto = parseFloat(getComputedStyle(opcion).lineHeight) || 21;
      return {
        texto: lineas.map((parte) => parte.textContent).join(' / '),
        cabe: opcion.scrollWidth <= opcion.clientWidth && lineas.every((parte) => parte.getBoundingClientRect().height < alto * 1.5),
      };
    })`);
    assert.deepEqual(vistas, [
      { texto: 'Ligera / 100 ppp', cabe: true },
      { texto: 'Normal / 150 ppp', cabe: true },
      { texto: 'Para imprimir / 300 ppp', cabe: true },
    ], `${ancho}`);
  }
});

// Cuántos milisegundos lleva a la vista un texto, muestreado en cada cuadro.
const SE_VIO = `
  window.vistos = 0;
  const mirar = () => {
    for (const espera of document.querySelectorAll('.espera')) {
      if (espera.checkVisibility({ visibilityProperty: true })) vistos += 1;
    }
    requestAnimationFrame(mirar);
  };
  requestAnimationFrame(mirar);`;

test('25. la hoja que tarda en dibujarse dice «Abriendo…» y la rápida no parpadea', async () => {
  const pagina = await abrir(servidor.direccion, { alCargar: VIGILAR + SE_VIO });
  await elegirArchivos(pagina, [archivo('Rápido.pdf', pdfDePaginas([[300, 400], [310, 400]]))], 2);
  await pagina.evaluar(MINIATURAS(2));
  assert.equal(await pagina.evaluar('vistos'), 0);

  await pagina.evaluar(`window.retener = 'dibujar'; delete document.documentElement.dataset.pedido`);
  await elegirArchivos(pagina, [archivo('Lento.pdf', pdfDePaginas([[320, 400]]))], 3);
  await pagina.evaluar(PIDIO('dibujar'));
  const esperas = () =>
    pagina.evaluar(`[...document.querySelectorAll('.hoja')].map((hoja) => {
      const espera = hoja.querySelector('.espera');
      return espera?.checkVisibility({ visibilityProperty: true }) ? espera.textContent : '';
    })`);
  assert.deepEqual(await esperas(), ['', '', '']);
  const pasaElRetraso = () => pagina.evaluar('new Promise((listo) => setTimeout(listo, 500))');
  await pasaElRetraso();
  assert.deepEqual(await esperas(), ['', '', 'Abriendo…']);
  // En grande tampoco se queda en blanco.
  await clic(pagina, '.hoja:nth-child(3) .papel');
  await clic(pagina, '[data-accion="ver"]');
  await pasaElRetraso();
  assert.ok(await pagina.evaluar(`document.querySelector('#d-ver .espera')?.checkVisibility({ visibilityProperty: true })`));
  await pagina.evaluar(`window.retener = ''; soltarRetenido()`);
  await pagina.evaluar(hasta(`document.querySelectorAll('.hoja image').length === 3 && document.querySelector('#d-ver image')`));
  assert.deepEqual(await esperas(), ['', '', '']);
  assert.equal(await pagina.evaluar(`document.querySelector('#d-ver .espera').checkVisibility()`), false);
});

test('26. al agregar con el teclado el foco pasa a la primera hoja nueva, si nadie lo movió', async () => {
  const pagina = await abrir(servidor.direccion, { alCargar: VIGILAR });
  await pagina.enviar('Page.setInterceptFileChooserDialog', { enabled: true });
  // Con Entrar sobre el botón enfocado, como con la ventana del sistema.
  const elegirConTeclado = async (selector, ruta) => {
    await pagina.evaluar(`document.querySelector('${selector}').focus()`);
    const abierta = once(chrome.eventos, 'Page.fileChooserOpened');
    await tecla(pagina, 'Enter');
    const [{ backendNodeId }] = await abierta;
    await pagina.enviar('DOM.setFileInputFiles', { backendNodeId, files: [ruta] });
  };
  const enfocado = () => pagina.evaluar(`document.activeElement.getAttribute('aria-label') ?? document.activeElement.id`);
  const ENFOCADA = hasta(`document.activeElement.matches('.hoja')`);

  // Uno que no abre devuelve el foco a donde se eligió.
  await elegirConTeclado('.hoja-entrada .fuerte', archivo('Roto.pdf', Buffer.from('%PDF-roto')));
  await pagina.evaluar(hasta(`document.querySelector('.nota.mal') && document.body.classList.contains('sin-hojas')`));
  assert.ok(await pagina.evaluar(`document.activeElement.matches('.hoja-entrada .fuerte')`));

  await elegirConTeclado('.hoja-entrada .fuerte', archivo('Uno.pdf', pdfDePaginas([[300, 400], [310, 400]])));
  await pagina.evaluar(CON_HOJAS(2));
  assert.equal(await enfocado(), 'Hoja 1 de 2, hoja 1 de Uno.pdf');
  await elegirConTeclado('.generales [data-accion="agregar"]', archivo('Dos.pdf', pdfDePaginas([[320, 400], [330, 400]])));
  await pagina.evaluar(CON_HOJAS(4));
  assert.equal(await enfocado(), 'Hoja 3 de 4, hoja 1 de Dos.pdf');

  await pagina.evaluar(`window.retener = 'abrir'; delete document.documentElement.dataset.pedido`);
  await elegirConTeclado('.generales [data-accion="agregar"]', archivo('Tres.pdf', pdfDePaginas([[340, 400]])));
  await pagina.evaluar(PIDIO('abrir'));
  await clic(pagina, '#rangos');
  await pagina.evaluar(`window.retener = ''; soltarRetenido()`);
  await pagina.evaluar(CON_HOJAS(5));
  assert.equal(await enfocado(), 'Rangos de hojas');

  // Quien no tenía el foco en nada, como al soltar archivos con el ratón, se queda igual.
  const otra = await abrir();
  await elegirArchivos(otra, [archivo('Uno.pdf', pdfDePaginas([[300, 400]]))], 1);
  await otra.evaluar(hasta(`document.querySelector('#dicho').textContent === 'Se agregó 1 hoja.'`));
  assert.equal(await otra.evaluar('document.activeElement === document.body'), true);
});

test('27. la hoja dice el nombre completo de su archivo, su giro, su corte y si no se descarga', async () => {
  const pagina = await abrir();
  const nombre = `<b>${'m'.repeat(300)}</b>\r\npartida.pdf`;
  await meter(pagina, nombre, pdfDePaginas([[300, 400], [310, 400], [320, 400], [330, 400]]));
  await pagina.evaluar(CON_HOJAS(4));
  await clic(pagina, hoja(2));
  await clic(pagina, '[data-accion="girar-der"]');
  await escribir(pagina, '#rangos', '1-2, 3');
  assert.deepEqual(await pagina.evaluar(HOJAS), [
    `Hoja 1 de 4, hoja 1 de ${nombre}, va en el PDF 1`,
    `Hoja 2 de 4, hoja 2 de ${nombre}, girada a la derecha, va en el PDF 1`,
    `Hoja 3 de 4, hoja 3 de ${nombre}, va en el PDF 2`,
    `Hoja 4 de 4, hoja 4 de ${nombre}, no se descarga`,
  ]);
  assert.equal(await pagina.evaluar(`document.querySelectorAll('.hoja b').length`), 4);
});

// De cada dirección `blob:` que sigue viva, el tipo de lo que guarda.
const DIRECCIONES = `
  window.direcciones = new Map();
  const { createObjectURL, revokeObjectURL } = URL;
  URL.createObjectURL = (dato) => {
    const direccion = createObjectURL.call(URL, dato);
    direcciones.set(direccion, dato.type);
    return direccion;
  };
  URL.revokeObjectURL = (direccion) => {
    direcciones.delete(direccion);
    revokeObjectURL.call(URL, direccion);
  };`;
const vivasDe = (tipo) => `[...direcciones.values()].filter((tipo) => tipo === '${tipo}').length`;
// Lo que queda con el nombre de un archivo o con la dirección de algo suyo: en el documento, aunque
// no se vea, en los campos y en el último texto que buscó el navegador.
const RASTROS = `[
  ...[...document.querySelectorAll('body *')].flatMap((nodo) => [
    ...[...nodo.attributes].map(({ value }) => value),
    ...[...nodo.childNodes].map(({ data }) => data),
    nodo.value,
  ]),
  RegExp.input,
].filter((texto) => /testigo|blob:/i.test(texto))`;

test('28. vaciar suelta todo lo que salió de los archivos y no corta la descarga', async () => {
  const pagina = await abrir(servidor.direccion, { alCargar: DIRECCIONES });
  const lado = 3000;
  const grande = armarPdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /Resources << /XObject << /X 5 0 R >> >> >>',
    flujo('300 0 0 300 0 0 cm /X Do'),
    flujo(
      randomBytes(lado * lado).toString('latin1'),
      `/Type /XObject /Subtype /Image /Width ${lado} /Height ${lado} /ColorSpace /DeviceGray /BitsPerComponent 8`,
    ),
  ]);
  await elegirArchivos(pagina, [archivo('Testigo.pdf', grande)], 1);
  await meter(pagina, 'Testigo roto.pdf', Buffer.from('%PDF-roto'));
  await pagina.evaluar(hasta(`document.querySelector('.nota.mal')`));
  await pagina.evaluar(MINIATURAS(1));
  await clic(pagina, '#con-numero');
  await clic(pagina, '#marcar');
  await escribir(pagina, '#marca-texto', 'testigo');
  await clic(pagina, hoja(1));
  await clic(pagina, '[data-accion="ver"]');
  await pagina.evaluar(hasta(`document.querySelector('#d-ver image')`));
  await clic(pagina, '#d-ver [data-cierra]');

  const entera = await bajar(() => clic(pagina, '#descargar'));
  assert.ok(entera.bytes.length > lado * lado);
  assert.equal(await pagina.evaluar(vivasDe('application/pdf')), 1);
  // En el mismo instante en que se entrega, antes de que el navegador la termine de leer.
  const cortada = await bajar(() =>
    pagina.evaluar(`(async () => {
      document.querySelector('#descargar').click();
      await ${hasta(`!document.querySelector('#hecho').hidden`)};
      window.entregadas = ${vivasDe('application/pdf')};
      document.querySelector('[data-accion="vaciar"]').click();
      document.querySelector('[data-accion="vaciar-ya"]').click();
    })()`),
  );
  assert.equal(await pagina.evaluar('entregadas'), 2);
  assert.ok(cortada.bytes.equals(entera.bytes));
  assert.equal(await pagina.evaluar('direcciones.size'), 0);
  assert.deepEqual(await pagina.evaluar(RASTROS), []);
});

// Lo primero que se ve: las once herramientas, en su orden.
const HERRAMIENTAS = {
  Fusionar: 'fusionar',
  Dividir: 'dividir',
  'Quitar hojas': 'quitar',
  'Extraer hojas': 'extraer',
  Ordenar: 'mover',
  Girar: 'girar-der',
  'Imagen a PDF': 'imagen-a-pdf',
  'PDF a imagen': 'pdf-a-imagen',
  Numerar: 'numerar',
  'Marca de agua': 'marca-de-agua',
  Leer: 'ver',
};
const herramienta = (nombre) => `.utiles [data-accion="${HERRAMIENTAS[nombre]}"]`;
const A_LA_VISTA = `(nodo) => {
  const { top, bottom, left, right } = nodo.getBoundingClientRect();
  return nodo.checkVisibility() && top >= 0 && left >= 0 && right <= innerWidth && bottom <= innerHeight;
}`;

test('29. el encabezado y las once herramientas se ven sin desplazar y ninguna acción se repite', async () => {
  const pagina = await abrir();
  assert.equal(await pagina.evaluar('document.title'), 'PDF Paisa');
  assert.deepEqual(
    await pagina.evaluar(`[...document.querySelectorAll('.noes li')].map((no) => no.textContent)`),
    ['No spyware', 'No cookies', 'No terceros'],
  );
  assert.deepEqual(
    await pagina.evaluar(`(({ textContent, href, target, rel }) => [textContent, href, target, rel])(document.querySelector('.github'))`),
    ['GitHub', 'https://github.com/ThaiRax84/pdfpaisa', '_blank', 'noopener noreferrer'],
  );
  const vistas = () =>
    pagina.evaluar(`[...document.querySelectorAll('.utiles button')].filter(${A_LA_VISTA}).map((boton) => boton.textContent)`);
  const repetidas = () =>
    pagina.evaluar(`[...document.querySelectorAll('[data-accion]')]
      .filter((boton) => boton.checkVisibility() && !boton.closest('.ceja'))
      .map((boton) => boton.dataset.accion)
      .filter((accion, i, todas) => todas.indexOf(accion) !== i)`);
  const sueltas = () => pagina.evaluar(`document.documentElement.scrollWidth <= innerWidth`);
  const tamanos = [[1440, 900], [1024, 768], [390, 844], [360, 740]];
  for (const [ancho, alto] of tamanos) {
    await medidaDe(pagina, ancho, alto);
    assert.deepEqual(await vistas(), Object.keys(HERRAMIENTAS), `vacía, ${ancho}`);
    assert.deepEqual(await repetidas(), [], `vacía, ${ancho}`);
    assert.ok(await sueltas(), `vacía, ${ancho}`);
    assert.ok(await pagina.evaluar(`(${A_LA_VISTA})(document.querySelector('.hoja-entrada .fuerte'))`), `${ancho}`);
  }
  const medidas = Array.from({ length: 12 }, () => [612, 792]);
  await elegirArchivos(pagina, [archivo('Doce.pdf', pdfDePaginas(medidas))], 12);
  await clic(pagina, hoja(1));
  for (const [ancho, alto] of tamanos) {
    await medidaDe(pagina, ancho, alto);
    assert.deepEqual(await vistas(), Object.keys(HERRAMIENTAS), `con hojas, ${ancho}`);
    assert.deepEqual(await repetidas(), [], `con hojas, ${ancho}`);
    assert.ok(await sueltas(), `con hojas, ${ancho}`);
  }
  // En el celular siguen a la vista al bajar, y todo botón se alcanza con el dedo.
  await medidaDe(pagina, 390, 844);
  await pagina.evaluar('scrollTo(0, 900)');
  assert.deepEqual(await vistas(), Object.keys(HERRAMIENTAS));
  const chicos = `[...document.querySelectorAll('button, .github, .renglon, .opcion, .prende')]
    .filter((nodo) => nodo.checkVisibility())
    .map((nodo) => [nodo.textContent.trim() || nodo.ariaLabel, nodo.offsetWidth, nodo.offsetHeight])
    .filter(([, ancho, alto]) => ancho < 44 || alto < 44)`;
  assert.deepEqual(await pagina.evaluar(chicos), []);
  await clic(pagina, '.b-panel');
  assert.deepEqual(await pagina.evaluar(chicos), []);
});

const SOLO_PDF = 'application/pdf';
const SOLO_IMAGENES = 'image/png,image/jpeg';
const TRES_HOJAS = [[300, 400], [310, 400], [320, 400]];

// Toca la herramienta y contesta la ventana de archivos, que Chrome no enseña. Devuelve lo que acepta.
async function contestar(pagina, selector, rutas) {
  await pagina.enviar('Page.setInterceptFileChooserDialog', { enabled: true });
  const abierta = once(chrome.eventos, 'Page.fileChooserOpened');
  await clic(pagina, selector);
  const [{ backendNodeId }] = await abierta;
  const acepta = await pagina.evaluar(`document.querySelector('#selector').accept`);
  await pagina.enviar('DOM.setFileInputFiles', { backendNodeId, files: rutas });
  return acepta;
}

// Lo que cambia una herramienta. `dicho` es el último aviso.
const COMO_QUEDO = `(() => {
  const elegido = (nombre) => document.querySelector('[name="' + nombre + '"]:checked').value;
  const hojas = [...document.querySelectorAll('.hoja')];
  return {
    hojas: hojas.length,
    giradas: hojas.flatMap((hoja, i) => (hoja.ariaLabel.includes('girada') ? [i + 1] : [])),
    modo: elegido('modo'),
    formato: elegido('formato'),
    sellos: ['detalle-numerar', 'detalle-marcar'].filter((id) => !document.getElementById(id).hidden),
    dialogo: document.querySelector('dialog[open]')?.id ?? '',
    dicho: document.querySelector('#dicho').textContent,
  };
})()`;
const RECIEN = {
  hojas: 3, giradas: [], modo: 'todo', formato: 'pdf', sellos: [], dialogo: '', dicho: 'Se agregaron 3 hojas.',
};
const SE_DIJO = hasta(`document.querySelector('#dicho').textContent`);
const conCursor = (pagina) =>
  pagina.evaluar(`(({ id, value, selectionStart: a, selectionEnd: b }) =>
    [id, a === null || a === undefined ? '' : value.slice(a, b)])(document.activeElement)`);

test('30. con la mesa vacía cada herramienta pide su archivo y al cargarlo hace lo suyo', async () => {
  const pagina = await abrir();
  const pdf = archivo('Tres.pdf', pdfDePaginas(TRES_HOJAS));
  const casos = [
    ['Fusionar', {}],
    ['Dividir', { modo: 'cada' }, 'cada'],
    ['Quitar hojas', { dicho: 'Elige las hojas que quieres quitar.' }],
    ['Extraer hojas', { dicho: 'Elige las hojas que quieres extraer.' }],
    ['Ordenar', { dicho: 'Arrastra las hojas a su lugar.' }],
    ['Girar', { dicho: 'Elige las hojas que quieres girar.' }],
    ['PDF a imagen', { formato: 'jpg' }],
    ['Numerar', { sellos: ['detalle-numerar'] }, 'con-numero'],
    ['Marca de agua', { sellos: ['detalle-marcar'] }, 'marca-texto'],
    ['Leer', { dialogo: 'd-ver' }],
  ];
  for (const [nombre, cambia, foco] of casos) {
    assert.equal(await contestar(pagina, herramienta(nombre), [pdf]), SOLO_PDF, nombre);
    await pagina.evaluar(CON_HOJAS(3));
    await pagina.evaluar(SE_DIJO);
    assert.deepEqual(await pagina.evaluar(COMO_QUEDO), { ...RECIEN, ...cambia }, nombre);
    if (foco) assert.equal((await conCursor(pagina))[0], foco, nombre);
    if (nombre === 'Leer') await clic(pagina, '#d-ver [data-cierra]');
    await clic(pagina, '.generales [data-accion="vaciar"]');
    await clic(pagina, '[data-accion="vaciar-ya"]');
  }
  const fotos = [archivo('Foto.png', png(120, 80)), archivo('Otra.png', png(80, 120))];
  assert.equal(await contestar(pagina, herramienta('Imagen a PDF'), fotos), SOLO_IMAGENES);
  await pagina.evaluar(CON_HOJAS(2));
  await pagina.evaluar(SE_DIJO);
  assert.deepEqual(await pagina.evaluar(COMO_QUEDO), { ...RECIEN, hojas: 2, dicho: 'Se agregaron 2 hojas.' });
  const { bytes } = await bajar(() => clic(pagina, '#descargar'));
  assert.equal(hojasDe(bytes).length, 2);
  assert.deepEqual(pagina.errores, []);
});

test('31. con hojas en la mesa cada herramienta hace lo suyo', async () => {
  const pagina = await abrir();
  await elegirArchivos(pagina, [archivo('Tres.pdf', pdfDePaginas(TRES_HOJAS))], 3);
  const usar = async (nombre) => {
    await clic(pagina, herramienta(nombre));
    return pagina.evaluar(COMO_QUEDO);
  };
  let va = RECIEN;
  const queda = async (nombre, cambia) => {
    va = { ...va, ...cambia };
    assert.deepEqual(await usar(nombre), va, nombre);
  };

  // Sin elegidas.
  await queda('Quitar hojas', { dicho: 'Elige las hojas que quieres quitar.' });
  await queda('Extraer hojas', { dicho: 'Elige las hojas que quieres extraer.' });
  await queda('Ordenar', { dicho: 'Arrastra las hojas a su lugar.' });
  await queda('Girar', { giradas: [1, 2, 3], dicho: 'Se giraron 3 hojas.' });
  await clic(pagina, '[data-accion="deshacer"]');
  await queda('Leer', { giradas: [], dialogo: 'd-ver', dicho: 'Cambio deshecho.' });
  assert.match(await pagina.evaluar(`document.querySelector('#ver-titulo').textContent`), /^Hoja 1 de 3/);
  await clic(pagina, '#d-ver [data-cierra]');

  // Con la segunda elegida.
  await clic(pagina, hoja(2));
  await queda('Girar', { dialogo: '', giradas: [2], dicho: 'Se giró 1 hoja.' });
  await queda('Leer', { dialogo: 'd-ver' });
  assert.match(await pagina.evaluar(`document.querySelector('#ver-titulo').textContent`), /^Hoja 2 de 3/);
  await clic(pagina, '#d-ver [data-cierra]');
  await queda('Ordenar', { dialogo: 'd-mover' });
  await clic(pagina, '#d-mover [data-cierra]');
  await queda('Extraer hojas', { dialogo: '', modo: 'elegidas', dicho: 'Solo se descarga la hoja elegida.' });
  await queda('Quitar hojas', { hojas: 2, giradas: [], dicho: 'Se quitó 1 hoja. Puedes deshacerlo.' });
  await clic(pagina, '[data-accion="deshacer"]');

  // Las del panel. Dividir vuelve a PDF: una imagen no se reparte cada tantas hojas.
  await queda('PDF a imagen', { hojas: 3, giradas: [2], formato: 'jpg', dicho: 'Cambio deshecho.' });
  await queda('Dividir', { formato: 'pdf', modo: 'cada' });
  assert.deepEqual((await conCursor(pagina))[0], 'cada');
  await tecla(pagina, 'Delete');
  await pagina.enviar('Input.insertText', { text: '1' });
  assert.equal(await pagina.evaluar(`document.querySelector('#descargar').textContent`), 'Descargar 3 PDF en un ZIP');
  await queda('Numerar', { sellos: ['detalle-numerar'] });
  await queda('Marca de agua', { sellos: ['detalle-numerar', 'detalle-marcar'] });
  assert.deepEqual(await conCursor(pagina), ['marca-texto', 'COPIA']);
  // Otra vez no las apaga.
  await queda('Numerar', {});
  await queda('Marca de agua', {});

  // Fusionar junta lo que estaba cortado; agregar una imagen no toca los cortes.
  await escribir(pagina, '#rangos', '1-2, 3');
  assert.equal(await contestar(pagina, herramienta('Imagen a PDF'), [archivo('Foto.png', png(120, 80))]), SOLO_IMAGENES);
  await pagina.evaluar(CON_HOJAS(4));
  assert.equal((await pagina.evaluar(COMO_QUEDO)).modo, 'rangos');
  const uno = archivo('Uno.pdf', pdfDePaginas([[330, 400]]));
  assert.equal(await contestar(pagina, herramienta('Fusionar'), [uno]), SOLO_PDF);
  await pagina.evaluar(CON_HOJAS(5));
  await pagina.evaluar(hasta(`document.querySelector('[value="todo"]').checked`));
  assert.equal(await pagina.evaluar(`document.querySelector('#descargar').textContent`), 'Descargar PDF de 5 hojas');
  assert.deepEqual(pagina.errores, []);
});

test('32. cancelar o un archivo que falla no dejan una herramienta pendiente', async () => {
  const pagina = await abrir();
  const cancelar = async (nombre) => {
    await pagina.enviar('Page.setInterceptFileChooserDialog', { enabled: true, cancel: true });
    await pagina.evaluar(`document.querySelector('#selector').addEventListener('cancel', () => (window.cancelado = true), { once: true })`);
    await clic(pagina, herramienta(nombre));
    await pagina.evaluar(`new Promise((listo) => {
      const mirar = () => (window.cancelado ? listo(delete window.cancelado) : setTimeout(mirar, 20));
      mirar();
    })`);
  };
  const tres = archivo('Tres.pdf', pdfDePaginas(TRES_HOJAS));
  await cancelar('Dividir');
  await elegirArchivos(pagina, [tres], 3);
  await pagina.evaluar(SE_DIJO);
  assert.deepEqual(await pagina.evaluar(COMO_QUEDO), RECIEN);

  // Con la mesa cortada, cancelar «Fusionar» no la junta.
  await escribir(pagina, '#rangos', '1-2, 3');
  await cancelar('Fusionar');
  await elegirArchivos(pagina, [archivo('Uno.pdf', pdfDePaginas([[330, 400]]))], 4);
  assert.equal((await pagina.evaluar(COMO_QUEDO)).modo, 'rangos');
  await contestar(pagina, herramienta('Fusionar'), [archivo('Roto.pdf', Buffer.from('%PDF-roto'))]);
  await pagina.evaluar(hasta(`document.querySelector('.nota.mal')`));
  assert.equal((await pagina.evaluar(COMO_QUEDO)).modo, 'rangos');

  await clic(pagina, '.generales [data-accion="vaciar"]');
  await clic(pagina, '[data-accion="vaciar-ya"]');
  await contestar(pagina, herramienta('Numerar'), [archivo('Roto.pdf', Buffer.from('%PDF-roto'))]);
  await pagina.evaluar(hasta(`document.querySelector('.nota.mal') && !document.querySelector('.ceja')`));
  await elegirArchivos(pagina, [tres], 3);
  await pagina.evaluar(SE_DIJO);
  assert.deepEqual(await pagina.evaluar(COMO_QUEDO), RECIEN);
});

test('33. en el celular, las herramientas del panel lo abren', async () => {
  const pagina = await abrir();
  await medidaDe(pagina, 390, 844);
  await elegirArchivos(pagina, [archivo('Tres.pdf', pdfDePaginas(TRES_HOJAS))], 3);
  await clic(pagina, hoja(1));
  const abierto = () => pagina.evaluar(`document.body.classList.contains('con-panel')`);
  const enElPanel = ['Dividir', 'Extraer hojas', 'PDF a imagen', 'Numerar', 'Marca de agua'];
  for (const nombre of enElPanel) {
    await clic(pagina, herramienta(nombre));
    assert.equal(await abierto(), true, nombre);
    const enfocado = `(${A_LA_VISTA})(document.activeElement.closest('.renglon, .opcion, .prende') ?? document.activeElement)`;
    assert.equal(await pagina.evaluar(enfocado), true, nombre);
    await clic(pagina, '.cerrar-panel');
  }
  await clic(pagina, herramienta('Girar'));
  assert.equal(await abierto(), false);
  assert.deepEqual(pagina.errores, []);
});

test('34. mientras se arma la descarga, las herramientas que cambian sus opciones se apagan', async () => {
  const pagina = await abrir(servidor.direccion, { alCargar: VIGILAR });
  await elegirArchivos(pagina, [archivo('Tres.pdf', pdfDePaginas(TRES_HOJAS))], 3);
  await pagina.evaluar(MINIATURAS(3));
  const apagadas = () =>
    pagina.evaluar(`[...document.querySelectorAll('.utiles button:disabled')].map((boton) => boton.textContent)`);
  await pagina.evaluar(`window.retener = 'exportar'`);
  await clic(pagina, '#descargar');
  await pagina.evaluar(PIDIO('exportar'));
  assert.deepEqual(await apagadas(), ['Dividir', 'Extraer hojas', 'PDF a imagen', 'Numerar', 'Marca de agua']);
  await clic(pagina, '[data-accion="cancelar-armado"]');
  assert.deepEqual(await apagadas(), []);
});

// Los nombres que se salen de su botón o se enciman con otro.
const MAL_PUESTOS = `(() => {
  const cajas = [...document.querySelectorAll('.nombre, .noes li, .github, .utiles span, .herramientas span')]
    .filter((nodo) => nodo.checkVisibility() && nodo.offsetWidth > 1)
    .map((nodo) => {
      const texto = document.createRange();
      texto.selectNodeContents(nodo);
      return { nombre: nodo.textContent, suya: texto.getBoundingClientRect(), dentro: (nodo.closest('button, a') ?? document.body).getBoundingClientRect() };
    });
  const pisa = (a, b) => a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1;
  const deLaBarra = new Set([...document.querySelectorAll('.herramientas span')].map((nodo) => nodo.textContent));
  return cajas.filter(({ nombre, suya, dentro }, i) =>
    suya.left < dentro.left || suya.right > dentro.right || suya.top < dentro.top || suya.bottom > dentro.bottom ||
    cajas.some((otra, j) => i !== j && deLaBarra.has(nombre) === deLaBarra.has(otra.nombre) && pisa(suya, otra.suya)),
  ).map(({ nombre }) => nombre);
})()`;

// Pulsa de verdad el centro de cada botón visible y prendido; devuelve los que no recibieron su clic. El
// clic se queda ahí: ninguno hace lo suyo.
async function sinSuClic(pagina) {
  const cuantos = await pagina.evaluar(`(() => {
    window.botones = [...document.querySelectorAll('button, .github')].filter((boton) => boton.checkVisibility() && !boton.disabled);
    window.oir = (evento) => {
      evento.preventDefault();
      evento.stopImmediatePropagation();
      window.tocado = evento.target.closest('button, .github');
    };
    addEventListener('click', oir, true);
    return botones.length;
  })()`);
  const fallan = [];
  for (let i = 0; i < cuantos; i++) {
    const { x, y } = await pagina.evaluar(`(() => {
      window.tocado = null;
      botones[${i}].scrollIntoView({ block: 'nearest', inline: 'nearest' });
      const { left, top, width, height } = botones[${i}].getBoundingClientRect();
      return { x: left + width / 2, y: top + height / 2 };
    })()`);
    await raton(pagina, 'mousePressed', x, y);
    await raton(pagina, 'mouseReleased', x, y);
    const falla = `tocado === botones[${i}] ? '' : botones[${i}].ariaLabel ?? botones[${i}].textContent`;
    fallan.push(await pagina.evaluar(falla));
  }
  await pagina.evaluar(`removeEventListener('click', oir, true)`);
  return fallan.filter(Boolean);
}

// Lo que se ve de cada ceja, en pixeles, y si su letra está completa.
const CEJAS = `(() => {
  const franja = document.querySelector('#cejas').getBoundingClientRect();
  return [...document.querySelectorAll('.ceja')].map((ceja) => {
    const { left, right, top, bottom } = ceja.getBoundingClientRect();
    const letra = ceja.querySelector('b').getBoundingClientRect();
    return {
      entera: left >= franja.left - 1 && right <= franja.right + 1 && top >= 0 && bottom <= innerHeight,
      asoma: Math.min(right, franja.right) - Math.max(left, franja.left) >= 8,
      letra: letra.left >= franja.left && letra.right <= franja.right,
    };
  });
})()`;

test('35. angosto y con zoom de 200 %: nada se encima ni se sale, y cada botón recibe su clic', async () => {
  const nombres = ['Contrato de arrendamiento del departamento', 'Acta de nacimiento certificada', 'Estado de cuenta'];
  const rutas = nombres.map((nombre) => archivo(`${nombre}.pdf`, pdfDePaginas(TRES_HOJAS)));
  const deLado = `document.documentElement.scrollWidth - document.documentElement.clientWidth`;
  for (const [ancho, alto, densidad] of [[195, 422, 2], [195, 844, 2], [256, 554, 1], [320, 693, 1], [360, 740, 1], [390, 844, 1]]) {
    const pagina = await abrir();
    await medidaDe(pagina, ancho, alto, densidad);
    const revisar = async (como) => {
      assert.equal(await pagina.evaluar(deLado), 0, `${ancho}x${alto}, ${como}`);
      assert.deepEqual(await pagina.evaluar(MAL_PUESTOS), [], `${ancho}x${alto}, ${como}`);
      assert.deepEqual(await sinSuClic(pagina), [], `${ancho}x${alto}, ${como}`);
    };
    await revisar('vacía');
    await elegirArchivos(pagina, rutas, 9);
    await pagina.evaluar(SE_DIJO);
    const [primera, segunda] = await pagina.evaluar(CEJAS);
    assert.deepEqual([primera.entera, segunda.asoma, segunda.letra], [true, true, true], `${ancho}x${alto}`);
    await revisar('con tres PDF');

    await clic(pagina, '.ceja:nth-child(2) .nombre-archivo');
    assert.deepEqual((await pagina.evaluar(CEJAS)).map(({ entera, asoma }) => [entera, asoma]), [
      [false, true],
      [true, true],
      [false, true],
    ], `${ancho}x${alto}`);
    await revisar('con hojas elegidas');

    // Lo que se vuelve a pintar no mueve la franja, y la que se agrega queda a la vista.
    await clic(pagina, '.ceja:nth-child(3) .nombre-archivo');
    await clic(pagina, hoja(9));
    assert.equal((await pagina.evaluar(CEJAS))[2].entera, true, `${ancho}x${alto}`);
    await pagina.evaluar(`document.querySelector('.ceja').scrollIntoView()`);
    await elegirArchivos(pagina, [archivo('Recibo de luz.pdf', pdfDePaginas([[300, 400]]))], 10);
    await pagina.evaluar(hasta(`document.querySelector('#dicho').textContent === 'Se agregó 1 hoja.'`));
    assert.equal((await pagina.evaluar(CEJAS))[3].entera, true, `${ancho}x${alto}`);
    assert.deepEqual(pagina.errores, []);
    await pagina.cerrar();
  }
});

test('36. con zoom de 200 %, el teclado enseña los botones que se habían deslizado', async () => {
  const pagina = await abrir();
  await medidaDe(pagina, 195, 422, 2);
  await elegirArchivos(pagina, [archivo('Tres.pdf', pdfDePaginas(TRES_HOJAS))], 3);
  await pagina.evaluar(`document.querySelector('.hoja:last-child').scrollIntoView()`);
  const agregar = `document.querySelector('.generales [data-accion="agregar"]')`;
  assert.equal(await pagina.evaluar(`(${A_LA_VISTA})(${agregar})`), false);
  await pagina.evaluar(`document.querySelector('.ceja .fuera').focus({ preventScroll: true })`);
  await tecla(pagina, 'Tab');
  assert.equal(await pagina.evaluar(`document.activeElement === ${agregar}`), true);
  assert.equal(await pagina.evaluar(`(${A_LA_VISTA})(${agregar})`), true);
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
