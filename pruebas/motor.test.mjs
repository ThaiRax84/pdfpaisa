// El motor y el protocolo del worker, sobre los módulos de dist/ ya construido.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { join } from 'node:path';
import { test } from 'node:test';
import { pathToFileURL } from 'node:url';
import { RAIZ } from '../herramientas/comun.mjs';
import { armarPdf, cuartoNegro, flujo, pdfDePaginas } from './telefono/pdf.mjs';

const enDist = (nombre) => pathToFileURL(join(RAIZ, 'dist', nombre)).href;
const bytesDe = async (pieza) => (await import(enDist(`${pieza}.mjs`))).default;
const compilar = async (pieza) => WebAssembly.compile(await bytesDe(pieza));
const armar = new WebAssembly.Instance(await compilar('armar')).exports;
const dibujar = new WebAssembly.Instance(await compilar('dibujar')).exports;

function meter(motor, bytes) {
  const puntero = motor.reservar(bytes.length) >>> 0;
  new Uint8Array(motor.memory.buffer, puntero, bytes.length).set(bytes);
  return puntero;
}

// La lista de hojas va antes que el PDF; en estos, la única es el objeto 3.
function agregarPdf(motor, bytes) {
  const lista = Uint8Array.of(3, 0, 0, 0, 0, 0, 0, 0);
  assert.equal(motor.con_hojas(meter(motor, lista), lista.length), 1);
  return motor.agregar_pdf(meter(motor, bytes), bytes.length);
}

const contar = (bytes) => armar.contar(meter(armar, bytes), bytes.length);

function pintar(bytes, pagina = 1, ancho = 100) {
  const codigo = dibujar.dibujar(meter(dibujar, bytes), bytes.length, pagina, ancho);
  if (codigo < 0) return { codigo };
  const imagen = new Uint8Array(dibujar.memory.buffer, dibujar.imagen() >>> 0, codigo).slice();
  return { codigo, ancho: dibujar.ancho(), alto: dibujar.alto(), imagen };
}

test('la memoria crece en pedazos grandes y no de página en página', async () => {
  const motor = new WebAssembly.Instance(await compilar('armar')).exports;
  const bytes = armarPdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R >>',
    ...Array.from({ length: 300 }, (_, i) => `<< /A ${i} /B [1 2 3] >>`),
  ]);
  const medidas = new Set();
  for (let i = 0; i < 200; i++) {
    assert.equal(agregarPdf(motor, bytes), 1);
    medidas.add(motor.memory.buffer.byteLength);
  }
  // Con el reparto de siempre crece en cada una de las doscientas.
  assert.ok(medidas.size < 40, `creció ${medidas.size} veces`);
});

test('lo que ocupará un PDF con muchos objetos se pide al agregarlo', async () => {
  const motor = new WebAssembly.Instance(await compilar('armar')).exports;
  const total = 5000;
  const bytes = armarPdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    `<< /Type /Page /Parent 2 0 R /Resources << /Properties << /P [${Array.from({ length: total }, (_, i) => `${4 + i} 0 R`).join(' ')}] >> >> >>`,
    ...Array.from({ length: total }, (_, i) => `<< /A ${i} /B [1 2 3] >>`),
  ]);
  assert.equal(agregarPdf(motor, bytes), 1);
  const pedida = motor.memory.buffer.byteLength;
  assert.equal(motor.nueva_salida(1, 1), 0);
  assert.equal(motor.pagina(0, 1, 0), 1);
  assert.ok(motor.exportar() > 0);
  assert.equal(motor.memory.buffer.byteLength, pedida);
});

const tono = ({ imagen, ancho }, x, y) => [...imagen.slice(4 * (y * ancho + x)).slice(0, 4)];
const NEGRO = [0, 0, 0, 255];
const BLANCO = [255, 255, 255, 255];

// Cifrado estándar de PDF, versión 2 revisión 3 (RC4 de 128 bits).
const RELLENO = Buffer.from(
  '28bf4e5e4e758a4164004e56fffa01082e2e00b6d0683e802f0ca9fe6453697a',
  'hex',
);
const md5 = (...partes) => createHash('md5').update(Buffer.concat(partes)).digest();
const rellenar = (clave) => Buffer.concat([Buffer.from(clave, 'latin1'), RELLENO]).subarray(0, 32);

function rc4(llave, datos) {
  const s = Uint8Array.from({ length: 256 }, (_, i) => i);
  for (let i = 0, j = 0; i < 256; i++) {
    j = (j + s[i] + llave[i % llave.length]) & 255;
    [s[i], s[j]] = [s[j], s[i]];
  }
  let i = 0;
  let j = 0;
  const salida = Uint8Array.from(datos, (dato) => {
    i = (i + 1) & 255;
    j = (j + s[i]) & 255;
    [s[i], s[j]] = [s[j], s[i]];
    return dato ^ s[(s[i] + s[j]) & 255];
  });
  return Buffer.from(salida);
}

const veinteVueltas = (llave, datos) => {
  let salida = datos;
  for (let i = 0; i < 20; i++) salida = rc4(llave.map((b) => b ^ i), salida);
  return salida;
};

const cincuentaMd5 = (datos) => {
  let resumen = md5(datos);
  for (let i = 0; i < 50; i++) resumen = md5(resumen);
  return resumen;
};

function pdfCifrado(claveDeAbrir) {
  const id = Buffer.from('0123456789abcdef');
  const permisos = Buffer.alloc(4);
  permisos.writeInt32LE(-4);
  const dueno = veinteVueltas(cincuentaMd5(rellenar('dueño')), rellenar(claveDeAbrir));
  const llave = cincuentaMd5(Buffer.concat([rellenar(claveDeAbrir), dueno, permisos, id]));
  const usuario = Buffer.concat([veinteVueltas(llave, md5(RELLENO, id)), Buffer.alloc(16)]);
  const delContenido = md5(llave, Buffer.from([4, 0, 0, 0, 0]));
  const hex = (datos) => `<${datos.toString('hex')}>`;
  return armarPdf(
    [
      '<< /Type /Catalog /Pages 2 0 R >>',
      '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
      '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>',
      flujo(rc4(delContenido, Buffer.from(cuartoNegro(200, 200))).toString('latin1')),
      `<< /Filter /Standard /V 2 /R 3 /Length 128 /P -4 /O ${hex(dueno)} /U ${hex(usuario)} >>`,
    ],
    `/ID [${hex(id)} ${hex(id)}] /Encrypt 5 0 R `,
  );
}

const TRES = pdfDePaginas([[612, 792], [612, 792], [612, 792]]);

test('las piezas no importan nada y exportan lo pedido', async () => {
  const esperado = { armar: ['contar'], dibujar: ['dibujar', 'imagen', 'ancho', 'alto'] };
  for (const [pieza, funciones] of Object.entries(esperado)) {
    const modulo = await compilar(pieza);
    assert.deepEqual(WebAssembly.Module.imports(modulo), []);
    const exporta = WebAssembly.Module.exports(modulo).map((e) => e.name);
    for (const nombre of ['memory', 'reservar', ...funciones]) assert.ok(exporta.includes(nombre));
  }
});

test('cuenta páginas', () => {
  assert.equal(contar(pdfDePaginas()), 1);
  assert.equal(contar(TRES), 3);
});

test('vacío, basura y cortado a la mitad del primer objeto: -1', () => {
  const casos = [
    new Uint8Array(),
    new TextEncoder().encode('esto no es un PDF'),
    new TextEncoder().encode('%PDF-1.7\n'),
    TRES.slice(0, 40),
  ];
  for (const bytes of casos) {
    assert.equal(contar(bytes), -1);
    assert.equal(pintar(bytes).codigo, -1);
  }
});

test('con contraseña para abrir: -2', () => {
  assert.equal(contar(pdfCifrado('secreta')), -2);
  assert.equal(pintar(pdfCifrado('secreta')).codigo, -2);
});

test('cifrado solo con permisos: se abre como cualquiera', () => {
  assert.equal(contar(pdfCifrado('')), 1);
  const dibujo = pintar(pdfCifrado(''));
  assert.deepEqual(tono(dibujo, 25, 75), NEGRO);
  assert.deepEqual(tono(dibujo, 75, 25), BLANCO);
});

test('un puntero o un largo que no son los reservados: -1', () => {
  const puntero = meter(armar, TRES);
  assert.equal(armar.contar(puntero, TRES.length + 1), -1);
  assert.equal(armar.contar(puntero + 1, TRES.length), -1);
  assert.equal(armar.contar(puntero, TRES.length), 3);
});

test('dibuja al ancho pedido, en RGBA sobre blanco', () => {
  const dibujo = pintar(TRES, 1, 300);
  assert.deepEqual([dibujo.ancho, dibujo.alto], [300, 388]);
  assert.equal(dibujo.codigo, 300 * 388 * 4);
  assert.deepEqual(tono(dibujo, 10, 377), NEGRO);
  assert.deepEqual(tono(dibujo, 290, 10), BLANCO);
  assert.ok(dibujo.imagen.every((valor, i) => i % 4 !== 3 || valor === 255));
});

test('respeta el giro de la página', () => {
  const dibujo = pintar(pdfDePaginas([[612, 792]], { giro: 90 }), 1, 396);
  assert.deepEqual([dibujo.ancho, dibujo.alto], [396, 306]);
  assert.deepEqual(tono(dibujo, 10, 10), NEGRO);
  assert.deepEqual(tono(dibujo, 380, 290), BLANCO);
});

test('el ancho sale exacto aunque la división no lo sea', () => {
  for (const [puntos, ancho] of [[14400, 100], [612, 299], [595.28, 1000], [3, 1000]]) {
    const dibujo = pintar(pdfDePaginas([[puntos, puntos]]), 1, ancho);
    assert.deepEqual([dibujo.ancho, dibujo.alto], [ancho, ancho]);
  }
});

test('páginas de 1 x 1 y de 14,400 puntos', () => {
  for (const lado of [1, 14400]) {
    const dibujo = pintar(pdfDePaginas([[lado, lado]]), 1, 100);
    assert.deepEqual([dibujo.ancho, dibujo.alto], [100, 100]);
  }
});

test('la página 0 y una de más: -3', () => {
  assert.equal(pintar(TRES, 0).codigo, -3);
  assert.equal(pintar(TRES, 4).codigo, -3);
});

test('el tope de 12 megapíxeles: -4', () => {
  const cuadrada = pdfDePaginas([[100, 100]]);
  assert.equal(pintar(cuadrada, 1, 3464).codigo, 3464 * 3464 * 4);
  assert.equal(pintar(cuadrada, 1, 3465).codigo, -4);
  assert.equal(pintar(pdfDePaginas([[4000, 3000]]), 1, 4000).codigo, 4000 * 3000 * 4);
  assert.equal(pintar(pdfDePaginas([[4000, 3000]]), 1, 4001).codigo, -4);
  assert.equal(pintar(pdfDePaginas([[1, 14400]]), 1, 100).codigo, -4);
  assert.equal(pintar(pdfDePaginas([[14400, 1]]), 1, 70000).codigo, -4);
  assert.equal(pintar(cuadrada, 1, 0).codigo, -4);
});

// El worker es del navegador: se le ponen los dos globales que usa y se importa tal cual.
async function abrirWorker(consulta) {
  let oyente;
  const esperas = new Map();
  globalThis.addEventListener = (_, funcion) => (oyente = funcion);
  globalThis.postMessage = (respuesta) => esperas.get(respuesta.id)(respuesta);
  await import(`${enDist('motor.mjs')}?${consulta}`);
  let ultimo = 0;
  return (pedido) =>
    new Promise((listo) => {
      const id = ++ultimo;
      esperas.set(id, listo);
      oyente({ data: { id, ...pedido } });
    });
}

const contarEn = (pedir, bytes) => pedir({ accion: 'contar', bytes });
const dibujarEn = (pedir, extra) =>
  pedir({ accion: 'dibujar', bytes: TRES, pagina: 1, ancho: 100, ...extra });

test('el worker contesta con el id y la forma acordada', async () => {
  const pedir = await abrirWorker('protocolo');
  const [cuenta, dibujo] = await Promise.all([contarEn(pedir, TRES), dibujarEn(pedir)]);
  assert.deepEqual(cuenta, { id: 1, ok: true, paginas: 3 });
  assert.deepEqual([dibujo.id, dibujo.ok, dibujo.ancho, dibujo.alto], [2, true, 100, 129]);
  assert.equal(dibujo.imagen.length, 100 * 129 * 4);
  assert.deepEqual(await contarEn(pedir, new Uint8Array()), { id: 3, ok: false, error: -1 });
});

test('el worker revisa las entradas antes de pasarlas al motor', async () => {
  const pedir = await abrirWorker('entradas');
  for (const bytes of [undefined, 'texto', [1, 2], TRES.buffer]) {
    assert.equal((await contarEn(pedir, bytes)).error, -1);
  }
  for (const pagina of [0, -1, 1.5, 2 ** 32 + 1, '1', undefined]) {
    assert.equal((await dibujarEn(pedir, { pagina })).error, -3, `página ${pagina}`);
  }
  for (const ancho of [0, -1, 1.5, 2 ** 32 + 100, undefined]) {
    assert.equal((await dibujarEn(pedir, { ancho })).error, -4, `ancho ${ancho}`);
  }
  await assert.rejects(pedir({ accion: 'borrar' }), TypeError);
});

test('suelta la instancia al pasar de 256 MB y al detenerse el motor', async () => {
  const Original = WebAssembly.Instance;
  let creadas = 0;
  let detener = false;
  WebAssembly.Instance = class {
    constructor(modulo) {
      creadas++;
      const reales = new Original(modulo).exports;
      this.exports = {
        ...reales,
        contar: (...args) => {
          if (detener) throw new WebAssembly.RuntimeError('unreachable');
          return reales.contar(...args);
        },
      };
    }
  };
  try {
    const pedir = await abrirWorker('memoria');
    await contarEn(pedir, TRES);
    await contarEn(pedir, TRES);
    assert.equal(creadas, 1);
    await contarEn(pedir, new Uint8Array(260 * 1024 * 1024));
    assert.equal(creadas, 1);
    await contarEn(pedir, TRES);
    assert.equal(creadas, 2);

    detener = true;
    assert.equal((await contarEn(pedir, TRES)).error, 'motor-detenido');
    detener = false;
    assert.equal((await contarEn(pedir, TRES)).paginas, 3);
    assert.equal(creadas, 3);
  } finally {
    WebAssembly.Instance = Original;
  }
});

test('si el navegador no puede compilar el motor lo dice', async () => {
  const original = WebAssembly.compile;
  WebAssembly.compile = () => Promise.reject(new WebAssembly.CompileError('sin SIMD'));
  try {
    const pedir = await abrirWorker('sin-soporte');
    assert.deepEqual(await contarEn(pedir, TRES), {
      id: 1,
      ok: false,
      error: 'navegador-sin-soporte',
    });
  } finally {
    WebAssembly.compile = original;
  }
});
