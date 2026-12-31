// La cola, los límites de tiempo y los workers, con un Worker de mentira y el reloj simulado.
import assert from 'node:assert/strict';
import { beforeEach, mock, test } from 'node:test';
import { crearPedidos } from '../web/mesa/pedidos.mjs';

let workers;
globalThis.Worker = class extends EventTarget {
  constructor(direccion, opciones) {
    super();
    Object.assign(this, { direccion, opciones, recibidos: [], transferidos: [], vivo: true });
    workers.push(this);
  }
  postMessage(pedido, transferidos) {
    assert.ok(this.vivo, 'pedido a un worker terminado');
    this.recibidos.push(pedido);
    this.transferidos.push(transferidos);
  }
  terminate() {
    this.vivo = false;
  }
  contestar(respuesta) {
    const { id } = this.recibidos.at(-1);
    this.dispatchEvent(Object.assign(new Event('message'), { data: { id, ...respuesta } }));
  }
};
beforeEach(() => {
  workers = [];
  mock.timers.reset();
  mock.timers.enable({ apis: ['setTimeout'] });
});

const PDF = new TextEncoder().encode('%PDF-1.7 de mentira');
const JPG = Uint8Array.of(0xff, 0xd8, 0xff, 0xe0);
const DE_JPG = new TextEncoder().encode('%PDF-1.7 hecho de la foto');
const turno = () => new Promise(setImmediate);
const ultimo = () => workers.at(-1);
const enviados = (worker) =>
  worker.recibidos.map(({ accion, archivo, pagina }) =>
    [accion, archivo, pagina].filter((dato) => dato !== undefined).join(' '),
  );
const DIBUJO = { ok: true, ancho: 1, alto: 1 };
const NUMEROS = Uint8Array.of(3, 0, 0, 0, 0, 0, 0, 0);
const DE_LA_FOTO = Uint8Array.of(4, 0, 0, 0, 0, 0, 0, 0);

// Manda el pedido, contesta lo que llegue al worker y entrega el resultado.
async function contestando(promesa, ...respuestas) {
  for (const respuesta of respuestas) {
    await turno();
    ultimo().contestar(respuesta);
  }
  return promesa;
}

// Una imagen pasa por dos workers: uno la vuelve PDF y el que dibuja abre ese PDF.
async function agregarFoto(pedidos) {
  const agregado = pedidos.agregar(JPG);
  await turno();
  const conversion = ultimo();
  conversion.contestar({ ok: true, salidas: [DE_JPG], formularios: false });
  await turno();
  const dibujante = workers.find((worker) => worker.vivo);
  dibujante.contestar({ ok: true, paginas: 1, numeros: DE_LA_FOTO });
  return { conversion, dibujante, agregado: await agregado };
}

async function conPdf(total = 1) {
  const pedidos = crearPedidos();
  for (let i = 0; i < total; i++) {
    await contestando(pedidos.agregar(PDF), { ok: true, paginas: 9, numeros: NUMEROS });
  }
  return pedidos;
}

const estado = async (promesa) => {
  let resultado = 'pendiente';
  promesa.then((valor) => (resultado = valor));
  await turno();
  return resultado;
};

test('agregar un PDF lo abre en el worker que dibuja; lo desconocido no llega a un worker', async () => {
  const pedidos = crearPedidos();
  const agregado = await contestando(pedidos.agregar(PDF), { ok: true, paginas: 3, numeros: NUMEROS });
  assert.deepEqual(agregado, { ok: true, clave: 1, tipo: 'pdf', paginas: 3 });
  assert.match(String(ultimo().direccion), /\/web\/motor\.mjs$/);
  assert.deepEqual(ultimo().opciones, { type: 'module' });
  assert.deepEqual(ultimo().recibidos[0].bytes, PDF);

  assert.deepEqual(await pedidos.agregar(Uint8Array.of(1, 2, 3)), {
    ok: false,
    error: 'tipo-desconocido',
  });
  assert.equal(workers.length, 1);
  assert.equal(ultimo().recibidos.length, 1);
});

test('una imagen se vuelve PDF al entrar y de ahí en adelante es uno más', async () => {
  const pedidos = await conPdf();
  const { conversion, dibujante, agregado } = await agregarFoto(pedidos);
  assert.deepEqual(agregado, { ok: true, clave: 2, tipo: 'jpg', paginas: 1 });
  const { id, ...pedido } = conversion.recibidos[0];
  assert.deepEqual(pedido, {
    accion: 'exportar',
    archivos: [{ tipo: 'jpg', bytes: JPG }],
    salidas: [{ hojas: [{ archivo: 0, pagina: 1, giro: 0 }], inicio: 1, total: 1 }],
  });
  assert.equal(conversion.vivo, false);
  assert.equal(dibujante, workers[0]);
  assert.deepEqual(dibujante.recibidos.at(-1).bytes, DE_JPG);

  const dibujo = pedidos.dibujar(2, 1, 100);
  await turno();
  dibujante.contestar(DIBUJO);
  assert.deepEqual(await dibujo, DIBUJO);
  assert.equal(enviados(dibujante).at(-1), 'dibujar 2 1');
});

test('una imagen que el motor rechaza no entra', async () => {
  const pedidos = crearPedidos();
  const rota = contestando(pedidos.agregar(JPG), { ok: false, error: -8, archivo: 0 });
  assert.deepEqual(await rota, { ok: false, error: -8 });
  assert.equal(workers.length, 1);
  assert.equal(ultimo().vivo, false);
});

test('las imágenes se convierten de a una', async () => {
  const pedidos = crearPedidos();
  pedidos.agregar(JPG);
  pedidos.agregar(JPG);
  await turno();
  assert.equal(workers.length, 1);
  ultimo().contestar({ ok: false, error: -8 });
  await turno();
  assert.equal(workers.length, 2);

  const esperando = pedidos.agregar(JPG);
  await turno();
  pedidos.vaciar();
  assert.deepEqual(await esperando, { ok: false, error: 'cancelado' });
  assert.equal(workers.length, 2);
});

test('vaciar suelta los bytes, termina los workers y contesta lo pendiente', async () => {
  const pedidos = await conPdf();
  const enCurso = pedidos.dibujar(1, 1, 100);
  const esperando = pedidos.dibujar(1, 2, 100);
  const exportando = pedidos.exportar({ claves: [1], salidas: UNA_HOJA });
  const empacando = pedidos.empacar([{ nombre: 'a.pdf', bytes: PDF }]);
  const entrando = pedidos.agregar(PDF);
  await turno();
  assert.equal(workers.filter(({ vivo }) => vivo).length, 3);

  pedidos.vaciar();
  const cancelado = { ok: false, error: 'cancelado' };
  for (const pedido of [enCurso, esperando, exportando, empacando, entrando]) {
    assert.deepEqual(await pedido, cancelado);
  }
  assert.deepEqual(await pedidos.dibujar(1, 1, 100), cancelado);
  assert.deepEqual(await pedidos.exportar({ claves: [1], salidas: UNA_HOJA }), cancelado);
  assert.equal(workers.length, 3);
  assert.ok(workers.every(({ vivo }) => !vivo));

  // Los relojes de lo cancelado no tocan a los workers que siguen.
  const nuevo = await contestando(pedidos.agregar(PDF), { ok: true, paginas: 9 });
  assert.equal(nuevo.ok, true);
  mock.timers.tick(5 * 60_000);
  assert.ok(ultimo().vivo);
  const dibujo = pedidos.dibujar(nuevo.clave, 1, 100);
  assert.deepEqual(await contestando(dibujo, DIBUJO), DIBUJO);
});

test('un PDF que no abre no queda registrado', async () => {
  const pedidos = crearPedidos();
  const agregado = await contestando(pedidos.agregar(PDF), { ok: false, error: -2 });
  assert.deepEqual(agregado, { ok: false, error: -2 });
  assert.deepEqual(await pedidos.dibujar(1, 1, 100), { ok: false, error: 'cancelado' });
  assert.equal(ultimo().recibidos.length, 1);
});

test('un pedido a la vez y primero lo que está a la vista', async () => {
  const pedidos = await conPdf();
  const hojas = [
    pedidos.dibujar(1, 1, 100),
    pedidos.dibujar(1, 2, 100),
    pedidos.dibujar(1, 3, 100, { aLaVista: true }),
    pedidos.dibujar(1, 4, 100, { aLaVista: true }),
  ];
  await turno();
  assert.deepEqual(enviados(ultimo()), ['abrir 1', 'dibujar 1 1']);
  for (let i = 0; i < 4; i++) {
    ultimo().contestar(DIBUJO);
    await turno();
  }
  assert.deepEqual(enviados(ultimo()).slice(1), [
    'dibujar 1 1',
    'dibujar 1 3',
    'dibujar 1 4',
    'dibujar 1 2',
  ]);
  assert.deepEqual(await Promise.all(hojas), [DIBUJO, DIBUJO, DIBUJO, DIBUJO]);
});

test('se cancela lo que aún no empieza, no lo que ya va', async () => {
  const pedidos = await conPdf();
  const corte = new AbortController();
  const enCurso = pedidos.dibujar(1, 1, 100, { signal: corte.signal });
  const esperando = pedidos.dibujar(1, 2, 100, { signal: corte.signal });
  const otra = pedidos.dibujar(1, 3, 100);
  corte.abort();
  assert.deepEqual(await esperando, { ok: false, error: 'cancelado' });
  assert.equal(await estado(enCurso), 'pendiente');
  ultimo().contestar(DIBUJO);
  assert.deepEqual(await enCurso, DIBUJO);
  assert.deepEqual(await contestando(otra, DIBUJO), DIBUJO);
  assert.deepEqual(enviados(ultimo()), ['abrir 1', 'dibujar 1 1', 'dibujar 1 3']);
  const tarde = await pedidos.dibujar(1, 4, 100, { signal: corte.signal });
  assert.deepEqual(tarde, { ok: false, error: 'cancelado' });
});

test('a los 15 s se cambia de worker y se reabre solo lo que se pide', async () => {
  const pedidos = await conPdf(2);
  const lenta = pedidos.dibujar(1, 7, 100);
  await turno();
  mock.timers.tick(14_999);
  assert.equal(await estado(lenta), 'pendiente');
  mock.timers.tick(1);
  assert.deepEqual(await lenta, { ok: false, error: 'tardo-demasiado' });
  assert.equal(workers[0].vivo, false);

  const siguiente = pedidos.dibujar(2, 1, 100);
  assert.deepEqual(await contestando(siguiente, { ok: true, paginas: 9 }, DIBUJO), DIBUJO);
  assert.equal(workers.length, 2);
  assert.deepEqual(enviados(ultimo()), ['abrir 2', 'dibujar 2 1']);
  assert.deepEqual(ultimo().recibidos[0].bytes, PDF);
});

test('si el motor o el worker se detienen, el siguiente pedido usa otro', async () => {
  const pedidos = await conPdf();
  const rota = await contestando(pedidos.dibujar(1, 1, 100), {
    ok: false,
    error: 'motor-detenido',
  });
  assert.equal(rota.error, 'motor-detenido');
  assert.equal(workers[0].vivo, false);

  mock.method(console, 'error', () => {});
  const caida = pedidos.dibujar(1, 2, 100);
  await turno();
  ultimo().contestar({ ok: true, paginas: 9 });
  await turno();
  ultimo().dispatchEvent(new Event('error'));
  assert.deepEqual(await caida, { ok: false, error: 'motor-detenido' });
  assert.equal(console.error.mock.callCount(), 1);
  assert.equal(workers[1].vivo, false);
  console.error.mock.restore();
});

test('un error de la hoja no tira el worker', async () => {
  const pedidos = await conPdf();
  const respuesta = await contestando(pedidos.dibujar(1, 99, 100), { ok: false, error: -3 });
  assert.equal(respuesta.error, -3);
  assert.ok(ultimo().vivo);
  const medida = await contestando(pedidos.medir(1, 1), { ok: true, ancho: 612, alto: 792 });
  assert.deepEqual(medida, { ok: true, ancho: 612, alto: 792 });
  assert.equal(enviados(ultimo()).at(-1), 'medir 1 1');
});

test('soltar un archivo cancela lo suyo, lo cierra y sin archivos termina el worker', async () => {
  const pedidos = await conPdf(2);
  const enCurso = pedidos.dibujar(1, 1, 100);
  const suya = pedidos.dibujar(1, 2, 100);
  const ajena = pedidos.dibujar(2, 1, 100);
  const soltado = pedidos.soltar(1);
  assert.deepEqual(await suya, { ok: false, error: 'cancelado' });
  await contestando(enCurso, DIBUJO);
  await contestando(soltado, { ok: true });
  await contestando(ajena, DIBUJO);
  assert.deepEqual(enviados(ultimo()).slice(2), ['dibujar 1 1', 'cerrar 1', 'dibujar 2 1']);
  assert.ok(ultimo().vivo);
  assert.deepEqual(await pedidos.dibujar(1, 1, 100), { ok: false, error: 'cancelado' });

  await contestando(pedidos.soltar(2), { ok: true });
  assert.equal(ultimo().vivo, false);
  await pedidos.soltar(2);
  assert.equal(workers.length, 1);
});

const UNA_HOJA = [[{ archivo: 0, pagina: 1, giro: 0 }]];

test('cada exportación estrena worker y lo termina; el error dice qué archivo fue', async () => {
  const pedidos = await conPdf();
  await agregarFoto(pedidos);
  const ajustes = {
    numerar: { vertical: 'abajo', horizontal: 'centro', formato: 'total', inicio: 1, tamano: 12 },
    marca: { texto: 'copia', tamano: 40, opacidad: 0.3 },
  };
  const avisos = { formularios: false, dudas: true, camposSinDibujo: 2 };
  const salidas = { salidas: [UNA_HOJA[0]], ...avisos, ok: true };
  const bien = pedidos.exportar({ claves: [2, 1], salidas: UNA_HOJA }, ajustes);
  assert.deepEqual(await contestando(bien, salidas), salidas);
  const { id, ...pedido } = ultimo().recibidos[0];
  const { inicio, ...estilo } = ajustes.numerar;
  assert.deepEqual(pedido, {
    accion: 'exportar',
    archivos: [
      { tipo: 'pdf', bytes: DE_JPG, numeros: DE_LA_FOTO },
      { tipo: 'pdf', bytes: PDF, numeros: NUMEROS },
    ],
    salidas: [{ hojas: UNA_HOJA[0], inicio, total: 1 }],
    numerar: estilo,
    marca: ajustes.marca,
  });
  assert.deepEqual(ultimo().transferidos, [[]], 'los bytes que se conservan no se entregan');
  assert.equal(ultimo().vivo, false);
  assert.ok(workers[0].vivo, 'el que dibuja sigue');

  const mal = pedidos.exportar({ claves: [2, 1], salidas: UNA_HOJA });
  const fallo = await contestando(mal, { ok: false, error: -1, archivo: 1 });
  assert.deepEqual(fallo, { ok: false, error: -1, archivo: 1 });
  const otro = pedidos.exportar({ claves: [1, 2], salidas: UNA_HOJA });
  assert.equal((await contestando(otro, { ok: false, error: -2, archivo: 1 })).archivo, 2);
  assert.equal(workers.length, 5);
});

test('exportar tiene 5 minutos; empacar también usa un worker nuevo', async () => {
  const pedidos = await conPdf();
  const lenta = pedidos.exportar({ claves: [1], salidas: UNA_HOJA });
  await turno();
  mock.timers.tick(5 * 60_000 - 1);
  assert.equal(await estado(lenta), 'pendiente');
  mock.timers.tick(1);
  assert.deepEqual(await lenta, { ok: false, error: 'tardo-demasiado' });
  assert.equal(ultimo().vivo, false);

  const lista = [{ nombre: 'a.pdf', bytes: PDF }];
  const zip = await contestando(pedidos.empacar(lista), { ok: true, bytes: JPG });
  assert.deepEqual(zip, { ok: true, bytes: JPG });
  assert.equal(enviados(ultimo())[0], 'empacar');
  assert.deepEqual(ultimo().recibidos[0].archivos, lista);
  assert.equal(ultimo().vivo, false);
});

test('cortar la señal de un pedido termina su worker y deja los demás', async () => {
  const pedidos = await conPdf();
  const cancelado = { ok: false, error: 'cancelado' };
  const lista = [{ nombre: 'a.pdf', bytes: PDF }];
  const enSuWorker = [
    (opciones) => pedidos.exportar({ claves: [1], salidas: UNA_HOJA }, {}, opciones),
    (opciones) => pedidos.empacar(lista, opciones),
    (opciones) => pedidos.agregar(JPG, opciones),
  ];
  for (const pedir of enSuWorker) {
    const control = new AbortController();
    const cortada = pedir({ signal: control.signal });
    await turno();
    const suyo = ultimo();
    assert.notEqual(suyo, workers[0]);
    control.abort();
    assert.deepEqual(await cortada, cancelado);
    assert.equal(suyo.vivo, false);
    const antes = workers.length;
    assert.deepEqual(await pedir({ signal: control.signal }), cancelado);
    assert.equal(workers.length, antes, 'cortada desde antes, no estrena worker');
  }
  assert.ok(workers[0].vivo, 'el que dibuja sigue');
});

test('un PDF que se corta mientras abre se cierra y no queda registrado', async () => {
  const pedidos = await conPdf();
  const control = new AbortController();
  const cortado = pedidos.agregar(PDF, { signal: control.signal });
  await turno();
  control.abort();
  assert.deepEqual(await contestando(cortado, { ok: true, paginas: 9 }), { ok: false, error: 'cancelado' });
  await turno();
  assert.deepEqual(enviados(ultimo()), ['abrir 1', 'abrir 2', 'cerrar 2']);
  assert.deepEqual(await pedidos.dibujar(2, 1, 100), { ok: false, error: 'cancelado' });
});
