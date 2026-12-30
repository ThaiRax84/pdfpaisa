import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, relative, resolve, sep } from 'node:path';

export const RAIZ = resolve(import.meta.dirname, '..');
export const CARPETA_CARGO = process.env.CARGO_HOME ?? join(homedir(), '.cargo');

// Se busca en CARGO_HOME porque no siempre está en el PATH.
export const programaRust = (nombre) => {
  const ruta = join(CARPETA_CARGO, 'bin', process.platform === 'win32' ? `${nombre}.exe` : nombre);
  return existsSync(ruta) ? ruta : nombre;
};

export const archivos = (carpeta) =>
  readdirSync(carpeta, { recursive: true, withFileTypes: true })
    .filter((entrada) => entrada.isFile())
    .map((entrada) => relative(carpeta, join(entrada.parentPath, entrada.name)).split(sep).join('/'))
    .sort();

const sha256 = (datos) => createHash('sha256').update(datos);

export function prologoSw(dist) {
  const lista = archivos(dist)
    .filter((nombre) => nombre !== 'sw.js' && nombre !== '_headers')
    .map((nombre) => [
      nombre === 'index.html' ? '/' : `/${nombre}`,
      `sha256-${sha256(readFileSync(join(dist, nombre))).digest('base64')}`,
    ]);
  // La política va en la huella: la caché guarda los encabezados con los que llegó cada archivo.
  const huella = sha256(JSON.stringify(lista))
    .update(readFileSync(join(dist, '_headers')))
    .digest('hex')
    .slice(0, 16);
  return `const CACHE = 'pdfpaisa-${huella}';\nconst LISTA = ${JSON.stringify(lista)};\n`;
}

export function leerReglas(texto) {
  const reglas = [];
  for (const linea of texto.split(/\r?\n/)) {
    const contenido = linea.trim();
    if (!contenido || contenido.startsWith('#')) continue;
    if (!/^\s/.test(linea)) {
      reglas.push({ patron: contenido, quitar: [], poner: [] });
    } else if (contenido.startsWith('!')) {
      reglas.at(-1).quitar.push(contenido.slice(1).trim().toLowerCase());
    } else {
      const corte = contenido.indexOf(':');
      const nombre = contenido.slice(0, corte).trim().toLowerCase();
      reglas.at(-1).poner.push([nombre, contenido.slice(corte + 1).trim()]);
    }
  }
  return reglas;
}

const coincide = (patron, ruta) => {
  const expresion = patron
    .replace(/[.+?^${}()|[\]\\]/g, '\\$&')
    .replaceAll('*', '.*')
    .replace(/:[A-Za-z]\w*/g, '[^/]+');
  return new RegExp(`^${expresion}$`).test(ruta);
};

// Como Cloudflare: cada regla que coincide quita antes de poner, y lo repetido se une con coma.
export function encabezadosDe(reglas, ruta) {
  const encabezados = new Map();
  for (const { quitar, poner } of reglas.filter((regla) => coincide(regla.patron, ruta))) {
    for (const nombre of quitar) encabezados.delete(nombre);
    for (const [nombre, valor] of poner) {
      const previo = encabezados.get(nombre);
      encabezados.set(nombre, previo ? `${previo}, ${valor}` : valor);
    }
  }
  return Object.fromEntries(encabezados);
}
