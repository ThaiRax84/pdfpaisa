// Lee lo que sale del motor sin usar el motor: si los dos compartieran un error, nadie lo vería.
import { inflateSync } from 'node:zlib';

const latin = (bytes) => Buffer.from(bytes.buffer, bytes.byteOffset, bytes.length).toString('latin1');

// Todo lo que dice un PDF: sus bytes tal cual y cada flujo comprimido, ya abierto.
export function todoLoQueDice(pdf) {
  const crudo = latin(pdf);
  const partes = [crudo];
  for (const { index } of crudo.matchAll(/(?<!end)stream\r?\n/g)) {
    const inicio = crudo.indexOf('\n', index) + 1;
    const fin = crudo.indexOf('endstream', inicio);
    try {
      partes.push(inflateSync(pdf.subarray(inicio, fin)).toString('latin1'));
    } catch (error) {
      // No está comprimido con zlib: ya va en los bytes tal cual.
      if (error.code !== 'Z_DATA_ERROR') throw error;
    }
  }
  return partes.join('\n');
}

export const paginasDe = (pdf) => todoLoQueDice(pdf).match(/\/Type\s*\/Page\b/g)?.length ?? 0;

// Los textos que escriben los sellos, que el motor pone en hexadecimal.
export const sellosDe = (pdf) =>
  [...todoLoQueDice(pdf).matchAll(/<([0-9a-f]+)>\s*Tj/gi)].map(([, hex]) =>
    Buffer.from(hex, 'hex').toString('latin1'),
  );

// Los archivos de un ZIP sin comprimir, en su orden.
export function dentroDelZip(zip) {
  const datos = Buffer.from(zip.buffer, zip.byteOffset, zip.length);
  const archivos = [];
  let lugar = 0;
  while (datos.readUInt32LE(lugar) === 0x04034b50) {
    const [largo, nombre, extra] = [
      datos.readUInt32LE(lugar + 18),
      datos.readUInt16LE(lugar + 26),
      datos.readUInt16LE(lugar + 28),
    ];
    const inicio = lugar + 30 + nombre + extra;
    archivos.push([
      datos.toString('utf8', lugar + 30, lugar + 30 + nombre),
      [...datos.subarray(inicio, inicio + largo)],
    ]);
    lugar = inicio + largo;
  }
  return archivos;
}
