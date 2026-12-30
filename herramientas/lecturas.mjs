// Un mismo texto se puede escribir de muchas maneras: aquí se lee como lo lee el navegador.

// Todas las entidades con nombre que dan un signo ASCII; ninguna da una letra suelta.
const ENTIDADES = {
  Tab: '\t', NewLine: '\n', excl: '!', quot: '"', QUOT: '"', num: '#', dollar: '$', percnt: '%',
  amp: '&', AMP: '&', apos: "'", lpar: '(', rpar: ')', ast: '*', midast: '*', plus: '+', comma: ',',
  period: '.', sol: '/', colon: ':', semi: ';', lt: '<', LT: '<', equals: '=', gt: '>', GT: '>',
  quest: '?', commat: '@', lsqb: '[', lbrack: '[', bsol: '\\', rsqb: ']', rbrack: ']', Hat: '^',
  lowbar: '_', UnderBar: '_', grave: '`', DiacriticalGrave: '`', fjlig: 'fj', lcub: '{', lbrace: '{',
  verbar: '|', vert: '|', VerticalLine: '|', rcub: '}', rbrace: '}',
};

const letra = (escrita, base) => {
  const codigo = Number.parseInt(escrita, base);
  return codigo <= 0x10ffff ? String.fromCodePoint(codigo) : '\ufffd';
};

const comoHtml = (texto) =>
  texto.replace(/&(?:#x([\da-f]+)|#(\d+)|(\w+));?/gi, (entera, hexadecimal, decimal, nombre) => {
    if (nombre) return ENTIDADES[nombre] ?? entera;
    return hexadecimal ? letra(hexadecimal, 16) : letra(decimal, 10);
  });

const DE_CONTROL = { b: '\b', f: '\f', n: '\n', r: '\r', t: '\t', v: '\v', '\n': '' };

const comoJavaScript = (texto) =>
  texto.replace(
    /\\(?:u\{([\da-f]+)\}|u([\da-f]{4})|x([\da-f]{2})|([0-7]{1,3})|([^]))/gi,
    (_, larga, fija, corta, octal, signo) => {
      if (signo) return DE_CONTROL[signo] ?? signo;
      return octal ? letra(octal, 8) : letra(larga ?? fija ?? corta, 16);
    },
  );

const comoCss = (texto) =>
  texto.replace(/\\(?:([\da-f]{1,6})\s?|([^]))/gi, (_, codigo, signo) =>
    codigo ? letra(codigo, 16) : signo,
  );

/** El texto como está escrito y como queda al leerlo de cada manera, sin repetir. */
export function lecturas(texto) {
  const html = comoHtml(texto);
  const javaScript = comoJavaScript(texto);
  return [
    ...new Set([
      texto,
      html,
      javaScript,
      comoCss(texto),
      comoJavaScript(html),
      comoHtml(javaScript),
      comoCss(html),
    ]),
  ];
}
