// construir.mjs antepone CACHE, LISTA y ENTRADAS, que salen del contenido de dist/.
const CARGA = 2000;
const RUTAS = new Set(LISTA.map(([ruta]) => ruta));

// La huella impide guardar mezclados archivos de dos versiones.
const guardar = async () => {
  const cache = await caches.open(CACHE);
  await cache.addAll(
    LISTA.map(([ruta, integrity]) => new Request(ruta, { integrity, cache: 'reload' })),
  );
};

const activar = async () => {
  // La caché de una versión que viene en camino no es anterior: esa limpiará al activarse.
  if (!registration.installing && !registration.waiting) {
    const anteriores = (await caches.keys()).filter((nombre) => nombre !== CACHE);
    await Promise.all(anteriores.map((nombre) => caches.delete(nombre)));
  }
  await clients.claim();
};

const servir = async (ruta) => (await caches.open(CACHE)).match(ruta);

// Con otra versión en espera y sin pestañas, Chrome apaga este worker en cuanto queda libre. Si
// lo hace entre el HTML y sus módulos, los pide a la red y llegan los de la versión nueva.
const seguirVivo = () => new Promise((listo) => setTimeout(listo, CARGA));

addEventListener('install', (evento) => evento.waitUntil(guardar()));
addEventListener('activate', (evento) => evento.waitUntil(activar()));
addEventListener('fetch', (evento) => {
  const { origin, pathname, search } = new URL(evento.request.url);
  if (evento.request.method !== 'GET' || origin !== location.origin) return;
  if (RUTAS.has(pathname)) {
    evento.respondWith(servir(pathname));
    evento.waitUntil(seguirVivo());
  } else if (pathname in ENTRADAS) {
    evento.respondWith(Response.redirect(ENTRADAS[pathname] + search, 307));
  }
});
