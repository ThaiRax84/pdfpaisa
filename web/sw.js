// construir.mjs antepone CACHE y LISTA, que salen del contenido de dist/.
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

addEventListener('install', (evento) => evento.waitUntil(guardar()));
addEventListener('activate', (evento) => evento.waitUntil(activar()));
addEventListener('fetch', (evento) => {
  const { origin, pathname } = new URL(evento.request.url);
  if (evento.request.method === 'GET' && origin === location.origin && RUTAS.has(pathname)) {
    evento.respondWith(servir(pathname));
  }
});
