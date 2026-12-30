import { statSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { extname, join, resolve } from 'node:path';
import { encabezadosDe, entradasDe, leerReglas, publicados, RAIZ } from './comun.mjs';

const TIPOS = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.txt': 'text/plain; charset=utf-8',
  '.woff2': 'font/woff2',
};

const carpeta = resolve(process.argv[2] ?? join(RAIZ, 'dist'));
if (!statSync(carpeta, { throwIfNoEntry: false })?.isDirectory()) {
  console.error(`servir: no existe la carpeta ${carpeta}`);
  process.exit(1);
}

const leerPedido = (url) => {
  try {
    const { pathname, search } = new URL(`http://127.0.0.1${url}`);
    return { pathname, search, ruta: decodeURIComponent(pathname).replace(/\/+/g, '/') };
  } catch {
    return null;
  }
};

const codificar = (ruta) => ruta.split('/').map(encodeURIComponent).join('/');

const leerPolitica = async () => {
  try {
    return await readFile(join(carpeta, '_headers'), 'utf8');
  } catch (error) {
    if (error.code === 'ENOENT') return '';
    throw error;
  }
};

async function responder({ method, url }, respuesta) {
  const pedido = leerPedido(url);
  if (pedido === null) return respuesta.writeHead(400).end();
  const { pathname, search, ruta } = pedido;
  const paginas = publicados(carpeta);
  const direccion = entradasDe(paginas)[ruta] ?? ruta;
  const nombre = paginas.get(direccion);
  const encabezados = encabezadosDe(leerReglas(await leerPolitica()), pathname);
  if (!nombre) return respuesta.writeHead(404, encabezados).end();
  if (method !== 'GET' && method !== 'HEAD') return respuesta.writeHead(405, encabezados).end();
  const canonica = codificar(direccion);
  if (canonica !== pathname) {
    return respuesta.writeHead(307, { ...encabezados, location: canonica + search }).end();
  }
  const contenido = await readFile(join(carpeta, nombre));
  respuesta.writeHead(200, {
    'content-type': TIPOS[extname(nombre)] ?? 'application/octet-stream',
    ...encabezados,
  });
  respuesta.end(method === 'HEAD' ? undefined : contenido);
}

const servidor = createServer((pedido, respuesta) => {
  respuesta.on('finish', () => console.log(pedido.method, pedido.url, respuesta.statusCode));
  responder(pedido, respuesta).catch((error) => {
    console.error(error);
    respuesta.writeHead(500).end();
  });
});
servidor.listen(0, '127.0.0.1', () => {
  console.log(`http://127.0.0.1:${servidor.address().port}/`);
});
