// Los campos donde la persona escribe: qué vale en cada uno y cómo se le dice que algo está mal.

const LETRAS_DE_LA_MARCA = 60;
// Con las que el motor puede escribir (`byte_winansi` en motor/armar/src/sellos.rs).
const DEL_MOTOR = new Set(
  new TextDecoder('windows-1252')
    .decode(Uint8Array.from({ length: 256 }, (_, byte) => byte))
    .replace(/\p{Cc}/gu, ''),
);
// Cada letra va con sus acentos sueltos: así se nombra entera.
const LETRAS = /.\p{M}*/gsu;
const NO_SE_VE = /^[\p{C}\p{Z}]/u;

const pideEntero = ([minimo, maximo]) => `Escribe un número entero del ${minimo} al ${maximo}.`;

// Un número vale o no vale: nunca se cambia por otro.
export function leerEntero(texto, [minimo, maximo]) {
  const numero = /^\d+$/.test(texto) ? Number(texto) : NaN;
  return numero >= minimo && numero <= maximo ? numero : NaN;
}

export const errorDeEntero = (numero, limites) => (Number.isNaN(numero) ? pideEntero(limites) : '');

export function errorDeMarca(texto) {
  if (!texto.trim()) return 'Escribe el texto de la marca de agua.';
  const letras = texto.normalize('NFC').match(LETRAS);
  if (letras.length > LETRAS_DE_LA_MARCA) {
    return `La marca de agua lleva hasta ${LETRAS_DE_LA_MARCA} letras y tiene ${letras.length}.`;
  }
  const ajena = letras.find((letra) => [...letra].some((signo) => !DEL_MOTOR.has(signo)));
  if (!ajena) return '';
  return NO_SE_VE.test(ajena)
    ? 'La marca de agua trae un signo que no se ve. Bórrala y escríbela otra vez para descargar.'
    : `La marca de agua no admite «${ajena}». Quítalo para descargar.`;
}

// El texto sigue a lo escrito, pero en voz alta se dice una sola vez: cuando aparece.
export function mostrarError(campo, texto) {
  const lugar = document.getElementById(`error-${campo}`);
  if (lugar.textContent !== texto) {
    lugar.setAttribute('aria-live', lugar.textContent && texto ? 'off' : 'polite');
    lugar.textContent = texto;
  }
  document.getElementById(campo)?.setAttribute('aria-invalid', Boolean(texto));
}
