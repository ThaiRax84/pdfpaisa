// Compara cada PDF de una carpeta antes y después de pasar por el motor, dibujado con el mismo motor.
// No corre con las demás pruebas porque los PDF no van en el repositorio:
//   node pruebas/fidelidad.mjs <carpeta> [--marca] [--hojas 12] [--resultado comparado.json]
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { isMainThread, parentPort, Worker, workerData } from 'node:worker_threads';

const HILOS = 4;
const LIMITE = 60_000;
const ANCHO = 240;
const CAMBIO_VISIBLE = 24;
const MARCA_CASI_INVISIBLE = { marca: { texto: '.', tamano: 8, opacidad: 0.05 } };

function comparar(a, b) {
  if (a.ok !== b.ok) return { dibujo: [a.error ?? 'bien', b.error ?? 'bien'] };
  if (!a.ok) return null;
  if (a.ancho !== b.ancho || a.alto !== b.alto) {
    return { medida: `${a.ancho}x${a.alto} ${b.ancho}x${b.alto}` };
  }
  let distintos = 0;
  let mayor = 0;
  for (let i = 0; i < a.imagen.length; i += 4) {
    let cambio = 0;
    for (let c = i; c < i + 3; c++) cambio = Math.max(cambio, Math.abs(a.imagen[c] - b.imagen[c]));
    if (cambio > CAMBIO_VISIBLE) distintos++;
    mayor = Math.max(mayor, cambio);
  }
  return distintos ? { distintos, mayor } : null;
}

async function atender() {
  const { tope, sellos } = workerData;
  const esperas = new Map();
  let oyente;
  globalThis.addEventListener = (_, funcion) => (oyente = funcion);
  globalThis.postMessage = ({ id, ...respuesta }) => esperas.get(id)(respuesta);
  console.error = () => {};
  await import('../dist/motor.mjs');
  const pedir = (pedido) =>
    new Promise((listo) => {
      const id = esperas.size;
      esperas.set(id, listo);
      oyente({ data: structuredClone({ id, ...pedido }) });
    });

  async function exportar({ bytes, numeros }, paginas) {
    const inicio = performance.now();
    const hecho = await pedir({
      accion: 'exportar',
      archivos: [{ tipo: 'pdf', bytes, numeros }],
      salidas: [
        {
          hojas: paginas.map((pagina) => ({ archivo: 0, pagina, giro: 0 })),
          inicio: 1,
          total: paginas.length,
        },
      ],
      ...sellos,
    });
    const ms = Math.round(performance.now() - inicio);
    if (!hecho.ok) return { ms, exportar: hecho.error };
    const { salidas: [salida], dudas, camposSinDibujo } = hecho;
    const otro = await pedir({ accion: 'abrir', archivo: 2, bytes: salida });
    if (!otro.ok) return { ms, reabrir: otro.error };
    if (otro.paginas !== paginas.length) return { ms, cuenta: otro.paginas };
    const cambios = [];
    for (const [i, pagina] of paginas.entries()) {
      const antes = await pedir({ accion: 'dibujar', archivo: 1, pagina, ancho: ANCHO });
      const queda = await pedir({ accion: 'dibujar', archivo: 2, pagina: i + 1, ancho: ANCHO });
      const cambio = comparar(antes, queda);
      if (cambio) cambios.push({ pagina, ...cambio });
    }
    return { ms, peso: [bytes.length, salida.length], dudas, camposSinDibujo, cambios };
  }

  parentPort.on('message', async (ruta) => {
    const bytes = new Uint8Array(readFileSync(ruta));
    const { ok, error, paginas, numeros } = await pedir({ accion: 'abrir', archivo: 1, bytes });
    if (!ok) return parentPort.postMessage({ abrir: error });
    const primeras = Array.from({ length: Math.min(paginas, tope) }, (_, i) => i + 1);
    const hecho = { paginas, ...(await exportar({ bytes, numeros }, primeras)) };
    // Sola, la última muestra lo que se pierde al quitar las demás.
    if (paginas > 1) hecho.ultima = await exportar({ bytes, numeros }, [paginas]);
    parentPort.postMessage(hecho);
  });
  parentPort.postMessage('listo');
}

async function repartir() {
  const { positionals: [carpeta], values: opciones } = parseArgs({
    allowPositionals: true,
    options: {
      marca: { type: 'boolean', default: false },
      hojas: { type: 'string', default: '12' },
      resultado: { type: 'string' },
    },
  });
  if (!carpeta) throw new Error('falta la carpeta con los PDF');
  const nombres = readdirSync(carpeta).filter((nombre) => /\.pdf$/i.test(nombre)).sort();
  const pendientes = nombres.values();
  const hechos = {};

  const nuevoHilo = () =>
    new Promise((listo, fallar) => {
      const hilo = new Worker(new URL(import.meta.url), {
        argv: [],
        workerData: {
          tope: Number(opciones.hojas),
          sellos: opciones.marca ? MARCA_CASI_INVISIBLE : {},
        },
      });
      hilo.once('message', () => listo(hilo));
      hilo.once('error', fallar);
    });

  async function ocupar() {
    let hilo = await nuevoHilo();
    for (const nombre of pendientes) {
      const { promise: respuesta, resolve: contestar } = Promise.withResolvers();
      const reloj = setTimeout(contestar, LIMITE, { roto: 'tardó más de un minuto' });
      hilo.removeAllListeners('error').once('error', (error) => contestar({ roto: String(error) }));
      hilo.removeAllListeners('message').once('message', contestar);
      hilo.postMessage(resolve(join(carpeta, nombre)));
      hechos[nombre] = await respuesta;
      clearTimeout(reloj);
      if (hechos[nombre].roto) {
        await hilo.terminate();
        hilo = await nuevoHilo();
      }
    }
    await hilo.terminate();
  }

  await Promise.all(Array.from({ length: HILOS }, ocupar));
  if (opciones.resultado) writeFileSync(opciones.resultado, JSON.stringify(hechos, null, 1));

  const cuantos = (elegir) => Object.values(hechos).filter(elegir).length;
  const conFalla = (hecho) => hecho.exportar ?? hecho.reabrir ?? hecho.cuenta ?? hecho.cambios?.[0];
  const listar = (titulo, dato) => {
    const lista = nombres.map((nombre) => [nombre, dato(hechos[nombre])]).filter(([, d]) => d !== undefined);
    const renglones = lista.map(([nombre, d]) => `  ${nombre} · ${JSON.stringify(d)}`);
    console.log([`${titulo}: ${lista.length}`, ...renglones].join('\n'));
  };
  console.log(`archivos: ${nombres.length}`);
  console.log(`no abren: ${cuantos((hecho) => hecho.abrir)}`);
  console.log(`con dudas: ${cuantos((hecho) => hecho.dudas)}`);
  listar('se cayeron', (hecho) => hecho.roto);
  listar('no salen o se ven distinto', conFalla);
  listar('con solo la última hoja', (hecho) => conFalla(hecho.ultima ?? {}));
}

await (isMainThread ? repartir() : atender());
