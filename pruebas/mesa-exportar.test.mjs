// Exportar y empacar por el worker, con el motor real, y la promesa: lo quitado no se puede
// recuperar de los bytes que salen. Pide dist/ ya construido.
import assert from 'node:assert/strict';
import { join } from 'node:path';
import { after, test } from 'node:test';
import { pathToFileURL } from 'node:url';
import { deflateSync } from 'node:zlib';
import { RAIZ } from '../herramientas/comun.mjs';
import { dentroDelZip, paginasDe, sellosDe, todoLoQueDice } from './leer.mjs';
import { armarPdf, flujo, pdfDePaginas } from './telefono/pdf.mjs';

const Original = WebAssembly.Instance;
let motor;
WebAssembly.Instance = class {
  constructor(modulo) {
    motor = new Original(modulo);
    this.exports = motor.exports;
  }
};
after(() => (WebAssembly.Instance = Original));

let oyente;
const esperas = new Map();
globalThis.addEventListener = (_, funcion) => (oyente = funcion);
globalThis.postMessage = ({ id, ...respuesta }) => esperas.get(id)(respuesta);
await import(pathToFileURL(join(RAIZ, 'dist', 'motor.mjs')).href);
let ultimo = 0;
const pedir = (pedido) =>
  new Promise((listo) => {
    esperas.set(++ultimo, listo);
    // Como `postMessage`: el worker se queda con una copia suya, y puede soltarla.
    oyente({ data: structuredClone({ id: ultimo, ...pedido }) });
  });

const latin = (bytes) => Buffer.from(bytes).toString('latin1');
const pdf = (bytes) => ({ tipo: 'pdf', bytes });
const hoja = (archivo, pagina, giro = 0) => ({ archivo, pagina, giro });
const salida = (hojas, inicio = 1, total = hojas.length) => ({ hojas, inicio, total });
// Como la mesa: las hojas de cada PDF son las que encontró el que dibuja al abrirlo.
const conSusHojas = async (archivo) => {
  if (archivo.tipo !== 'pdf') return archivo;
  const { numeros } = await pedir({ accion: 'abrir', archivo: 'prueba', bytes: archivo.bytes });
  return { ...archivo, numeros };
};
const exportar = async (archivos, salidas, sellos) => {
  const listos = [];
  for (const archivo of archivos) listos.push(await conSusHojas(archivo));
  return pedir({ accion: 'exportar', archivos: listos, salidas, ...sellos });
};
const NUMERAR = { vertical: 'abajo', horizontal: 'derecha', formato: 'pagina', tamano: 12 };

// El motor de dibujo lo abre y pinta lo demás de la hoja.
const conContenido = (contenido, campo) =>
  armarPdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents 4 0 R /Annots [${campo}] >>`,
    contenido,
  ]);

// Un JPG de 2 x 1 que el motor acepta: lo comprimido no se decodifica al armar.
const segmento = (codigo, datos) =>
  Buffer.concat([Buffer.from([0xff, codigo, 0, datos.length + 2]), Buffer.from(datos, 'latin1')]);
const fotoDe = (comprimido, ...extras) =>
  new Uint8Array(
    Buffer.concat([
      Buffer.from([0xff, 0xd8]),
      ...extras,
      segmento(0xc0, '\x08\0\x01\0\x02\x01\x01\x11\0'),
      segmento(0xda, '\x01\x01\0\0?\0'),
      comprimido,
      Buffer.from([0xff, 0xd9]),
      Buffer.from('SECRETO-PEGADO-AL-FINAL'),
    ]),
  );
const foto = (...extras) => fotoDe(Buffer.from([0x12, 0x34]), ...extras);
const EXIF = segmento(0xe1, 'Exif\0\0SECRETO-GPS');
const MINIATURA = segmento(0xe0, 'JFIF\0\x01\x01\0\0\x01\0\x01\x05\x01SECRETO-MINIAT');

const DOS = pdfDePaginas([[612, 792], [200, 100]]);

test('arma cada salida con sus hojas y la numeración que trae', async () => {
  const pixeles = { tipo: 'pixeles', bytes: new Uint8Array(4 * 6).fill(255), ancho: 3, alto: 2 };
  const archivos = [pixeles, pdf(DOS), { tipo: 'jpg', bytes: foto(EXIF) }];
  const salidas = [salida([hoja(0, 1), hoja(1, 2, 90)], 3, 6), salida([hoja(2, 1), hoja(1, 1)], 5, 6)];
  const marca = { texto: 'Borrador ñ', tamano: 40, opacidad: 0.5 };
  const hecho = await exportar(archivos, salidas, { numerar: NUMERAR, marca });
  assert.equal(hecho.ok, true, String(hecho.error));
  assert.equal(hecho.formularios, false);
  assert.deepEqual([hecho.dudas, hecho.camposSinDibujo], [false, 0]);
  assert.deepEqual(hecho.salidas.map(paginasDe), [2, 2]);
  assert.deepEqual(hecho.salidas.map((bytes) => sellosDe(bytes).sort()), [
    ['Borrador ñ', 'Borrador ñ', 'Página 3 de 6', 'Página 4 de 6'],
    ['Borrador ñ', 'Borrador ñ', 'Página 5 de 6', 'Página 6 de 6'],
  ]);
  assert.match(todoLoQueDice(hecho.salidas[0]), /\/Rotate 90/);

  const otra = await exportar(archivos, salidas);
  assert.deepEqual(otra.salidas.map(sellosDe), [[], []], 'nada queda de la anterior');
});

test('el mismo archivo en varias salidas sale en cada una como si fuera la única', async () => {
  const salidas = [
    salida([hoja(0, 1), hoja(1, 2), hoja(0, 1, 90)]),
    salida([hoja(1, 1)]),
    salida([hoja(0, 2), hoja(0, 1), hoja(0, 1)]),
  ];
  const archivos = [pdf(documentoConSecretos()), pdf(DOS)];
  const juntas = await exportar(archivos, salidas);
  assert.equal(juntas.salidas.length, 3);
  for (const [i, una] of salidas.entries()) {
    const sola = await exportar(archivos, [una]);
    assert.deepEqual(juntas.salidas[i], sola.salidas[0], `salida ${i}`);
  }
});

test('si una salida falla no se entrega ninguna', async () => {
  const salidas = [salida([hoja(0, 1)]), salida([hoja(0, 3)]), salida([hoja(0, 2)])];
  assert.deepEqual(await exportar([pdf(DOS)], salidas), { ok: false, error: -3 });
});

test('lo que recibe el worker se suelta en cuanto lo tiene el motor', async () => {
  const bytes = DOS.slice();
  const { numeros } = await conSusHojas(pdf(bytes));
  const archivos = [{ ...pdf(bytes), numeros }, { ...pdf(bytes), numeros }];
  const hecho = new Promise((listo) => esperas.set(++ultimo, listo));
  oyente({ data: { id: ultimo, accion: 'exportar', archivos, salidas: [salida([hoja(1, 2)])] } });
  assert.equal((await hecho).ok, true);
  assert.equal(bytes.buffer.byteLength, 0);
});

test('unir dos escaneos no ocupa más de tres veces lo que pesan', async () => {
  const ruido = latin(fotoDe(Buffer.alloc(1024 * 1024, 0x55)));
  const escaneo = armarPdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R 5 0 R 7 0 R 9 0 R] /Count 4 /MediaBox [0 0 612 792] >>',
    ...Array.from({ length: 4 }, (_, i) => [
      `<< /Type /Page /Parent 2 0 R /Contents 11 0 R
        /Resources << /XObject << /Im ${4 + 2 * i} 0 R >> >> >>`,
      flujo(ruido, '/Subtype /Image /Filter /DCTDecode'),
    ]).flat(),
    flujo('/Im Do'),
  ]);
  const hojas = [0, 1].flatMap((archivo) => [1, 2, 3, 4].map((pagina) => hoja(archivo, pagina)));
  const { salidas } = await exportar([pdf(escaneo), pdf(escaneo)], [salida(hojas)]);
  assert.ok(salidas[0].length > 8 * 1024 * 1024);
  const veces = motor.exports.memory.buffer.byteLength / (2 * escaneo.length);
  assert.ok(veces < 3, `ocupó ${veces.toFixed(2)} veces`);
});

test('un acento suelto se escribe igual que la letra completa', async () => {
  const marca = { texto: 'n\u0303andu\u0301', tamano: 40, opacidad: 0.5 };
  const { salidas } = await exportar([pdf(DOS)], [salida([hoja(0, 1)])], { marca });
  assert.deepEqual(sellosDe(salidas[0]), ['ñandú']);
});

test('con el árbol dañado, cada hoja que se ve es la que se descarga', async () => {
  const lado = (n) => 100 + 10 * n;
  const de = (n, claves) => `<< ${claves} /MediaBox [0 0 ${lado(n)} 100] /Contents ${n + 4} 0 R >>`;
  const danado = armarPdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [99 0 R 3 0 R 3 0 R null 4 0 R 6 0 R 5 0 R 7 0 R] /Count 7 >>',
    de(3, '/Type /Page'),
    de(4, '/Type /Pagina'),
    de(5, ''),
    '<< /Type /Pages /Parent 2 0 R /Kids [2 0 R 3 0 R] >>',
    flujo('0 0 30 30 re f'),
    flujo('0 0 40 40 re f'),
    flujo('0 0 50 50 re f'),
  ]);
  const dibujar = (bytes, pagina) => pedir({ accion: 'dibujar', bytes, pagina, ancho: 90 });
  const { paginas } = await pedir({ accion: 'abrir', archivo: 'prueba', bytes: danado });
  assert.equal(paginas, 4);
  for (const pagina of [1, 2, 3]) {
    const hecho = await exportar([pdf(danado)], [salida([hoja(0, pagina)])]);
    assert.equal(hecho.ok, true, `hoja ${pagina}: ${hecho.error}`);
    const { imagen, ...medida } = await dibujar(danado, pagina);
    const { imagen: descargada, ...suMedida } = await dibujar(hecho.salidas[0], 1);
    assert.deepEqual(suMedida, medida);
    assert.ok(Buffer.from(imagen).equals(Buffer.from(descargada)), `hoja ${pagina}`);
    assert.ok(imagen.some((tono) => tono === 0), 'la hoja no está en blanco');
  }
  // La última es un flujo que está entre las hojas: no sale nada en su lugar.
  const queNoEs = await exportar([pdf(danado)], [salida([hoja(0, 4)])]);
  assert.deepEqual(queNoEs, { ok: false, error: -3 });
});

test('cada error llega con su código y el archivo que fue', async () => {
  const con = (cambio) => exportar([pdf(DOS)], [salida([hoja(0, 1)])], cambio);
  const cerrado = armarPdf(
    ['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [] /Count 0 >>'],
    '/Encrypt << /Filter /Standard >> ',
  );
  const basura = Uint8Array.of(1, 2, 3);
  const sinRevisar = (bytes, lista) => {
    const numeros = lista && new Uint8Array(Uint32Array.from(lista).buffer);
    const archivos = [{ ...pdf(bytes), numeros }];
    return pedir({ accion: 'exportar', archivos, salidas: [salida([hoja(0, 1)])] });
  };
  const marca = (texto) => ({ marca: { texto, tamano: 40, opacidad: 0.5 } });
  const casos = [
    [exportar([pdf(DOS), pdf(cerrado)], [salida([hoja(0, 1)])]), -2, 1],
    [exportar([pdf(basura)], [salida([hoja(0, 1)])]), -1, 0],
    [exportar([{ tipo: 'jpg', bytes: basura }], [salida([hoja(0, 1)])]), -8, 0],
    [exportar([pdf(DOS)], [salida([hoja(1, 1)])]), -3, 1],
    ...[[0, 0], [0, 1.5], [0, 1, 45]].map((mala) => [
      exportar([pdf(DOS)], [salida([hoja(...mala)])]),
      -3,
      0,
    ]),
    [exportar([pdf(DOS)], [salida([hoja(0, 3)])]), -3],
    [exportar([pdf(DOS)], [salida([])]), -7],
    [exportar([pdf(DOS)], []), -7],
    ...[[-1, 1], [1.5, 1], [1, 2 ** 32], ['1', 1], [undefined, 1]].map(([inicio, total]) => [
      exportar([pdf(DOS)], [{ hojas: [hoja(0, 1)], inicio, total }]),
      -4,
    ]),
    [con({ numerar: { ...NUMERAR, vertical: 'medio' } }), -4],
    [con({ numerar: { ...NUMERAR, tamano: 100 } }), -4],
    [sinRevisar(DOS), -7, 0],
    [sinRevisar(DOS, [99, 0]), -3],
    [sinRevisar(DOS, [3]), -3, 0],
    [con(marca('')), -6],
    [con(marca('🌵')), -6],
  ];
  for (const [i, [pedido, error, archivo]] of casos.entries()) {
    const esperado = { ok: false, error, ...(archivo !== undefined && { archivo }) };
    assert.deepEqual(await pedido, esperado, `caso ${i}`);
  }
});

test('empacar guarda cada nombre y su contenido', async () => {
  const archivos = [
    { nombre: 'año.pdf', bytes: Uint8Array.of(1, 2, 3) },
    { nombre: 'b.jpg', bytes: new Uint8Array() },
    { nombre: '../b.jpg', bytes: Uint8Array.of(4) },
  ];
  const { ok, bytes } = await pedir({ accion: 'empacar', archivos });
  assert.equal(ok, true);
  const nombres = dentroDelZip(bytes);
  assert.deepEqual(nombres.slice(0, 2), [['año.pdf', [1, 2, 3]], ['b.jpg', []]]);
  assert.doesNotMatch(nombres[2][0], /\.\.|\//);
});

// Dos hojas que comparten todo lo que un PDF puede compartir. Lo que dice SECRETO es de la segunda
// o son datos ocultos; lo que dice VISIBLE es lo que se ve en la primera.
function documentoConSecretos() {
  const imagen = (datos, extra = '') =>
    `<< /Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 ${extra}/Length ${datos.length} >>\nstream\n${datos}\nendstream`;
  const forma = (contenido) =>
    `<< /Type /XObject /Subtype /Form /BBox [0 0 90 20] /Length ${contenido.length} >>\nstream\n${contenido}\nendstream`;
  const comprimido = latin(deflateSync(Buffer.from('BT (SECRETO-TEXTO) Tj ET /Im2 Do /Fm2 Do')));
  const pixeles = latin(deflateSync(Buffer.from('SECRETO-IMAGEN')));
  return armarPdf(
    [
      `<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [10 0 R] /XFA (SECRETO-XFA) >>
        /Outlines 14 0 R /Metadata 16 0 R /OpenAction << /S /JavaScript /JS (SECRETO-GUION) >>
        /Names << /Dests << /Names [(SECRETO-DESTINO) [4 0 R /Fit]] >>
          /EmbeddedFiles << /Names [(a) << /EF << /F 22 0 R >> >>] >> >>
        /PageLabels << /Nums [0 << /P (SECRETO-ETIQUETA) >>] >> >>`,
      '<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 300 300] /Resources 5 0 R >>',
      `<< /Type /Page /Parent 2 0 R /Contents 6 0 R /Annots [11 0 R 13 0 R 17 0 R 18 0 R]
        /PieceInfo << /X << /Private (SECRETO-PIEZA) >> >> /Thumb 9 0 R /B [19 0 R] >>`,
      '<< /Type /Page /Parent 2 0 R /Contents 7 0 R /Annots [12 0 R] >>',
      `<< /XObject << /Im1 8 0 R /Im2 9 0 R /Fm1 20 0 R /Fm2 21 0 R >>
        /Properties << /P1 << /Title (SECRETO-PROPIEDAD) >> >> >>`,
      flujo('BT (VISIBLE-TEXTO) Tj ET /Im1 Do /Fm1 Do'),
      `<< /Filter /FlateDecode /Length ${comprimido.length} >>\nstream\n${comprimido}\nendstream`,
      imagen(latin(foto(MINIATURA, EXIF)), '/Filter /DCTDecode /Metadata 16 0 R '),
      imagen(pixeles, '/Filter /FlateDecode '),
      `<< /FT /Tx /T (SECRETO-NOMBRE-DE-CAMPO) /V (SECRETO-VALOR) /Kids [11 0 R 12 0 R] >>`,
      '<< /Type /Annot /Subtype /Widget /Parent 10 0 R /Rect [10 10 100 30] /P 3 0 R /AP << /N 15 0 R >> >>',
      '<< /Type /Annot /Subtype /Widget /Parent 10 0 R /Rect [10 10 100 30] /P 4 0 R /AP << /N 21 0 R >> >>',
      '<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest [4 0 R /Fit] /Contents (SECRETO-LIGA) >>',
      '<< /First 23 0 R /Last 23 0 R /Count 1 >>',
      forma('BT (VISIBLE-CAMPO) Tj ET'),
      `<< /Type /Metadata /Length 13 >>\nstream\n<SECRETO-XMP>\nendstream`,
      '<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest (SECRETO-DESTINO) >>',
      `<< /Type /Annot /Subtype /Text /Rect [0 0 9 9] /T (SECRETO-AUTOR) /M (SECRETO-FECHA)
        /Contents (VISIBLE-NOTA) /IRT 12 0 R >>`,
      '<< /T 24 0 R /P 4 0 R /N 19 0 R /V 19 0 R >>',
      forma('BT (VISIBLE-FORMA) Tj ET'),
      forma('BT (SECRETO-FORMA) Tj ET'),
      flujo('SECRETO-ADJUNTO'),
      '<< /Title (SECRETO-MARCADOR) /Parent 14 0 R /Dest [4 0 R /Fit] >>',
      '<< /F 19 0 R /I << /Title (SECRETO-HILO) >> >>',
      '<< /Author (SECRETO-PERSONA) /Producer (SECRETO-PROGRAMA) >>',
    ],
    '/Info 25 0 R ',
  );
}

const marcas = (texto, cual) => [...new Set(texto.match(new RegExp(`${cual}-[A-Z-]+`, 'g')))].sort();

test('avisa de lo que no se pudo leer y de los campos que no traen dibujo', async () => {
  const campo = '<< /Subtype /Widget /FT /Tx /V (hola) /Rect [1 1 8 8] >>';
  const bueno = conContenido(flujo('0 0 9 9 re f'), campo);
  const roto = conContenido(flujo('no es zlib', '/Filter /FlateDecode'), '');
  const avisos = async (...bytes) => {
    const hojas = bytes.map((_, i) => hoja(i, 1));
    const hecho = await exportar(bytes.map(pdf), [salida(hojas)]);
    return [hecho.dudas, hecho.camposSinDibujo];
  };
  assert.deepEqual(await avisos(bueno), [false, 1]);
  assert.deepEqual(await avisos(roto), [true, 0]);
  assert.deepEqual(await avisos(bueno, roto, bueno), [true, 2]);
});

test('lo quitado y los datos ocultos no están en ningún byte de lo que sale', async () => {
  const original = documentoConSecretos();
  const secretos = marcas(todoLoQueDice(original), 'SECRETO');
  // Si la búsqueda no los viera en el original, no probaría nada al no verlos en la salida.
  assert.equal(secretos.length, 23, secretos.join(' '));

  const sellos = { numerar: NUMERAR, marca: { texto: 'Copia', tamano: 40, opacidad: 0.3 } };
  for (const ajustes of [undefined, sellos]) {
    const hecho = await exportar([pdf(original)], [salida([hoja(0, 1)])], ajustes);
    assert.equal(hecho.ok, true, String(hecho.error));
    assert.equal(hecho.formularios, true);
    const dicho = todoLoQueDice(hecho.salidas[0]);
    assert.deepEqual(marcas(dicho, 'SECRETO'), []);
    assert.deepEqual(marcas(dicho, 'VISIBLE'), [
      'VISIBLE-CAMPO', 'VISIBLE-FORMA', 'VISIBLE-NOTA', 'VISIBLE-TEXTO',
    ]);
    assert.equal(paginasDe(hecho.salidas[0]), 1);
  }
});

test('una foto suelta sale sin su ubicación, su miniatura ni lo pegado al final', async () => {
  const jpg = foto(MINIATURA, EXIF);
  assert.equal(marcas(latin(jpg), 'SECRETO').length, 3);
  const { salidas } = await exportar([{ tipo: 'jpg', bytes: jpg }], [salida([hoja(0, 1)])]);
  assert.deepEqual(marcas(todoLoQueDice(salidas[0]), 'SECRETO'), []);
});
