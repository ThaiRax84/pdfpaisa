import { pdfDePaginas } from './pdf.mjs';

const LIMITE = 15_000;
const informe = document.querySelector('#informe');
const salioDelServiceWorker = Boolean(navigator.serviceWorker?.controller);

const escribir = (linea) => {
  const renglon = document.createElement('li');
  renglon.textContent = linea;
  informe.append(renglon);
  return renglon;
};

const pintado = () => new Promise((listo) => requestAnimationFrame(() => setTimeout(listo)));

const aTiempo = (promesa, ms) =>
  Promise.race([
    promesa,
    new Promise((_, fallar) => setTimeout(() => fallar(new Error(`pasó de ${ms / 1000} s`)), ms)),
  ]);

let motor;

const pedir = async (pedido) => {
  const respuesta = new Promise((listo, fallar) => {
    motor.onmessage = ({ data }) => listo(data);
    motor.onerror = () => fallar(new Error('no se pudo arrancar el motor'));
    motor.postMessage({ id: 0, ...pedido });
  });
  try {
    return await aTiempo(respuesta, LIMITE);
  } catch (error) {
    motor.terminate();
    throw error;
  }
};

function navegador() {
  escribir(`navegador: ${navigator.userAgent}`);
  escribir(`en línea: ${navigator.onLine ? 'sí' : 'no'}`);
  escribir(`esta carga salió del service worker: ${salioDelServiceWorker ? 'sí' : 'no'}`);
}

async function motores() {
  const inicio = performance.now();
  motor = new Worker('motor.mjs', { type: 'module' });
  const { error } = await pedir({ accion: 'contar', bytes: new Uint8Array() });
  if (error !== -1) throw new Error(String(error));
  escribir(`motores: listos en ${Math.round(performance.now() - inicio)} ms`);
}

async function muestra() {
  const bytes = pdfDePaginas([[612, 792], [612, 792]]);
  const cuenta = await pedir({ accion: 'contar', bytes });
  if (!cuenta.ok) throw new Error(`contar: ${cuenta.error}`);
  const dibujo = await pedir({ accion: 'dibujar', bytes, pagina: 1, ancho: 300 });
  if (!dibujo.ok) throw new Error(`dibujar: ${dibujo.error}`);
  const oscuros = dibujo.imagen.filter((valor, i) => i % 4 === 0 && valor < 128).length;
  escribir(
    `PDF incluido: ${cuenta.paginas} páginas; la 1 dibujada a ${dibujo.ancho} x ${dibujo.alto}, ${oscuros} pixeles oscuros`,
  );
}

const bloqueado = (enviar) =>
  new Promise((listo) => {
    const terminar = (valor) => {
      clearTimeout(limite);
      removeEventListener('securitypolicyviolation', alBloquear);
      listo(valor);
    };
    const alBloquear = () => terminar(true);
    const limite = setTimeout(() => terminar(false), 3000);
    addEventListener('securitypolicyviolation', alBloquear);
    enviar();
  });

// Que la petición falle es lo esperado; lo que cuenta es el aviso de la política.
const pedirPorRed = (direccion) => fetch(direccion).catch(() => null);

async function intentos() {
  const envios = [
    ['al propio sitio', () => pedirPorRed('/robo?d=1')],
    ['a otro sitio', () => pedirPorRed('https://otro-sitio.invalid/robo')],
    ['con sendBeacon', () => navigator.sendBeacon('/robo?d=2', 'x')],
    ['con una imagen', () => (new Image().src = '/robo?d=3')],
  ];
  for (const [nombre, enviar] of envios) {
    escribir(`envío ${nombre}: ${(await bloqueado(enviar)) ? 'bloqueado' : 'SIN BLOQUEAR'}`);
  }
}

async function almacenamiento() {
  const bases = indexedDB.databases ? (await indexedDB.databases()).length : 'sin forma de listar';
  escribir(`cookies: ${document.cookie ? 'HAY' : 'ninguna'}`);
  escribir(
    `almacenamiento: localStorage ${localStorage.length}, sessionStorage ${sessionStorage.length}, IndexedDB ${bases}`,
  );
}

async function serviceWorker() {
  await navigator.serviceWorker.register('sw.js');
  await aTiempo(navigator.serviceWorker.ready, LIMITE);
  for (const nombre of await caches.keys()) {
    const guardados = await (await caches.open(nombre)).keys();
    const rutas = guardados.map(({ url }) => new URL(url).pathname);
    escribir(`caché ${nombre}: ${rutas.join(' ')}`);
  }
  escribir('service worker: listo');
}

async function memoria() {
  const PAGINAS_POR_PASO = 800;
  const PASO = PAGINAS_POR_PASO * 65_536;
  const memoriaWasm = new WebAssembly.Memory({ initial: 0 });
  for (let paso = 1; paso <= 20; paso++) {
    const renglon = escribir(`memoria: pidiendo ${paso * 50} MB...`);
    await pintado();
    memoriaWasm.grow(PAGINAS_POR_PASO);
    const nueva = new Uint8Array(memoriaWasm.buffer, (paso - 1) * PASO, PASO);
    // Se toca cada bloque de 4 KB para que el sistema la entregue de verdad.
    for (let i = 0; i < nueva.length; i += 4096) nueva[i] = 1;
    renglon.textContent = `memoria: ${paso * 50} MB, bien`;
  }
}

for (const paso of [navegador, motores, muestra, intentos, almacenamiento, serviceWorker, memoria]) {
  try {
    await paso();
  } catch (error) {
    escribir(`${paso.name}: FALLA (${error.message})`);
  }
}
escribir('FIN');
