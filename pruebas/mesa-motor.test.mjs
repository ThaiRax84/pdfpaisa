// Los pedidos de PDF abiertos sobre el motor de dibujo real. Pide dist/ ya construido.
// Exportar y empacar se prueban en mesa-navegador.test.mjs.
import assert from 'node:assert/strict';
import { join } from 'node:path';
import { after, mock, test } from 'node:test';
import { pathToFileURL } from 'node:url';
import { RAIZ } from '../herramientas/comun.mjs';
import { pdfDePaginas } from './telefono/pdf.mjs';

const Original = WebAssembly.Instance;
const instancias = [];
let detener = false;
// Se guarda cada instancia para contarlas, hacerlas crecer o detenerlas.
WebAssembly.Instance = class {
  constructor(modulo) {
    const reales = new Original(modulo).exports;
    instancias.push(reales);
    this.exports = {
      ...reales,
      dibujar_abierto: (...args) => {
        if (detener) throw new WebAssembly.RuntimeError('unreachable');
        return reales.dibujar_abierto(...args);
      },
    };
  }
};
after(() => (WebAssembly.Instance = Original));

let oyente;
const esperas = new Map();
const entregas = new Map();
globalThis.addEventListener = (_, funcion) => (oyente = funcion);
globalThis.postMessage = (respuesta, entregados) => {
  entregas.set(respuesta.id, entregados);
  esperas.get(respuesta.id)(respuesta);
};
await import(pathToFileURL(join(RAIZ, 'dist', 'motor.mjs')).href);
let ultimo = 0;
const pedir = async (pedido) => {
  const id = ++ultimo;
  const { id: suyo, ...respuesta } = await new Promise((listo) => {
    esperas.set(id, listo);
    oyente({ data: { id, ...pedido } });
  });
  return respuesta;
};

const DOS = pdfDePaginas([[612, 792], [200, 100]]);
const GIRADA = pdfDePaginas([[612, 792]], { giro: 90 });
const abrir = (archivo, bytes) => pedir({ accion: 'abrir', archivo, bytes });
const dibujar = (archivo, pagina = 1, ancho = 100) =>
  pedir({ accion: 'dibujar', archivo, pagina, ancho });

test('dibujar.wasm exporta lo nuevo y sigue sin importar nada', async () => {
  const bytes = (await import(pathToFileURL(join(RAIZ, 'dist', 'dibujar.mjs')).href)).default;
  const modulo = await WebAssembly.compile(bytes);
  assert.deepEqual(WebAssembly.Module.imports(modulo), []);
  const exporta = WebAssembly.Module.exports(modulo).map(({ name }) => name);
  for (const nombre of ['dibujar', 'abrir', 'hojas', 'dibujar_abierto', 'ancho_puntos', 'alto_puntos']) {
    assert.ok(exporta.includes(nombre), nombre);
  }
});

test('un PDF abierto se dibuja igual que mandando sus bytes, sin abrirse otra vez', async () => {
  const { numeros, ...abierto } = await abrir('a', DOS);
  assert.deepEqual(abierto, { ok: true, paginas: 2 });
  assert.deepEqual([...new Uint32Array(numeros.buffer)], [3, 0, 5, 0], 'número y generación de cada hoja');
  assert.deepEqual(entregas.get(ultimo), [numeros.buffer]);
  for (const pagina of [1, 2]) {
    const creadas = instancias.length;
    const abierto = await dibujar('a', pagina);
    assert.equal(entregas.get(ultimo)[0], abierto.imagen.buffer);
    assert.equal(instancias.length, creadas, 'no abrió otra instancia');
    assert.deepEqual(abierto, await pedir({ accion: 'dibujar', bytes: DOS, pagina, ancho: 100 }));
  }
});

test('cada archivo abierto tiene su instancia', async () => {
  assert.equal((await abrir('a', DOS)).paginas, 2);
  assert.equal((await abrir('b', GIRADA)).paginas, 1);
  const creadas = instancias.length;
  const medidas = async (archivo) => {
    const { ancho, alto } = await dibujar(archivo);
    return [ancho, alto];
  };
  assert.deepEqual(await medidas('a'), [100, 129]);
  assert.deepEqual(await medidas('b'), [100, 77]);
  assert.deepEqual(await medidas('a'), [100, 129]);
  assert.equal(instancias.length, creadas);
});

test('medir da los puntos de la hoja como se ve', async () => {
  await abrir('a', DOS);
  await abrir('b', GIRADA);
  const medir = (archivo, pagina) => pedir({ accion: 'medir', archivo, pagina });
  assert.deepEqual(await medir('a', 2), { ok: true, ancho: 200, alto: 100 });
  assert.deepEqual(await medir('b', 1), { ok: true, ancho: 792, alto: 612 });
  for (const pagina of [0, 3, 1.5, 2 ** 32 + 1, undefined]) {
    assert.deepEqual(await medir('a', pagina), { ok: false, error: -3 }, `página ${pagina}`);
  }
});

test('errores al abrir y al dibujar lo abierto', async () => {
  const basura = new TextEncoder().encode('esto no es un PDF');
  assert.deepEqual(await abrir('c', basura), { ok: false, error: -1 });
  assert.deepEqual(await dibujar('c'), { ok: false, error: -1 });
  for (const bytes of [undefined, 'texto', DOS.buffer]) {
    assert.deepEqual(await abrir('c', bytes), { ok: false, error: -1 });
  }
  await abrir('a', DOS);
  assert.equal((await dibujar('a', 3)).error, -3);
  assert.equal((await dibujar('a', 0)).error, -3);
  assert.equal((await dibujar('a', 1, 0)).error, -4);
  assert.equal((await dibujar('a', 1, 4000)).error, -4);
  assert.equal((await dibujar('a', 2)).ok, true);
});

test('sin bytes ni archivo, dibujar responde como en la fase 0', async () => {
  assert.deepEqual(await pedir({ accion: 'dibujar', pagina: 1, ancho: 100 }), {
    ok: false,
    error: -1,
  });
  const conLosDos = { accion: 'dibujar', archivo: 'no-hay', bytes: DOS, pagina: 1, ancho: 100 };
  assert.equal((await pedir(conLosDos)).ok, true);
});

test('cerrar suelta el archivo', async () => {
  await abrir('a', DOS);
  assert.deepEqual(await pedir({ accion: 'cerrar', archivo: 'a' }), { ok: true });
  assert.deepEqual(await dibujar('a'), { ok: false, error: -1 });
  assert.deepEqual(await pedir({ accion: 'cerrar', archivo: 'no-hay' }), { ok: true });
});

test('si el motor se detiene, el archivo se reabre de sus bytes', async () => {
  await abrir('a', DOS);
  const creadas = instancias.length;
  mock.method(console, 'error', () => {});
  detener = true;
  assert.deepEqual(await dibujar('a'), { ok: false, error: 'motor-detenido' });
  detener = false;
  assert.equal(console.error.mock.callCount(), 1);
  console.error.mock.restore();
  assert.equal((await dibujar('a', 2)).ok, true);
  assert.equal(instancias.length, creadas + 1);
});

test('la instancia que crece de más se suelta y el archivo se reabre', async () => {
  await abrir('a', DOS);
  const propia = instancias.at(-1);
  const creadas = instancias.length;
  // 256 MB en páginas de 64 KB: pasa del tope aun contando lo que pesa el archivo.
  propia.memory.grow(4096);
  assert.equal((await dibujar('a')).ok, true);
  assert.equal(instancias.length, creadas);
  assert.equal((await dibujar('a')).ok, true);
  assert.equal(instancias.length, creadas + 1);
});
