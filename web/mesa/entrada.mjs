// Reconoce los archivos de la persona por sus primeros bytes, nunca por su nombre.
const TOPE_PIXELES = 100_000_000;
const MARCAS_HEIC = new Set(['heic', 'heix', 'heim', 'heis', 'hevc', 'hevx', 'mif1', 'msf1']);
const PNG = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
const DIRECTOS = new Set(['pdf', 'jpg']);
const CALIDAD_JPG = 0.92;
const ALFA_EN_HEIC = ['auxiliary:alpha', 'hevc:2015:auxid:1'];

const empieza = (bytes, firma, desde = 0) => firma.every((valor, i) => bytes[desde + i] === valor);
const letras = (bytes, desde, largo) =>
  String.fromCharCode(...bytes.subarray(desde, desde + largo));
const vista = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);

export function tipoDe(bytes) {
  if (empieza(bytes, [0xff, 0xd8, 0xff])) return 'jpg';
  if (empieza(bytes, PNG)) return 'png';
  if (letras(bytes, 0, 4) === 'RIFF' && letras(bytes, 8, 4) === 'WEBP') return 'webp';
  if (letras(bytes, 4, 4) === 'ftyp' && MARCAS_HEIC.has(letras(bytes, 8, 4))) return 'heic';
  // Los lectores de PDF aceptan basura antes de la cabecera, dentro del primer KB.
  if (letras(bytes, 0, 1024).includes('%PDF-')) return 'pdf';
  return null;
}

// Las cabeceras se leen de una copia rellena de ceros: un archivo cortado da medida cero.
const cabecera = (bytes) => {
  const inicio = new Uint8Array(32);
  inicio.set(bytes.subarray(0, inicio.length));
  return inicio;
};

function medidaPng(bytes) {
  const inicio = cabecera(bytes);
  if (letras(inicio, 12, 4) !== 'IHDR') return null;
  return [vista(inicio).getUint32(16), vista(inicio).getUint32(20)];
}

function medidaWebp(bytes) {
  const inicio = cabecera(bytes);
  const datos = vista(inicio);
  const trozo = letras(inicio, 12, 4);
  if (trozo === 'VP8 ' && empieza(inicio, [0x9d, 0x01, 0x2a], 23)) {
    return [datos.getUint16(26, true) & 0x3fff, datos.getUint16(28, true) & 0x3fff];
  }
  if (trozo === 'VP8L' && inicio[20] === 0x2f) {
    const bits = datos.getUint32(21, true);
    return [(bits & 0x3fff) + 1, ((bits >>> 14) & 0x3fff) + 1];
  }
  if (trozo === 'VP8X') {
    return [24, 27].map((desde) => (datos.getUint32(desde, true) & 0xffffff) + 1);
  }
  return null;
}

// Las cajas de un archivo HEIC: largo, tipo y contenido. Un largo que no cabe corta el recorrido.
function* cajas(bytes, desde, hasta) {
  const datos = vista(bytes);
  while (desde + 8 <= hasta) {
    let largo = datos.getUint32(desde);
    let antes = 8;
    if (largo === 1 && desde + 16 <= hasta) {
      largo = Number(datos.getBigUint64(desde + 8));
      antes = 16;
    } else if (largo === 0) {
      largo = hasta - desde;
    }
    if (largo < antes || desde + largo > hasta) return;
    yield { tipo: letras(bytes, desde + 4, 4), desde: desde + antes, hasta: desde + largo };
    desde += largo;
  }
}

function buscar(bytes, [tipo, ...resto], desde = 0, hasta = bytes.length) {
  const halladas = [...cajas(bytes, desde, hasta)].filter((caja) => caja.tipo === tipo);
  if (!resto.length) return halladas;
  // `meta` lleva cuatro bytes de versión antes de sus cajas.
  const salto = tipo === 'meta' ? 4 : 0;
  return halladas.flatMap((caja) => buscar(bytes, resto, caja.desde + salto, caja.hasta));
}

function medidaHeic(bytes) {
  const datos = vista(bytes);
  const medidas = buscar(bytes, ['meta', 'iprp', 'ipco', 'ispe'])
    .filter(({ desde, hasta }) => hasta - desde >= 12)
    .map(({ desde }) => [datos.getUint32(desde + 4), datos.getUint32(desde + 8)]);
  // Las menores son miniaturas o mosaicos de la foto.
  return medidas.sort((a, b) => b[0] * b[1] - a[0] * a[1])[0] ?? null;
}

// Los tipos de los trozos de un WebP. Los cuadros de una animación traen los suyos adentro.
function* trozosWebp(bytes, desde = 12) {
  const datos = vista(bytes);
  while (desde + 8 <= bytes.length) {
    const tipo = letras(bytes, desde, 4);
    yield tipo;
    const largo = datos.getUint32(desde + 4, true);
    desde += tipo === 'ANMF' ? 24 : 8 + largo + (largo % 2);
  }
}

function webpEsFoto(bytes) {
  const conTransparencia = letras(bytes, 12, 4) === 'VP8X' && bytes[20] & 0x10;
  const imagen = [...trozosWebp(bytes)].find((tipo) => tipo === 'VP8 ' || tipo === 'VP8L');
  return imagen === 'VP8 ' && !conTransparencia;
}

const heicEsFoto = (bytes) =>
  !buscar(bytes, ['meta', 'iprp', 'ipco', 'auxC']).some(({ desde, hasta }) => {
    const clase = letras(bytes, desde, Math.min(hasta - desde, 64));
    return ALFA_EN_HEIC.some((alfa) => clase.includes(alfa));
  });

// Las que ya perdieron detalle al guardarse y no tienen transparencia: como JPG pesan una fracción.
const ES_FOTO = { png: () => false, webp: webpEsFoto, heic: heicEsFoto };

const MEDIDAS = { png: medidaPng, webp: medidaWebp, heic: medidaHeic };

// La medida se lee antes de abrir: una imagen enorme agotaría la memoria al decodificarla.
function errorDeMedida(tipo, bytes) {
  const [ancho, alto] = MEDIDAS[tipo](bytes) ?? [0, 0];
  if (!ancho || !alto) return -8;
  return ancho * alto > TOPE_PIXELES ? -4 : null;
}

async function abrirImagen(tipo, bytes) {
  const error = errorDeMedida(tipo, bytes);
  if (error) return { ok: false, error };
  try {
    return { ok: true, mapa: await createImageBitmap(new Blob([bytes])) };
  } catch (fallo) {
    console.error(fallo);
    return { ok: false, error: tipo === 'heic' ? 'sin-heic' : -8 };
  }
}

export async function reconocer(bytes) {
  if (!bytes.length) return { ok: false, error: 'vacio' };
  const tipo = tipoDe(bytes);
  if (!tipo) return { ok: false, error: 'tipo-desconocido' };
  if (DIRECTOS.has(tipo)) return { ok: true, tipo };
  const abierta = await abrirImagen(tipo, bytes);
  if (!abierta.ok) return abierta;
  abierta.mapa.close();
  return { ok: true, tipo };
}

async function dibujada(mapa, esFoto) {
  const { width: ancho, height: alto } = mapa;
  try {
    const lienzo = new OffscreenCanvas(ancho, alto);
    const pincel = lienzo.getContext('2d', { willReadFrequently: !esFoto });
    pincel.drawImage(mapa, 0, 0);
    if (esFoto) {
      const jpg = await lienzo.convertToBlob({ type: 'image/jpeg', quality: CALIDAD_JPG });
      return { ok: true, archivo: { tipo: 'jpg', bytes: new Uint8Array(await jpg.arrayBuffer()) } };
    }
    const { data } = pincel.getImageData(0, 0, ancho, alto);
    const bytes = new Uint8Array(data.buffer);
    return { ok: true, archivo: { tipo: 'pixeles', bytes, ancho, alto } };
  } catch (fallo) {
    console.error(fallo);
    return { ok: false, error: -4 };
  } finally {
    mapa.close();
  }
}

// El motor recibe PDF y JPG tal cual; lo demás, ya como JPG o como pixeles.
export async function paraMotor({ tipo, bytes }) {
  if (DIRECTOS.has(tipo)) return { ok: true, archivo: { tipo, bytes } };
  const abierta = await abrirImagen(tipo, bytes);
  return abierta.ok ? dibujada(abierta.mapa, ES_FOTO[tipo](bytes)) : abierta;
}
