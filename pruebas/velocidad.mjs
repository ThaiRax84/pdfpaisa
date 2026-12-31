// Mide cuánto tarda y cuánta memoria ocupa exportar, en Node y en Chrome, con PDF hechos aquí mismo.
// No corre con las demás pruebas porque depende de la computadora:
//   node pruebas/velocidad.mjs [--casos «dos escaneos»,«fotos»] [--veces 5] [--sin-chrome] [--dist dist]
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { isMainThread, parentPort, Worker, workerData } from 'node:worker_threads';
import { RAIZ } from '../herramientas/comun.mjs';
import { abrirChrome } from './chrome.mjs';

const MB = 1024 * 1024;

// También corre dentro de la página: solo puede usar lo que trae adentro.
function crearCasos() {
  const FOTO = 4 * 1024 * 1024;
  const codificar = (texto) => new TextEncoder().encode(texto);

  function unir(partes) {
    const junto = new Uint8Array(partes.reduce((suma, parte) => suma + parte.length, 0));
    let lugar = 0;
    for (const parte of partes) {
      junto.set(parte, lugar);
      lugar += parte.length;
    }
    return junto;
  }

  // Cada objeto es una lista de trozos: texto o bytes.
  function armar(objetos) {
    const partes = [codificar('%PDF-1.7\n')];
    let largo = partes[0].length;
    const lugares = objetos.map((trozos, i) => {
      const lugar = largo;
      for (const trozo of [`${i + 1} 0 obj\n`, ...trozos, '\nendobj\n']) {
        const bytes = typeof trozo === 'string' ? codificar(trozo) : trozo;
        partes.push(bytes);
        largo += bytes.length;
      }
      return `${String(lugar).padStart(10, '0')} 00000 n \n`;
    });
    const total = objetos.length + 1;
    partes.push(codificar(
      `xref\n0 ${total}\n0000000000 65535 f \n${lugares.join('')}` +
        `trailer\n<< /Size ${total} /Root 1 0 R >>\nstartxref\n${largo}\n%%EOF\n`,
    ));
    return unir(partes);
  }

  const arbol = (total, objetos) => {
    const hijos = Array.from({ length: total }, (_, i) => `${3 + objetos * i} 0 R`).join(' ');
    return [
      ['<< /Type /Catalog /Pages 2 0 R >>'],
      [`<< /Type /Pages /Kids [${hijos}] /Count ${total} /MediaBox [0 0 612 792] >>`],
    ];
  };

  function texto(total) {
    const letra = '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>';
    const hojas = Array.from({ length: total }, (_, i) => {
      const renglones = Array.from({ length: 40 }, (_, n) =>
        `(Hoja ${i + 1}, renglon ${n + 1}: lo que dice un contrato cualquiera.) Tj 0 -17 Td`);
      const contenido = `BT /F 11 Tf 60 740 Td ${renglones.join('\n')} ET`;
      return [
        [`<< /Type /Page /Parent 2 0 R /Contents ${4 + 2 * i} 0 R /Resources << /Font << /F ${letra} >> >> >>`],
        [`<< /Length ${contenido.length} >>\nstream\n${contenido}\nendstream`],
      ];
    });
    return armar([...arbol(total, 2), ...hojas.flat()]);
  }

  // Lo comprimido de un JPG parece ruido; ahí un FF abriría una marca.
  const ruido = new Uint8Array(FOTO);
  for (let i = 0, x = 0x2545f491; i < FOTO; i++) {
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    ruido[i] = (x >>> 8) % 255;
  }
  const marco = [
    [0xff, 0xd8, 0xff, 0xc0, 0, 11, 8, 0x0b, 0xb8, 0x0f, 0xa0, 1, 1, 0x11, 0],
    [0xff, 0xda, 0, 8, 1, 1, 0, 0, 0x3f, 0],
  ].flat();
  function foto(numero) {
    const jpg = unir([Uint8Array.from(marco), ruido, Uint8Array.of(0xff, 0xd9)]);
    jpg.fill(numero % 251, marco.length, marco.length + 64);
    return jpg;
  }

  function escaneo(total, primera = 0) {
    const hojas = Array.from({ length: total }, (_, i) => {
      const imagen = 5 + 3 * i;
      const jpg = foto(primera + i);
      const contenido = 'q 612 0 0 792 0 0 cm /Im Do Q';
      return [
        [`<< /Type /Page /Parent 2 0 R /Contents ${imagen - 1} 0 R /Resources << /XObject << /Im ${imagen} 0 R >> >> >>`],
        [`<< /Length ${contenido.length} >>\nstream\n${contenido}\nendstream`],
        [
          '<< /Type /XObject /Subtype /Image /Width 4000 /Height 3000 /ColorSpace /DeviceGray ' +
            `/BitsPerComponent 8 /Filter /DCTDecode /Length ${jpg.length} >>\nstream\n`,
          jpg,
          '\nendstream',
        ],
      ];
    });
    return armar([...arbol(total, 3), ...hojas.flat()]);
  }

  const hojasDe = (archivo, total) =>
    Array.from({ length: total }, (_, i) => ({ archivo, pagina: i + 1, giro: 0 }));
  const una = (hojas) => [{ hojas, inicio: 1, total: hojas.length }];
  // `cada` son los objetos que ocupa una hoja: van seguidos desde el 3.
  const pdf = (bytes, total, cada) => {
    const lista = Array.from({ length: total }, (_, i) => [3 + cada * i, 0]);
    return { tipo: 'pdf', bytes, numeros: new Uint8Array(Uint32Array.from(lista.flat()).buffer) };
  };
  const escaneado = (total, primera) => pdf(escaneo(total, primera), total, 3);
  const dosEscaneos = () => ({
    archivos: [escaneado(25), escaneado(25, 25)],
    salidas: una([...hojasDe(0, 25), ...hojasDe(1, 25)]),
  });
  return {
    texto: () => ({
      archivos: [pdf(texto(1000), 1000, 2), pdf(texto(1000), 1000, 2)],
      salidas: una([...hojasDe(0, 1000), ...hojasDe(1, 1000)]),
    }),
    'dos escaneos': dosEscaneos,
    dividir: () => ({
      archivos: [escaneado(25)],
      salidas: hojasDe(0, 25).map((hoja) => una([hoja])[0]),
    }),
    'dos escaneos con sellos': () => ({
      ...dosEscaneos(),
      numerar: { vertical: 'abajo', horizontal: 'centro', formato: 'pagina', tamano: 12 },
      marca: { texto: 'Borrador', tamano: 48, opacidad: 0.3 },
    }),
    fotos: () => ({
      archivos: Array.from({ length: 30 }, (_, i) => escaneado(1, i)),
      salidas: una(Array.from({ length: 30 }, (_, i) => hojasDe(i, 1)[0])),
    }),
  };
}

// Corre dentro del worker antes que su código: apunta cuánto tarda cada función del motor y cuánta
// memoria le quedó, y lo manda junto con la respuesta. Lo que falta para el total es copiar.
function espiar() {
  const Original = WebAssembly.Instance;
  const medida = { agregar: 0, exportar: 0, total: 0, memoria: 0 };
  let motor;
  WebAssembly.Instance = class {
    constructor(modulo) {
      motor = new Original(modulo).exports;
      this.exports = Object.fromEntries(Object.entries(motor).map(([nombre, pieza]) => {
        const paso = nombre.startsWith('agregar') ? 'agregar' : nombre;
        if (medida[paso] === undefined) return [nombre, pieza];
        return [nombre, (...datos) => {
          const inicio = performance.now();
          const codigo = pieza(...datos);
          medida[paso] += performance.now() - inicio;
          return codigo;
        }];
      }));
    }
  };
  let inicio;
  const escuchar = globalThis.addEventListener;
  globalThis.addEventListener = (evento, atender) =>
    escuchar(evento, (mensaje) => {
      inicio = performance.now();
      atender(mensaje);
    });
  const contestar = globalThis.postMessage;
  globalThis.postMessage = (respuesta, entregados) => {
    medida.total = performance.now() - inicio;
    medida.memoria = motor.memory.buffer.byteLength;
    contestar({ ...respuesta, medida }, entregados);
  };
}

// Desde que se pide hasta que llega la respuesta, con todo y arrancar el worker, como en la mesa.
function cronometrar(worker, pedido, escuchar) {
  return new Promise((listo, fallar) => {
    const inicio = performance.now();
    escuchar(worker, ({ ok, error, salidas, medida }) => {
      const espera = performance.now() - inicio;
      worker.terminate();
      if (!ok) return fallar(new Error(String(error)));
      const pesa = salidas.reduce((suma, salida) => suma + salida.length, 0);
      listo({ espera, salidas: salidas.length, pesa, ...medida });
    });
    worker.postMessage({ id: 1, accion: 'exportar', ...pedido });
  });
}

async function serEnNode() {
  globalThis.addEventListener = (_, atender) => parentPort.on('message', (data) => atender({ data }));
  globalThis.postMessage = (respuesta, entregados) => parentPort.postMessage(respuesta, entregados);
  espiar();
  await import(workerData.motor);
}

function medirEnNode(dist) {
  const casos = crearCasos();
  const motor = pathToFileURL(join(dist, 'motor.mjs')).href;
  const escuchar = (worker, atender) => worker.once('message', atender);
  return {
    async medir(caso, veces) {
      const pedido = casos[caso]();
      const medidas = [];
      for (let i = 0; i < veces; i++) {
        const worker = new Worker(new URL(import.meta.url), { argv: [], workerData: { motor } });
        medidas.push(await cronometrar(worker, pedido, escuchar));
      }
      return medidas;
    },
    cerrar() {},
  };
}

async function medirEnChrome(dist) {
  const servidor = spawn(process.execPath, [join(RAIZ, 'herramientas', 'servir.mjs'), dist], {
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const lineas = createInterface({ input: servidor.stdout });
  const [direccion] = await once(lineas, 'line');
  lineas.on('line', () => {});
  const chrome = await abrirChrome();
  const pestana = await chrome.abrirPagina({ antesDelWorker: `(${espiar})()` });
  await pestana.navegar(direccion);
  await pestana.evaluar(`globalThis.casos = (${crearCasos})(); 0`);
  return {
    medir: (caso, veces) =>
      pestana.evaluar(`(async () => {
        const escuchar = (worker, atender) =>
          worker.addEventListener('message', ({ data }) => atender(data));
        const pedido = casos[${JSON.stringify(caso)}]();
        const medidas = [];
        for (let i = 0; i < ${veces}; i++) {
          const worker = new Worker('/motor.mjs', { type: 'module' });
          medidas.push(await (${cronometrar})(worker, pedido, escuchar));
        }
        return medidas;
      })()`),
    async cerrar() {
      await chrome.cerrar();
      servidor.kill();
    },
  };
}

const mediana = (numeros) => numeros.toSorted((a, b) => a - b)[Math.floor(numeros.length / 2)];

function resumir(medidas) {
  const de = (paso) => Math.round(mediana(medidas.map((medida) => medida[paso])));
  return {
    'primera ms': Math.round(medidas[0].espera),
    'mediana ms': de('espera'),
    'agregar ms': de('agregar'),
    'exportar ms': de('exportar'),
    'copiar ms': de('total') - de('agregar') - de('exportar'),
    'motor MB': Math.round(medidas[0].memoria / MB),
    'salen MB': Math.round(medidas[0].pesa / MB),
  };
}

async function medirTodo() {
  const { values: opciones } = parseArgs({
    options: {
      casos: { type: 'string', default: Object.keys(crearCasos()).join(',') },
      veces: { type: 'string', default: '5' },
      'sin-chrome': { type: 'boolean', default: false },
      dist: { type: 'string', default: join(RAIZ, 'dist') },
    },
  });
  const dist = resolve(opciones.dist);
  const lugares = { Node: medirEnNode, ...(!opciones['sin-chrome'] && { Chrome: medirEnChrome }) };
  const tabla = {};
  for (const [lugar, abrir] of Object.entries(lugares)) {
    const banco = await abrir(dist);
    try {
      for (const caso of opciones.casos.split(',')) {
        tabla[`${caso} · ${lugar}`] = resumir(await banco.medir(caso, Number(opciones.veces)));
      }
    } finally {
      await banco.cerrar();
    }
  }
  console.table(tabla);
}

await (isMainThread ? medirTodo() : serEnNode());
