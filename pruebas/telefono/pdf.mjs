// PDF de prueba hechos en memoria; lo usan la página de diagnóstico y las pruebas.
// Un byte por carácter: así caben también los flujos cifrados.
const codificar = (texto) => Uint8Array.from(texto, (c) => c.charCodeAt(0));

export function armarPdf(objetos, trailer = '') {
  let pdf = '%PDF-1.7\n';
  const posiciones = objetos.map((cuerpo, indice) => {
    const posicion = pdf.length;
    pdf += `${indice + 1} 0 obj\n${cuerpo}\nendobj\n`;
    return `${String(posicion).padStart(10, '0')} 00000 n \n`;
  });
  const total = objetos.length + 1;
  const tabla = pdf.length;
  pdf += `xref\n0 ${total}\n0000000000 65535 f \n${posiciones.join('')}`;
  pdf += `trailer\n<< /Size ${total} /Root 1 0 R ${trailer}>>\nstartxref\n${tabla}\n%%EOF\n`;
  return codificar(pdf);
}

export const flujo = (contenido, claves = '') =>
  `<< /Length ${contenido.length} ${claves} >>\nstream\n${contenido}\nendstream`;

// Cada página lleva negro el cuarto de abajo a la izquierda, para comprobar lo dibujado.
export const cuartoNegro = (ancho, alto) => `0 g 0 0 ${ancho / 2} ${alto / 2} re f`;

export function pdfDePaginas(medidas = [[612, 792]], { giro = 0 } = {}) {
  const hijos = medidas.map((_, i) => `${3 + 2 * i} 0 R`).join(' ');
  return armarPdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    `<< /Type /Pages /Kids [${hijos}] /Count ${medidas.length} >>`,
    ...medidas.flatMap(([ancho, alto], i) => [
      `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${ancho} ${alto}] /Rotate ${giro} /Contents ${4 + 2 * i} 0 R >>`,
      flujo(cuartoNegro(ancho, alto)),
    ]),
  ]);
}
