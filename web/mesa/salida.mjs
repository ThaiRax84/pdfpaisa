// Lo que sale de la mesa: descargas, imágenes de las páginas y nombres de archivo.
const TOPE_PIXELES = 12_000_000;
const LADO_MAXIMO = 65_535;
const TIPOS = {
  pdf: 'application/pdf',
  zip: 'application/zip',
  png: 'image/png',
  jpg: 'image/jpeg',
};
const EXTENSION_DE_ENTRADA = /\.(pdf|jpe?g|png|webp|heic|heif)$/i;
// Los controles de dirección de texto pueden disfrazar la extensión.
const PROHIBIDOS = /[\p{Cc}\p{Bidi_Control}<>:"/\\|?*]/gu;

export function nombreLimpio(nombre) {
  const limpio = nombre
    .replace(EXTENSION_DE_ENTRADA, '')
    .replace(PROHIBIDOS, ' ')
    .replace(/\s+/g, ' ');
  const corto = Array.from(limpio.replace(/^[. ]+/, '')).slice(0, 100).join('');
  return corto.replace(/[. ]+$/, '') || 'documento';
}

export function nombreDeSalida(original, extension, numero = 1, total = 1) {
  const sufijo = total > 1 ? `-${String(numero).padStart(String(total).length, '0')}` : '';
  return `${nombreLimpio(original)}${sufijo}.${extension}`;
}

const entregadas = new Set();

function soltar(direccion) {
  URL.revokeObjectURL(direccion);
  entregadas.delete(direccion);
}

export function descargar(datos, nombre) {
  const tipo = TIPOS[nombre.slice(nombre.lastIndexOf('.') + 1)];
  const direccion = URL.createObjectURL(new Blob([datos], { type: tipo }));
  const liga = document.createElement('a');
  liga.href = direccion;
  liga.download = nombre;
  liga.click();
  entregadas.add(direccion);
  // No hay aviso de descarga terminada, y Safari lee la dirección después del clic.
  setTimeout(soltar, 60_000, direccion);
}

// Las descargas entregadas, sin esperar su minuto.
export const soltarDescargas = () => entregadas.forEach(soltar);

// Ancho en pixeles de una hoja medida en puntos, achicado hasta que quepa en el tope.
export function anchoAPpp({ ancho, alto }, ppp) {
  const altoDe = (pixeles) => Math.max(1, Math.round((alto * pixeles) / ancho));
  const tope = Math.min(
    Math.sqrt((TOPE_PIXELES * ancho) / alto),
    (LADO_MAXIMO * ancho) / alto,
    LADO_MAXIMO,
  );
  let pixeles = Math.max(1, Math.min(Math.round((ancho * ppp) / 72), Math.floor(tope)));
  while (pixeles > 1 && pixeles * altoDe(pixeles) > TOPE_PIXELES) pixeles -= 1;
  return pixeles;
}

export async function aImagen({ ancho, alto, imagen }, tipo, giro = 0) {
  const acostada = giro % 180 !== 0;
  const lienzo = new OffscreenCanvas(acostada ? alto : ancho, acostada ? ancho : alto);
  const pincel = lienzo.getContext('2d');
  const pixeles = new Uint8ClampedArray(imagen.buffer, imagen.byteOffset, imagen.length);
  const mapa = await createImageBitmap(new ImageData(pixeles, ancho, alto));
  pincel.imageSmoothingEnabled = false;
  pincel.translate(lienzo.width / 2, lienzo.height / 2);
  pincel.rotate((giro * Math.PI) / 180);
  pincel.drawImage(mapa, -ancho / 2, -alto / 2);
  mapa.close();
  return lienzo.convertToBlob({ type: TIPOS[tipo], quality: 0.92 });
}

// PDF a imagen: la hoja como se ve en la mesa, a 100, 150 o 300 puntos por pulgada.
export async function hojaAImagen(pedidos, { archivo, pagina, giro }, { ppp, tipo, signal }) {
  const medida = await pedidos.medir(archivo, pagina, { signal });
  if (!medida.ok) return medida;
  const dibujo = await pedidos.dibujar(archivo, pagina, anchoAPpp(medida, ppp), { signal });
  if (!dibujo.ok) return dibujo;
  return { ok: true, datos: await aImagen(dibujo, tipo, giro) };
}
