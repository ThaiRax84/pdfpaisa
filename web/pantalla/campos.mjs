// Los campos donde la persona escribe: qué vale en cada uno y cómo se le dice que algo está mal.

const pideEntero = ([minimo, maximo]) => `Escribe un número entero del ${minimo} al ${maximo}.`;

// Un número vale o no vale: nunca se cambia por otro.
export function leerEntero(texto, [minimo, maximo]) {
  const numero = /^\d+$/.test(texto) ? Number(texto) : NaN;
  return numero >= minimo && numero <= maximo ? numero : NaN;
}

export const errorDeEntero = (numero, limites) => (Number.isNaN(numero) ? pideEntero(limites) : '');

// El texto sigue a lo escrito, pero en voz alta se dice una sola vez: cuando aparece.
export function mostrarError(campo, texto) {
  const lugar = document.getElementById(`error-${campo}`);
  if (lugar.textContent !== texto) {
    lugar.setAttribute('aria-live', lugar.textContent && texto ? 'off' : 'polite');
    lugar.textContent = texto;
  }
  document.getElementById(campo)?.setAttribute('aria-invalid', Boolean(texto));
}
