// La mesa en un Chrome de verdad: dibujo, imágenes, exportar y empacar. Pide dist/ ya construido.
// `armar.wasm` todavía no tiene exportar ni empacar: en los workers se cambia por uno de mentira.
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
import { pdfDePaginas } from './telefono/pdf.mjs';

// Sigue la tabla de la parte `unir`. Cada salida es un JSON de lo que recibió.
// Viaja como texto a cada worker: no puede usar nada de fuera.
function armarDeMentira() {
  const Real = WebAssembly.Instance;
  const falso = () => {
    const memory = new WebAssembly.Memory({ initial: 1 });
    const archivos = [];
    const salidas = [];
    const hechas = [];
    const zip = [];
    let libre = 16;
    let numerado = null;
    let marcado = null;
    let siguiente;
    // Crecer separa el ArrayBuffer anterior, igual que en el motor de verdad.
    const reservar = (largo) => {
      const puntero = libre;
      libre += largo;
      const falta = libre - memory.buffer.byteLength;
      if (falta > 0) memory.grow(Math.ceil(falta / 65536));
      return puntero;
    };
    const leer = (puntero, largo) => new Uint8Array(memory.buffer, puntero, largo).slice();
    const texto = (puntero, largo) => new TextDecoder().decode(leer(puntero, largo));
    const dejar = (valor) => {
      const bytes = new TextEncoder().encode(JSON.stringify(valor));
      const puntero = reservar(bytes.length);
      new Uint8Array(memory.buffer, puntero, bytes.length).set(bytes);
      hechas.push([puntero, bytes.length]);
    };
    const agregar = (archivo, paginas) => {
      archivos.push({ ...archivo, paginas });
      return paginas;
    };
    return {
      memory,
      reservar,
      contar: () => -1,
      agregar_pdf(puntero, largo) {
        const escrito = texto(puntero, largo);
        const error = escrito.match(/error=(-\d)/)?.[1];
        if (error) return Number(error);
        const formulario = escrito.includes('formulario');
        return agregar({ tipo: 'pdf', formulario }, Number(escrito.match(/paginas=(\d+)/)[1]));
      },
      agregar_jpg(puntero, largo) {
        return agregar({ tipo: 'jpg', bytes: [...leer(puntero, largo)] }, 1);
      },
      agregar_pixeles(puntero, largo, ancho, alto) {
        if (largo !== ancho * alto * 4) return -8;
        const primero = [...leer(puntero, 4)];
        return agregar({ tipo: 'pixeles', ancho, alto, primero }, 1);
      },
      formularios: () => Number(archivos.some((archivo) => archivo.formulario)),
      nueva_salida: () => salidas.push([]) - 1,
      pagina(archivo, pagina, giro) {
        if (pagina > archivos[archivo].paginas) return -3;
        salidas.at(-1).push([archivo, pagina, giro]);
        return 0;
      },
      numerar(...valores) {
        if (!(valores[4] >= 6 && valores[4] <= 72)) return -4;
        numerado = valores;
        return 0;
      },
      marcar(puntero, largo, tamano, opacidad) {
        const escrito = texto(puntero, largo);
        if (!escrito || escrito.includes('\n')) return -6;
        marcado = [escrito, tamano, opacidad];
        return 0;
      },
      exportar() {
        if (!salidas.length || salidas.some((hojas) => !hojas.length)) return -7;
        for (const hojas of salidas) dejar({ archivos, hojas, numerado, marcado });
        return salidas.length;
      },
      salida: (i) => hechas[i][0],
      largo_salida: (i) => hechas[i][1],
      nombre(puntero, largo) {
        siguiente = texto(puntero, largo);
        return 0;
      },
      contenido(puntero, largo) {
        zip.push([siguiente, [...leer(puntero, largo)]]);
        return 0;
      },
      empacar() {
        dejar(zip);
        return 0;
      },
    };
  };
  WebAssembly.Instance = class {
    constructor(modulo) {
      const deArmar = WebAssembly.Module.exports(modulo).some(({ name }) => name === 'contar');
      this.exports = deArmar ? falso() : new Real(modulo).exports;
    }
  };
}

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
  pestana = await chrome.abrirPagina({ antesDelWorker: `(${armarDeMentira})()` });
  await pestana.navegar(direccion);
  await pestana.evaluar(EN_LA_PAGINA);
});

after(async () => {
  await chrome?.cerrar();
  servidor?.kill();
  rmSync(carpeta, { recursive: true, force: true });
});

const bytes = (datos) => `new Uint8Array([${datos}])`;
// Una línea suelta al final, que los lectores de PDF pasan por alto y el motor de mentira lee.
const marcado = (pdf, nota) => Uint8Array.from([...pdf, ...new TextEncoder().encode(`%${nota}\n`)]);
const HOJAS = marcado(pdfDePaginas([[612, 792], [200, 100]]), 'paginas=2 formulario');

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

const JPG = [0xff, 0xd8, 0xff, 0xd9];
const NUMERAR = `{
  vertical: 'abajo', horizontal: 'derecha', formato: 'pagina', inicio: 3, tamano: 12,
}`;

test('exportar manda cada archivo, las hojas y los sellos, y recibe las salidas', async () => {
  const visto = await pestana.evaluar(`(async () => {
    let estado = mesa.mesaVacia();
    const archivos = [
      ['uno.pdf', ${bytes(HOJAS)}],
      ['foto.png', await imagen('image/png', 40, 20)],
      ['foto.jpg', ${bytes(JPG)}],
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
    const leer = (salida) => JSON.parse(new TextDecoder().decode(salida));
    const otra = await pedidos.exportar(pedido);
    return { ok, formularios, leidas: salidas.map(leer), sinSellos: leer(otra.salidas[0]) };
  })()`);
  const archivos = [
    { tipo: 'pixeles', ancho: 40, alto: 20, primero: [255, 0, 0, 255], paginas: 1 },
    { tipo: 'pdf', formulario: true, paginas: 2 },
    { tipo: 'jpg', bytes: JPG, paginas: 1 },
  ];
  const sellos = { numerado: [1, 2, 2, 3, 12], marcado: ['Borrador ñ', 40, 0.5] };
  assert.deepEqual(visto, {
    ok: true,
    formularios: true,
    leidas: [
      { archivos, hojas: [[0, 1, 0], [1, 2, 90]], ...sellos },
      { archivos, hojas: [[2, 1, 0], [1, 1, 0]], ...sellos },
    ],
    // Cada exportación estrena motor: nada queda de la anterior.
    sinSellos: { archivos, hojas: [[0, 1, 0], [1, 2, 90]], numerado: null, marcado: null },
  });
});

test('exportar: cada error llega con su código y el archivo que fue', async () => {
  const visto = await pestana.evaluar(`(async () => {
    const [pdf] = estado.hojas;
    const exportar = (hojas, sellos) => pedidos.exportar(mesa.paraExportar([hojas]), sellos);
    const marca = (texto) => ({ marca: { texto, tamano: 40, opacidad: 0.5 } });
    const numerar = (cambio) => ({ numerar: { ...${NUMERAR}, ...cambio } });
    const cerrado = await pedidos.agregar(
      ${bytes(marcado(pdfDePaginas(), 'error=-2'))});
    return {
      clave: pdf.archivo,
      cerrado: await exportar([pdf, { ...pdf, archivo: cerrado.clave }]),
      suClave: cerrado.clave,
      pagina: await exportar([{ ...pdf, pagina: 5 }]),
      cero: await exportar([{ ...pdf, pagina: 0 }]),
      giro: await exportar([{ ...pdf, giro: 45 }]),
      vertical: await exportar([pdf], numerar({ vertical: 'medio' })),
      inicio: await exportar([pdf], numerar({ inicio: -1 })),
      tamano: await exportar([pdf], numerar({ tamano: 100 })),
      texto: await exportar([pdf], marca('')),
      sinHojas: await exportar([]),
    };
  })()`);
  const { clave, suClave } = visto;
  const fallo = (error, archivo) => ({ ok: false, error, ...(archivo && { archivo }) });
  assert.deepEqual(visto, {
    clave,
    suClave,
    cerrado: fallo(-2, suClave),
    pagina: fallo(-3, clave),
    cero: fallo(-3, clave),
    giro: fallo(-3, clave),
    vertical: fallo(-4),
    inicio: fallo(-4),
    tamano: fallo(-4),
    texto: fallo(-6),
    sinHojas: fallo(-7),
  });
});

test('empacar manda cada nombre y su contenido', async () => {
  const zip = await pestana.evaluar(`(async () => {
    const lista = [{ nombre: 'año.pdf', bytes: ${bytes([1, 2, 3])} },
      { nombre: 'b.jpg', bytes: ${bytes([])} }];
    const respuesta = await pedidos.empacar(lista);
    const dentro = JSON.parse(new TextDecoder().decode(respuesta.bytes));
    return [respuesta.ok, dentro, lista[0].bytes.length];
  })()`);
  assert.deepEqual(zip, [true, [['año.pdf', [1, 2, 3]], ['b.jpg', []]], 3]);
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
