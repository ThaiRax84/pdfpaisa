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

// Cada objeto por su número, también los guardados juntos dentro de otro.
function objetosDe(pdf) {
  const objetos = new Map(
    [...latin(pdf).matchAll(/(\d+) 0 obj\b([\s\S]*?)\bendobj/g)].map(([, numero, cuerpo]) => [numero, cuerpo]),
  );
  for (const cuerpo of [...objetos.values()]) {
    if (!/\/Type\s*\/ObjStm/.test(cuerpo)) continue;
    const primero = Number(cuerpo.match(/\/First\s+(\d+)/)[1]);
    const comprimido = cuerpo.slice(cuerpo.indexOf('\n', cuerpo.indexOf('stream')) + 1, cuerpo.lastIndexOf('endstream'));
    const junto = inflateSync(Buffer.from(comprimido, 'latin1')).toString('latin1');
    const lista = junto.slice(0, primero).trim().split(/\s+/);
    for (let i = 0; i < lista.length; i += 2) {
      const fin = i + 3 < lista.length ? primero + Number(lista[i + 3]) : junto.length;
      objetos.set(lista[i], junto.slice(primero + Number(lista[i + 1]), fin));
    }
  }
  return objetos;
}

// Las páginas en el orden de su árbol, cada una con su tamaño y su giro.
export function hojasDe(pdf) {
  const objetos = objetosDe(pdf);
  const referencia = (dicho, clave) => dicho.match(new RegExp(`/${clave}\\s+(\\d+) 0 R`))[1];
  const bajar = (numero, heredado) => {
    const nodo = objetos.get(numero);
    const caja = nodo.match(/\/MediaBox\s*\[([^\]]*)\]/)?.[1].trim().split(/\s+/).map(Number);
    const propio = {
      caja: caja ?? heredado.caja,
      giro: Number(nodo.match(/\/Rotate\s+(-?\d+)/)?.[1] ?? heredado.giro),
    };
    const hijos = nodo.match(/\/Kids\s*\[([^\]]*)\]/)?.[1];
    if (hijos !== undefined) {
      return [...hijos.matchAll(/(\d+) 0 R/g)].flatMap(([, hijo]) => bajar(hijo, propio));
    }
    const [izquierda, abajo, derecha, arriba] = propio.caja;
    return [{ ancho: derecha - izquierda, alto: arriba - abajo, giro: propio.giro }];
  };
  const catalogo = objetos.get(referencia(latin(pdf), 'Root'));
  return bajar(referencia(catalogo, 'Pages'), { giro: 0 });
}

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
