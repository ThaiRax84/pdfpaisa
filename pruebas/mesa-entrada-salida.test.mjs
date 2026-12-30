// Reconocer archivos por sus bytes, medidas de imagen, nombres y descargas.
import assert from 'node:assert/strict';
import { afterEach, mock, test } from 'node:test';
import { paraMotor, reconocer, tipoDe } from '../web/mesa/entrada.mjs';
import { anchoAPpp, descargar, nombreDeSalida, nombreLimpio } from '../web/mesa/salida.mjs';

const latin = (texto) => Uint8Array.from(texto, (letra) => letra.charCodeAt(0));
const unir = (...partes) => Uint8Array.from(partes.flatMap((parte) => [...parte]));
const be32 = (n) => [n >>> 24, (n >>> 16) & 255, (n >>> 8) & 255, n & 255];
const le = (n, bytes) => Array.from({ length: bytes }, (_, i) => (n >>> (8 * i)) & 255);

const png = (ancho, alto) =>
  unir([0x89], latin('PNG\r\n\x1a\n'), be32(13), latin('IHDR'), be32(ancho), be32(alto), [8, 6]);
const webp = (trozo, datos) =>
  unir(latin('RIFF'), le(100, 4), latin('WEBP'), latin(trozo), le(datos.length, 4), datos);
const conPerdida = (ancho, alto) =>
  webp('VP8 ', unir([0, 0, 0, 0x9d, 0x01, 0x2a], le(ancho, 2), le(alto, 2), [0, 0]));
const sinPerdida = (ancho, alto) =>
  webp('VP8L', unir([0x2f], le((ancho - 1) | ((alto - 1) << 14), 4)));
const extendido = (ancho, alto) =>
  webp('VP8X', unir([0, 0, 0, 0], le(ancho - 1, 3), le(alto - 1, 3), [0]));

const caja = (tipo, ...contenido) => {
  const cuerpo = unir(...contenido);
  return unir(be32(8 + cuerpo.length), latin(tipo), cuerpo);
};
const ispe = (ancho, alto) => caja('ispe', be32(0), be32(ancho), be32(alto));
const heic = (...medidas) =>
  unir(
    caja('ftyp', latin('heic'), be32(0), latin('mif1')),
    caja('meta', be32(0), caja('hdlr', be32(0)), caja('iprp', caja('ipco', ...medidas))),
  );

const abiertas = [];
let puedeAbrir = true;
globalThis.createImageBitmap = async (blob) => {
  abiertas.push(blob);
  if (!puedeAbrir) throw new DOMException('no se puede decodificar', 'InvalidStateError');
  return { close: () => abiertas.push('cerrada') };
};
afterEach(() => {
  abiertas.length = 0;
  puedeAbrir = true;
});

test('el tipo sale de los primeros bytes', () => {
  const casos = [
    [latin('%PDF-1.7\n'), 'pdf'],
    [latin(`${'x'.repeat(1000)}%PDF-1.4`), 'pdf'],
    [latin(`${'x'.repeat(1020)}%PDF-1.4`), null],
    [unir([0xff, 0xd8, 0xff, 0xfe], latin('%PDF-')), 'jpg'],
    [png(1, 1), 'png'],
    [conPerdida(1, 1), 'webp'],
    [heic(ispe(1, 1)), 'heic'],
    [caja('ftyp', latin('mif1'), be32(0)), 'heic'],
    [caja('ftyp', latin('isom'), be32(0)), null],
    [latin('RIFF0000WAVE'), null],
    [latin('GIF89a'), null],
    [new Uint8Array(), null],
  ];
  for (const [bytes, tipo] of casos) assert.equal(tipoDe(bytes), tipo, String(bytes.slice(0, 12)));
});

test('PDF y JPG pasan sin decodificar', async () => {
  for (const [tipo, bytes] of [['pdf', latin('%PDF-')], ['jpg', Uint8Array.of(0xff, 0xd8, 0xff)]]) {
    assert.deepEqual(await reconocer(bytes), { ok: true, tipo });
    assert.deepEqual(await paraMotor({ tipo, bytes }), { ok: true, archivo: { tipo, bytes } });
  }
  assert.equal(abiertas.length, 0);
});

test('solo las fotos sin transparencia pasan a JPG', async () => {
  const pedidos = [];
  globalThis.OffscreenCanvas = class {
    getContext = () => ({
      drawImage: () => {},
      getImageData: () => ({ data: new Uint8ClampedArray(4) }),
    });
    convertToBlob = async (opciones) => {
      pedidos.push(opciones);
      return new Blob([Uint8Array.of(0xff, 0xd8, 0xff)]);
    };
  };
  const foto = conPerdida(8, 8).subarray(12);
  const con = (banderas, ...trozos) =>
    unir(latin('RIFF'), le(100, 4), latin('WEBP'), latin('VP8X'), le(10, 4), [banderas, 0, 0, 0],
      le(7, 3), le(7, 3), ...trozos);
  const cuadro = unir(latin('ANMF'), le(16 + foto.length, 4), new Uint8Array(16), foto);
  const auxiliar = (clase) => caja('auxC', be32(0), latin(`${clase}\0`));
  const casos = [
    ['heic', heic(ispe(8, 8)), 'jpg'],
    ['heic', heic(ispe(8, 8), auxiliar('urn:mpeg:hevc:2015:auxid:2')), 'jpg'],
    ['heic', heic(ispe(8, 8), auxiliar('urn:mpeg:hevc:2015:auxid:1')), 'pixeles'],
    ['heic', heic(ispe(8, 8), auxiliar('urn:mpeg:mpegB:cicp:systems:auxiliary:alpha')), 'pixeles'],
    ['webp', conPerdida(8, 8), 'jpg'],
    ['webp', con(0x08, unir(latin('ICCP'), le(3, 4), [1, 2, 3, 0]), foto), 'jpg'],
    ['webp', con(0x02, cuadro), 'jpg'],
    ['webp', con(0x10, unir(latin('ALPH'), le(2, 4), [0, 0]), foto), 'pixeles'],
    ['webp', con(0, sinPerdida(8, 8).subarray(12)), 'pixeles'],
    ['webp', sinPerdida(8, 8), 'pixeles'],
    ['png', png(8, 8), 'pixeles'],
  ];
  for (const [i, [tipo, bytes, esperado]] of casos.entries()) {
    const { archivo } = await paraMotor({ tipo, bytes });
    assert.equal(archivo.tipo, esperado, `caso ${i}`);
  }
  delete globalThis.OffscreenCanvas;
  assert.equal(pedidos.length, 5);
  assert.deepEqual(pedidos[0], { type: 'image/jpeg', quality: 0.92 });
});

test('el tope de 100 megapíxeles se lee antes de abrir', async () => {
  for (const hacer of [png, conPerdida, sinPerdida, extendido, (a, al) => heic(ispe(a, al))]) {
    assert.deepEqual(await reconocer(hacer(10_000, 10_000)), {
      ok: true,
      tipo: tipoDe(hacer(1, 1)),
    });
    assert.deepEqual(abiertas.slice(1), ['cerrada'], 'el mapa se suelta');
    abiertas.length = 0;
    assert.deepEqual(await reconocer(hacer(10_000, 10_001)), { ok: false, error: -4 });
    assert.equal(abiertas.length, 0);
  }
});

test('las tres formas de WebP y las miniaturas de HEIC', async () => {
  const enormes = [
    sinPerdida(16_384, 16_384),
    extendido(2 ** 24, 2 ** 24),
    conPerdida(16_000, 16_000),
    heic(ispe(160, 120), ispe(12_000, 9_000), ispe(512, 512)),
  ];
  for (const bytes of enormes) assert.equal((await reconocer(bytes)).error, -4);
  assert.equal(abiertas.length, 0);
});

test('sin medida legible no se abre: -8', async () => {
  const malos = [
    png(0, 10),
    png(10, 10).slice(0, 20),
    unir(png(1, 1).slice(0, 12), latin('XXXX'), be32(1), be32(1)),
    conPerdida(10, 10).slice(0, 25),
    webp('VP8 ', new Uint8Array(12)),
    webp('ALPH', new Uint8Array(12)),
    webp('VP8L', new Uint8Array(12)),
    heic(),
    heic(ispe(100, 100)).slice(0, -6),
    unir(heic(), be32(4), latin('meta')),
    unir(caja('ftyp', latin('heic')), be32(1), latin('meta'), new Uint8Array(4)),
  ];
  for (const [i, bytes] of malos.entries()) {
    assert.deepEqual(await reconocer(bytes), { ok: false, error: -8 }, `caso ${i}`);
  }
  assert.equal(abiertas.length, 0);
});

test('si el navegador no puede con la imagen, el error lo dice', async () => {
  mock.method(console, 'error', () => {});
  puedeAbrir = false;
  assert.deepEqual(await reconocer(heic(ispe(10, 10))), { ok: false, error: 'sin-heic' });
  assert.deepEqual(await reconocer(png(10, 10)), { ok: false, error: -8 });
  assert.equal(console.error.mock.callCount(), 2);
  console.error.mock.restore();
});

test('el ancho sale de los puntos por pulgada', () => {
  const carta = { ancho: 612, alto: 792 };
  assert.deepEqual([100, 150, 300].map((ppp) => anchoAPpp(carta, ppp)), [850, 1275, 2550]);
  assert.equal(anchoAPpp({ ancho: 595.28, alto: 841.89 }, 300), 2480);
  assert.equal(anchoAPpp({ ancho: 1, alto: 1 }, 100), 1);
});

test('si pasa de 12 megapíxeles se achica hasta caber', () => {
  const medidas = [
    [2000, 2000],
    [612, 792],
    // Proporción carta: el alto redondeado hacia arriba se pasa del tope por poco.
    [2448, 3168],
    [3370, 2384],
    [14_400, 14_400],
    [14_400, 3],
    [3, 14_400],
    [1, 14_400],
    [1000.5, 7000.25],
  ];
  for (const [ancho, alto] of medidas) {
    for (const ppp of [100, 150, 300]) {
      const pixeles = anchoAPpp({ ancho, alto }, ppp);
      // La misma cuenta que hace el motor para el alto.
      const altura = Math.max(1, Math.round((alto * pixeles) / ancho));
      assert.ok(pixeles >= 1 && pixeles <= 65_535, `${ancho}x${alto} ${ppp}`);
      assert.ok(altura <= 65_535 && pixeles * altura <= 12_000_000, `${ancho}x${alto} ${ppp}`);
      assert.ok(pixeles <= Math.round((ancho * ppp) / 72) || pixeles === 1);
    }
  }
  assert.equal(anchoAPpp({ ancho: 2000, alto: 2000 }, 300), 3464);
  assert.equal(anchoAPpp({ ancho: 2448, alto: 3168 }, 150), 3044);
});

test('nombres limpios', () => {
  const casos = [
    ['informe.PDF', 'informe'],
    ['foto.de.playa.jpeg', 'foto.de.playa'],
    ['../../etc/passwd', 'etc passwd'],
    ['a<b>:c"d|e?f*g\\h.pdf', 'a b c d e f g h'],
    ['uno\u0000dos\ntres\u202Efdp.exe', 'uno dos tres fdp.exe'],
    ['  ..oculto..  ', 'oculto'],
    ['año, «ñandú» 🌵.pdf', 'año, «ñandú» 🌵'],
    ['...', 'documento'],
    ['.pdf', 'documento'],
    ['', 'documento'],
    ['🌵'.repeat(150), '🌵'.repeat(100)],
    [`${'a'.repeat(99)} b`, 'a'.repeat(99)],
  ];
  for (const [entrada, limpio] of casos) assert.equal(nombreLimpio(entrada), limpio, entrada);
});

test('nombres de salida numerados con ceros solo cuando hay varias', () => {
  assert.equal(nombreDeSalida('informe.pdf', 'pdf'), 'informe.pdf');
  assert.equal(nombreDeSalida('informe.pdf', 'pdf', 2, 12), 'informe-02.pdf');
  assert.equal(nombreDeSalida('informe.pdf', 'jpg', 100, 100), 'informe-100.jpg');
});

test('descargar usa una dirección blob: y la revoca', async () => {
  mock.timers.enable({ apis: ['setTimeout'] });
  const creadas = [];
  mock.method(URL, 'createObjectURL', (blob) => `blob:${creadas.push(blob)}`);
  mock.method(URL, 'revokeObjectURL', () => {});
  const liga = { click: mock.fn() };
  globalThis.document = { createElement: () => liga };

  descargar(latin('%PDF-'), 'a.pdf');
  assert.deepEqual([liga.href, liga.download, liga.click.mock.callCount()], ['blob:1', 'a.pdf', 1]);
  assert.equal(creadas[0].type, 'application/pdf');
  assert.equal(await creadas[0].text(), '%PDF-');
  assert.equal(URL.revokeObjectURL.mock.callCount(), 0);
  mock.timers.tick(60_000);
  assert.deepEqual(URL.revokeObjectURL.mock.calls[0].arguments, ['blob:1']);

  descargar(new Uint8Array(), 'todo.zip');
  assert.equal(creadas[1].type, 'application/zip');
  mock.restoreAll();
  mock.timers.reset();
  delete globalThis.document;
});
