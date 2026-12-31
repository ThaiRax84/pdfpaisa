// El estado de la mesa. Ninguna función cambia el que recibe: devuelve uno nuevo.
const PASOS = 100;
const RANGO = /^(\d+)\s*(-\s*(\d+)?)?$/;
const EJEMPLO = 'Escribe algo como 1-3, 5, 8-';

export const mesaVacia = () => ({
  archivos: [],
  hojas: [],
  elegidas: new Set(),
  pasado: [],
  futuro: [],
});

const foto = ({ archivos, hojas }) => ({ archivos, hojas });

const conElegidas = (estado, claves) => ({ ...estado, elegidas: new Set(claves) });

// Una hoja que ya no está deja de estar elegida.
const poner = (estado, { archivos, hojas }) =>
  conElegidas(
    { ...estado, archivos, hojas },
    hojas.filter(({ clave }) => estado.elegidas.has(clave)).map(({ clave }) => clave),
  );

const cambiar = (estado, cambio) => ({
  ...poner(estado, { ...foto(estado), ...cambio }),
  pasado: [...estado.pasado, foto(estado)].slice(-PASOS),
  futuro: [],
});

// La clave no se puede repetir en toda la vida de la mesa: de ella salen las de las hojas.
export function agregarArchivo(estado, { clave, nombre, tipo, paginas }) {
  const nuevas = Array.from({ length: paginas }, (_, i) => ({
    clave: `${clave}:${i + 1}`,
    archivo: clave,
    pagina: i + 1,
    giro: 0,
  }));
  return cambiar(estado, {
    archivos: [...estado.archivos, { clave, nombre, tipo, paginas }],
    hojas: [...estado.hojas, ...nuevas],
  });
}

export function quitarArchivo(estado, clave) {
  if (!estado.archivos.some((archivo) => archivo.clave === clave)) return estado;
  return cambiar(estado, {
    archivos: estado.archivos.filter((archivo) => archivo.clave !== clave),
    hojas: estado.hojas.filter((hoja) => hoja.archivo !== clave),
  });
}

export function quitarHojas(estado, claves) {
  const fuera = new Set(claves);
  const hojas = estado.hojas.filter(({ clave }) => !fuera.has(clave));
  return hojas.length === estado.hojas.length ? estado : cambiar(estado, { hojas });
}

export function girar(estado, claves, grados = 90) {
  const cuales = new Set(claves);
  if (grados % 360 === 0 || !estado.hojas.some(({ clave }) => cuales.has(clave))) return estado;
  const girada = (hoja) => ({ ...hoja, giro: (((hoja.giro + grados) % 360) + 360) % 360 });
  return cambiar(estado, {
    hojas: estado.hojas.map((hoja) => (cuales.has(hoja.clave) ? girada(hoja) : hoja)),
  });
}

// `posicion` es el lugar que ocupa la primera del grupo ya movido; 0 es el principio.
export function mover(estado, claves, posicion) {
  const cuales = new Set(claves);
  const grupo = estado.hojas.filter(({ clave }) => cuales.has(clave));
  const resto = estado.hojas.filter(({ clave }) => !cuales.has(clave));
  const corte = Math.max(posicion, 0);
  const hojas = [...resto.slice(0, corte), ...grupo, ...resto.slice(corte)];
  const igual = hojas.every((hoja, i) => hoja === estado.hojas[i]);
  return igual ? estado : cambiar(estado, { hojas });
}

// Vaciar no se deshace: tampoco queda el historial, que conserva los archivos quitados.
export const vaciar = mesaVacia;

export function elegir(estado, clave) {
  const elegidas = new Set(estado.elegidas);
  const existe = estado.hojas.some((hoja) => hoja.clave === clave);
  if (!elegidas.delete(clave) && existe) elegidas.add(clave);
  return { ...estado, elegidas };
}

export function elegirRango(estado, desde, hasta) {
  const [primera, ultima] = [desde, hasta]
    .map((buscada) => estado.hojas.findIndex(({ clave }) => clave === buscada))
    .sort((a, b) => a - b);
  if (primera < 0) return estado;
  const rango = estado.hojas.slice(primera, ultima + 1).map(({ clave }) => clave);
  return conElegidas(estado, [...estado.elegidas, ...rango]);
}

export const elegirTodas = (estado) =>
  conElegidas(estado, estado.hojas.map(({ clave }) => clave));

export const elegirNinguna = (estado) => conElegidas(estado, []);

export function deshacer(estado) {
  const anterior = estado.pasado.at(-1);
  if (!anterior) return estado;
  return {
    ...poner(estado, anterior),
    pasado: estado.pasado.slice(0, -1),
    futuro: [foto(estado), ...estado.futuro],
  };
}

export function rehacer(estado) {
  const [siguiente, ...futuro] = estado.futuro;
  if (!siguiente) return estado;
  return { ...poner(estado, siguiente), pasado: [...estado.pasado, foto(estado)], futuro };
}

// Un archivo que no está aquí ya no puede volver ni con deshacer o rehacer: se puede soltar.
export const archivosEnUso = (estado) =>
  new Set(
    [estado, ...estado.pasado, ...estado.futuro].flatMap(({ archivos }) =>
      archivos.map(({ clave }) => clave),
    ),
  );

export const todoJunto = ({ hojas }) => [hojas];

export const soloElegidas = ({ hojas, elegidas }) => [
  hojas.filter(({ clave }) => elegidas.has(clave)),
];

export function cadaN({ hojas }, n) {
  if (!Number.isInteger(n) || n < 1) {
    throw new RangeError('Cada archivo lleva un número entero de hojas, desde 1.');
  }
  return Array.from({ length: Math.ceil(hojas.length / n) }, (_, i) =>
    hojas.slice(i * n, (i + 1) * n),
  );
}

export const unaPorHoja = (estado) => cadaN(estado, 1);

// Los números son lugares en la mesa, desde 1; cada rango sale como un archivo.
export function porRangos({ hojas }, texto) {
  return texto.split(',').map((parte) => {
    const escrito = parte.trim();
    const [, desde, guion, hasta] = escrito.match(RANGO) ?? [];
    if (!desde) {
      throw new RangeError(
        escrito ? `«${escrito}» no es un rango. ${EJEMPLO}` : `Falta un rango. ${EJEMPLO}`,
      );
    }
    const primera = Number(desde);
    const ultima = Number(hasta ?? (guion ? hojas.length : primera));
    if (primera < 1 || primera > hojas.length || ultima > hojas.length) {
      throw new RangeError(`«${escrito}» se sale: las hojas van de la 1 a la ${hojas.length}.`);
    }
    if (ultima < primera) {
      throw new RangeError(`«${escrito}» está al revés: va del número menor al mayor.`);
    }
    return hojas.slice(primera - 1, ultima);
  });
}

// El motor nombra cada archivo por su posición, y solo viajan los que alguna salida usa.
export function paraExportar(salidas) {
  const claves = [...new Set(salidas.flat().map(({ archivo }) => archivo))];
  const posicion = new Map(claves.map((clave, i) => [clave, i]));
  return {
    claves,
    salidas: salidas.map((hojas) =>
      hojas.map(({ archivo, pagina, giro }) => ({ archivo: posicion.get(archivo), pagina, giro })),
    ),
  };
}

// Los números que lleva cada salida: siguen de un archivo al siguiente. Para que cada uno empiece de
// nuevo, basta con devolver `salidas.map((hojas) => ({ hojas, inicio, total: inicio + hojas.length - 1 }))`.
export function conNumeros(salidas, inicio = 1) {
  const total = inicio + salidas.flat().length - 1;
  let siguiente = inicio;
  return salidas.map((hojas) => {
    const suyo = siguiente;
    siguiente += hojas.length;
    return { hojas, inicio: suyo, total };
  });
}
