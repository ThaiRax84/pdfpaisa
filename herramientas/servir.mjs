import { statSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { extname, join, resolve, sep } from 'node:path';
import { encabezadosDe, leerReglas, RAIZ } from './comun.mjs';

const TIPOS = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
};
const NO_HAY = new Set(['ENOENT', 'EISDIR', 'ENOTDIR']);

const carpeta = resolve(process.argv[2] ?? join(RAIZ, 'dist'));
if (!statSync(carpeta, { throwIfNoEntry: false })?.isDirectory()) {
  console.error(`servir: no existe la carpeta ${carpeta}`);
  process.exit(1);
}

const rutaPedida = (url) => {
  try {
    return decodeURIComponent(new URL(`http://127.0.0.1${url}`).pathname);
  } catch {
    return null;
  }
};

const leerPolitica = async () => {
  try {
    return await readFile(join(carpeta, '_headers'), 'utf8');
  } catch (error) {
    if (error.code === 'ENOENT') return '';
    throw error;
  }
};

async function responder({ method, url }, respuesta) {
  if (method !== 'GET' && method !== 'HEAD') return respuesta.writeHead(405).end();
  const ruta = rutaPedida(url);
  if (ruta === null) return respuesta.writeHead(400).end();
  const archivo = join(carpeta, ruta === '/' ? 'index.html' : ruta);
  if (!archivo.startsWith(carpeta + sep) || ruta === '/_headers') {
    return respuesta.writeHead(404).end();
  }
  const [contenido, politica] = await Promise.all([readFile(archivo), leerPolitica()]);
  respuesta.writeHead(200, {
    'content-type': TIPOS[extname(archivo)] ?? 'application/octet-stream',
    ...encabezadosDe(leerReglas(politica), ruta),
  });
  respuesta.end(method === 'HEAD' ? undefined : contenido);
}

const servidor = createServer((pedido, respuesta) => {
  respuesta.on('finish', () => console.log(pedido.method, pedido.url, respuesta.statusCode));
  responder(pedido, respuesta).catch((error) => {
    if (!NO_HAY.has(error.code)) console.error(error);
    respuesta.writeHead(NO_HAY.has(error.code) ? 404 : 500).end();
  });
});
servidor.listen(0, '127.0.0.1', () => {
  console.log(`http://127.0.0.1:${servidor.address().port}/`);
});
