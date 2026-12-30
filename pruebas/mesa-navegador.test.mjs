// La mesa en un Chrome de verdad con el motor real: dibujo, imágenes, exportar y empacar. Pide dist/
// ya construido.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { cpSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { after, before, test } from 'node:test';
import { RAIZ } from '../herramientas/comun.mjs';
import { abrirChrome } from './chrome.mjs';
import { dentroDelZip, sellosDe } from './leer.mjs';
import { armarPdf, flujo, pdfDePaginas } from './telefono/pdf.mjs';

const carpeta = mkdtempSync(join(tmpdir(), 'pdfpaisa-mesa-'));
let servidor;
let chrome;
let pestana;

// Lo que las pruebas usan dentro de la página.
const EN_LA_PAGINA = `(async () => {
  const modulos = ['documento', 'pedidos', 'entrada', 'salida'];
  globalThis.mesa = Object.assign({}, ...await Promise.all(
    modulos.map((nombre) => import('./mesa/' + nombre + '.mjs'))));
  globalThis.pedidos = mesa.crearPedidos();

  // Roja la mitad izquierda y azul la derecha.
  globalThis.imagen = async (tipo, ancho, alto) => {
    const lienzo = new OffscreenCanvas(ancho, alto);
    const pincel = lienzo.getContext('2d');
    pincel.fillStyle = '#f00';
    pincel.fillRect(0, 0, ancho / 2, alto);
    pincel.fillStyle = '#00f';
    pincel.fillRect(ancho / 2, 0, ancho / 2, alto);
    const blob = await lienzo.convertToBlob({ type: tipo, quality: 1 });
    return new Uint8Array(await blob.arrayBuffer());
  };

  // Medidas de un Blob de imagen y el tono de sus cuatro esquinas: arriba y abajo, izq. y der.
  globalThis.mirar = async (blob) => {
    const mapa = await createImageBitmap(blob);
    const pincel = new OffscreenCanvas(mapa.width, mapa.height).getContext('2d');
    pincel.drawImage(mapa, 0, 0);
    const tono = (x, y) => pincel.getImageData(x, y, 1, 1).data[0] < 128 ? 'negro' : 'blanco';
    const [ancho, alto] = [mapa.width, mapa.height];
    mapa.close();
    return {
      tipo: blob.type, ancho, alto,
      esquinas: [tono(3, 3), tono(ancho - 4, 3), tono(3, alto - 4), tono(ancho - 4, alto - 4)],
    };
  };
})()`;

before(async () => {
  cpSync(join(RAIZ, 'dist'), carpeta, { recursive: true });
  servidor = spawn(process.execPath, [join(RAIZ, 'herramientas', 'servir.mjs'), carpeta], {
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const lineas = createInterface({ input: servidor.stdout });
  const [direccion] = await once(lineas, 'line');
  lineas.on('line', () => {});
  chrome = await abrirChrome();
  pestana = await chrome.abrirPagina();
  await pestana.navegar(direccion);
  await pestana.evaluar(EN_LA_PAGINA);
});

after(async () => {
  await chrome?.cerrar();
  servidor?.kill();
  rmSync(carpeta, { recursive: true, force: true });
});

const bytes = (datos) => `new Uint8Array([${datos}])`;
// Dos hojas, cada una con negro el cuarto de abajo a la izquierda, y un campo sin nada que mostrar.
const HOJAS = armarPdf([
  '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [7 0 R] >> >>',
  '<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>',
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Annots [7 0 R] >>',
  flujo('0 g 0 0 306 396 re f'),
  '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 6 0 R >>',
  flujo('0 g 0 0 100 50 re f'),
  '<< /Type /Annot /Subtype /Widget /FT /Tx /T (campo) /Rect [0 0 9 9] >>',
]);

test('el motor de dibujo abre, dibuja, mide y contesta los errores', async () => {
  const visto = await pestana.evaluar(`(async () => {
    const agregado = await pedidos.agregar(${bytes(HOJAS)});
    const { clave } = agregado;
    const dibujo = await pedidos.dibujar(clave, 1, 100);
    const roto = await pedidos.agregar(new TextEncoder().encode('%PDF-roto'));
    return {
      agregado,
      dibujo: [dibujo.ok, dibujo.ancho, dibujo.alto, dibujo.imagen.length],
      medida: await pedidos.medir(clave, 2),
      fuera: await pedidos.dibujar(clave, 3, 100),
      roto,
    };
  })()`);
  assert.deepEqual(visto, {
    agregado: { ok: true, clave: 1, tipo: 'pdf', paginas: 2 },
    dibujo: [true, 100, 129, 100 * 129 * 4],
    medida: { ok: true, ancho: 200, alto: 100 },
    fuera: { ok: false, error: -3 },
    roto: { ok: false, error: -1 },
  });
});

test('PDF a imagen: a los ppp pedidos y girada como en la mesa', async () => {
  const vistas = await pestana.evaluar(`(async () => {
    const vistas = [];
    for (const giro of [0, 90, 180, 270]) {
      const hoja = { archivo: 1, pagina: 2, giro };
      const { datos } = await mesa.hojaAImagen(pedidos, hoja, { ppp: 150, tipo: 'png' });
      vistas.push(await mirar(datos));
    }
    return vistas;
  })()`);
  // La hoja lleva negro el cuarto de abajo a la izquierda; al girar a la derecha, va rotando.
  const esperada = (ancho, alto, negra) => ({
    tipo: 'image/png',
    ancho,
    alto,
    esquinas: [0, 1, 2, 3].map((i) => (i === negra ? 'negro' : 'blanco')),
  });
  assert.deepEqual(vistas, [
    esperada(417, 209, 2),
    esperada(209, 417, 0),
    esperada(417, 209, 1),
    esperada(209, 417, 3),
  ]);
});

test('PDF a imagen: JPG, y la hoja enorme se achica a 12 megapíxeles', async () => {
  const visto = await pestana.evaluar(`(async () => {
    const { clave } = await pedidos.agregar(${bytes(pdfDePaginas([[2000, 2000]]))});
    const hoja = { archivo: clave, pagina: 1, giro: 0 };
    const enorme = await mesa.hojaAImagen(pedidos, hoja, { ppp: 300, tipo: 'jpg' });
    const otra = { ...hoja, pagina: 2 };
    const falta = await mesa.hojaAImagen(pedidos, otra, { ppp: 100, tipo: 'jpg' });
    await pedidos.soltar(clave);
    return { enorme: await mirar(enorme.datos), falta };
  })()`);
  assert.deepEqual(visto.falta, { ok: false, error: -3 });
  assert.deepEqual([visto.enorme.tipo, visto.enorme.ancho, visto.enorme.alto], [
    'image/jpeg', 3464, 3464,
  ]);
  assert.deepEqual(visto.enorme.esquinas, ['blanco', 'blanco', 'negro', 'blanco']);
});

test('un WebP con pérdida pasa a JPG con sus colores y su medida', async () => {
  const visto = await pestana.evaluar(`(async () => {
    const lienzo = new OffscreenCanvas(40, 20);
    const pincel = lienzo.getContext('2d', { alpha: false });
    pincel.fillStyle = '#f00';
    pincel.fillRect(0, 0, 20, 20);
    pincel.fillStyle = '#00f';
    pincel.fillRect(20, 0, 20, 20);
    const foto = await lienzo.convertToBlob({ type: 'image/webp', quality: 0.9 });
    const bytes = new Uint8Array(await foto.arrayBuffer());
    const { archivo } = await mesa.paraMotor({ tipo: 'webp', bytes });
    const { clave, paginas } = await pedidos.agregar(bytes);
    const { ancho, alto } = await pedidos.medir(clave, 1);
    const { imagen } = await pedidos.dibujar(clave, 1, 100);
    const pixel = (x) => [...imagen.slice(4 * x, 4 * x + 3)].map((c) => Math.round(c / 255));
    return [archivo.tipo, mesa.tipoDe(archivo.bytes), paginas, ancho, alto, pixel(10), pixel(90)];
  })()`);
  assert.deepEqual(visto, ['jpg', 'jpg', 1, 792, 396, [1, 0, 0], [0, 0, 1]]);
});

test('PNG y WebP pasan a pixeles; lo que no se puede abrir lo dice', async () => {
  const visto = await pestana.evaluar(`(async () => {
    const salida = {};
    for (const [tipo, mime] of [['png', 'image/png'], ['webp', 'image/webp']]) {
      const bytes = await imagen(mime, 40, 20);
      const reconocido = await mesa.reconocer(bytes);
      const { archivo } = await mesa.paraMotor({ tipo, bytes });
      const { ancho, alto } = archivo;
      const pixel = (x) => [...archivo.bytes.slice(4 * x, 4 * x + 4)];
      salida[tipo] = { reconocido, ancho, alto, largo: archivo.bytes.length,
        rojo: pixel(2)[0] > 250 && pixel(2)[2] < 5, azul: pixel(37)[2] > 250 && pixel(37)[0] < 5 };
    }
    const enorme = await imagen('image/png', 4, 2);
    new DataView(enorme.buffer).setUint32(16, 20000);
    new DataView(enorme.buffer).setUint32(20, 20000);
    salida.enorme = await mesa.reconocer(enorme);
    salida.rota = await mesa.reconocer((await imagen('image/png', 40, 20)).slice(0, 40));
    const texto = new TextEncoder();
    const caja = (tipo, ...partes) => {
      const cuerpo = partes.flatMap((parte) => [...parte]);
      return [0, 0, 0, 8 + cuerpo.length, ...texto.encode(tipo), ...cuerpo];
    };
    const ispe = caja('ispe', [0, 0, 0, 0, 0, 0, 0, 64, 0, 0, 0, 64]);
    const heic = [...caja('ftyp', texto.encode('heic')),
      ...caja('meta', [0, 0, 0, 0], caja('iprp', caja('ipco', ispe)))];
    salida.heic = await mesa.reconocer(new Uint8Array(heic));
    return salida;
  })()`);
  const bien = (tipo) => ({
    reconocido: { ok: true, tipo },
    ancho: 40,
    alto: 20,
    largo: 40 * 20 * 4,
    rojo: true,
    azul: true,
  });
  assert.deepEqual(visto, {
    png: bien('png'),
    webp: bien('webp'),
    enorme: { ok: false, error: -4 },
    rota: { ok: false, error: -8 },
    heic: { ok: false, error: 'sin-heic' },
  });
});

const NUMERAR = `{
  vertical: 'abajo', horizontal: 'derecha', formato: 'pagina', inicio: 3, tamano: 12,
}`;

// El motor de dibujo lo abre; el que arma no sabe si lo ilegible usa la letra de la otra hoja.
const ILEGIBLE = armarPdf([
  '<< /Type /Catalog /Pages 2 0 R >>',
  `<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 100 100]
    /Resources << /Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>`,
  '<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>',
  '<< /Type /Page /Parent 2 0 R >>',
  flujo('????', '/Filter /Raro'),
]);

test('una imagen entra como PDF: tiene miniatura, medida y también sale como imagen', async () => {
  const visto = await pestana.evaluar(`(async () => {
    const vistas = [];
    for (const [tipo, ancho, alto] of [['image/png', 40, 20], ['image/jpeg', 40, 20], ['image/webp', 20, 40]]) {
      const { clave, tipo: suyo, paginas } = await pedidos.agregar(await imagen(tipo, ancho, alto));
      const { ancho: puntos, alto: altura } = await pedidos.medir(clave, 1);
      const dibujo = await pedidos.dibujar(clave, 1, 100);
      const pixel = (x) => [...dibujo.imagen.slice(4 * x, 4 * x + 3)].map((c) => Math.round(c / 255));
      const hoja = { archivo: clave, pagina: 1, giro: 0 };
      const { datos } = await mesa.hojaAImagen(pedidos, hoja, { ppp: 100, tipo: 'png' });
      const { ancho: enPng } = await mirar(datos);
      vistas.push([suyo, paginas, puntos, altura, pixel(10), pixel(90), enPng]);
    }
    return vistas;
  })()`);
  const [rojo, azul] = [[1, 0, 0], [0, 0, 1]];
  assert.deepEqual(visto, [
    ['png', 1, 792, 396, rojo, azul, 1100],
    ['jpg', 1, 792, 396, rojo, azul, 1100],
    ['webp', 1, 396, 792, rojo, azul, 550],
  ]);
});

test('exportar arma las hojas pedidas, con la numeración seguida y la marca', async () => {
  const visto = await pestana.evaluar(`(async () => {
    let estado = mesa.mesaVacia();
    const archivos = [
      ['uno.pdf', ${bytes(HOJAS)}],
      ['foto.png', await imagen('image/png', 40, 20)],
      ['foto.jpg', await imagen('image/jpeg', 20, 40)],
    ];
    for (const [nombre, datos] of archivos) {
      const { clave, tipo, paginas } = await pedidos.agregar(datos);
      estado = mesa.agregarArchivo(estado, { clave, nombre, tipo, paginas });
    }
    globalThis.estado = mesa.girar(estado, [estado.hojas[1].clave]);
    const [pdf1, pdf2, png, jpg] = globalThis.estado.hojas;
    const pedido = mesa.paraExportar([[png, pdf2], [jpg, pdf1]]);
    const marca = { texto: 'Borrador ñ', tamano: 40, opacidad: 0.5 };
    const sellos = { numerar: ${NUMERAR}, marca };
    const { ok, salidas, formularios } = await pedidos.exportar(pedido, sellos);
    const medidas = [];
    for (const salida of salidas) {
      const { clave, paginas } = await pedidos.agregar(salida);
      const suyas = [];
      for (let pagina = 1; pagina <= paginas; pagina++) {
        const { ancho, alto } = await pedidos.medir(clave, pagina);
        suyas.push([ancho, alto]);
      }
      medidas.push(suyas);
    }
    const otra = await pedidos.exportar(pedido);
    const enLista = ({ salidas }) => salidas.map((salida) => [...salida]);
    return { ok, formularios, medidas, con: enLista({ salidas }), sin: enLista(otra) };
  })()`);
  const sellos = (salidas) => salidas.map((salida) => sellosDe(Uint8Array.from(salida)).sort());
  assert.equal(visto.ok, true);
  assert.equal(visto.formularios, true);
  assert.deepEqual(visto.medidas, [
    [[792, 396], [100, 200]],
    [[396, 792], [612, 792]],
  ]);
  const marcas = ['Borrador ñ', 'Borrador ñ'];
  assert.deepEqual(sellos(visto.con), [
    [...marcas, 'Página 3 de 6', 'Página 4 de 6'],
    [...marcas, 'Página 5 de 6', 'Página 6 de 6'],
  ]);
  // Cada exportación estrena motor: nada queda de la anterior.
  assert.deepEqual(sellos(visto.sin), [[], []]);
});

test('exportar: cada error llega con su código y el archivo que fue', async () => {
  const visto = await pestana.evaluar(`(async () => {
    const [pdf] = estado.hojas;
    const exportar = (hojas, sellos) => pedidos.exportar(mesa.paraExportar([hojas]), sellos);
    const marca = (texto) => ({ marca: { texto, tamano: 40, opacidad: 0.5 } });
    const numerar = (cambio) => ({ numerar: { ...${NUMERAR}, ...cambio } });
    const ilegible = await pedidos.agregar(${bytes(ILEGIBLE)});
    return {
      clave: pdf.archivo,
      ilegible: await exportar([{ ...pdf, archivo: ilegible.clave }]),
      pagina: await exportar([{ ...pdf, pagina: 5 }]),
      cero: await exportar([{ ...pdf, pagina: 0 }]),
      giro: await exportar([{ ...pdf, giro: 45 }]),
      vertical: await exportar([pdf], numerar({ vertical: 'medio' })),
      inicio: await exportar([pdf], numerar({ inicio: -1 })),
      tamano: await exportar([pdf], numerar({ tamano: 100 })),
      texto: await exportar([pdf], marca('')),
      sinHojas: await exportar([]),
      ajeno: await exportar([{ ...pdf, archivo: 999 }]),
    };
  })()`);
  const { clave } = visto;
  const fallo = (error, archivo) => ({ ok: false, error, ...(archivo && { archivo }) });
  assert.deepEqual(visto, {
    clave,
    ilegible: fallo(-5),
    pagina: fallo(-3),
    cero: fallo(-3, clave),
    giro: fallo(-3, clave),
    vertical: fallo(-4),
    inicio: fallo(-4),
    tamano: fallo(-4),
    texto: fallo(-6),
    sinHojas: fallo(-7),
    ajeno: fallo('cancelado'),
  });
});

test('empacar guarda cada nombre y su contenido', async () => {
  const [ok, zip, largo] = await pestana.evaluar(`(async () => {
    const lista = [{ nombre: 'año.pdf', bytes: ${bytes([1, 2, 3])} },
      { nombre: 'b.jpg', bytes: ${bytes([])} }];
    const respuesta = await pedidos.empacar(lista);
    return [respuesta.ok, [...respuesta.bytes], lista[0].bytes.length];
  })()`);
  assert.deepEqual([ok, largo], [true, 3]);
  assert.deepEqual(dentroDelZip(Uint8Array.from(zip)), [['año.pdf', [1, 2, 3]], ['b.jpg', []]]);
});

test('vaciar corta lo que está en curso y la mesa sigue sirviendo', async () => {
  const visto = await pestana.evaluar(`(async () => {
    const [pdf] = estado.hojas;
    const enCurso = [
      pedidos.dibujar(pdf.archivo, 1, 3000),
      pedidos.exportar(mesa.paraExportar([[pdf]])),
      imagen('image/png', 900, 900).then((datos) => pedidos.agregar(datos)),
    ];
    await new Promise((listo) => setTimeout(listo));
    pedidos.vaciar();
    const cortados = await Promise.all(enCurso.slice(0, 2));
    await enCurso[2];
    const { clave } = await pedidos.agregar(${bytes(pdfDePaginas())});
    const dibujo = await pedidos.dibujar(clave, 1, 100);
    return [...cortados, (await pedidos.dibujar(pdf.archivo, 1, 100)).error, dibujo.ok];
  })()`);
  const cancelado = { ok: false, error: 'cancelado' };
  assert.deepEqual(visto, [cancelado, cancelado, 'cancelado', true]);
});

test('descargar arma la liga de un archivo blob: bajo la política del sitio', async () => {
  const visto = await pestana.evaluar(`(() => {
    const vistas = [];
    const original = HTMLAnchorElement.prototype.click;
    // Sin descargar de verdad: se anota a dónde apuntaba.
    HTMLAnchorElement.prototype.click = function () { vistas.push([this.href, this.download]); };
    mesa.descargar(${bytes([37, 80, 68, 70])}, mesa.nombreDeSalida('../informe.pdf', 'pdf'));
    HTMLAnchorElement.prototype.click = original;
    return { vistas, enLaPagina: document.querySelectorAll('a[download]').length };
  })()`);
  const [[direccion, nombre]] = visto.vistas;
  assert.match(direccion, /^blob:http:\/\/127\.0\.0\.1:\d+\//);
  assert.equal(nombre, 'informe.pdf');
  assert.equal(visto.enLaPagina, 0);
  assert.deepEqual(pestana.errores, []);
});
