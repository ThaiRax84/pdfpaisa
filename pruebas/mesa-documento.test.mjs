// El estado de la mesa: acciones, deshacer y formas de salida.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as mesa from '../web/mesa/documento.mjs';

const congelar = (valor) => {
  if (valor instanceof Set) {
    valor.add = valor.delete = () => assert.fail('se cambió la elección recibida');
  } else if (valor && typeof valor === 'object') {
    Object.values(valor).forEach(congelar);
    Object.freeze(valor);
  }
  return valor;
};

const archivo = (clave, paginas) => ({ clave, nombre: `${clave}.pdf`, tipo: 'pdf', paginas });
const conArchivos = (...paginas) =>
  paginas.reduce(
    (estado, total, i) => congelar(mesa.agregarArchivo(estado, archivo(i + 1, total))),
    congelar(mesa.mesaVacia()),
  );
const claves = ({ hojas }) => hojas.map((hoja) => hoja.clave);
const elegidas = ({ elegidas: conjunto }) => [...conjunto].sort();
const nombres = (salidas) => salidas.map((hojas) => hojas.map((hoja) => hoja.clave));

test('agregar un archivo pone sus hojas al final', () => {
  const estado = conArchivos(2, 1);
  assert.deepEqual(estado.archivos, [archivo(1, 2), archivo(2, 1)]);
  assert.deepEqual(estado.hojas, [
    { clave: '1:1', archivo: 1, pagina: 1, giro: 0 },
    { clave: '1:2', archivo: 1, pagina: 2, giro: 0 },
    { clave: '2:1', archivo: 2, pagina: 1, giro: 0 },
  ]);
});

test('quitar un archivo se lleva sus hojas y su elección', () => {
  const estado = congelar(mesa.elegirTodas(conArchivos(2, 1)));
  const sin = mesa.quitarArchivo(estado, 1);
  assert.deepEqual(claves(sin), ['2:1']);
  assert.deepEqual(elegidas(sin), ['2:1']);
  assert.equal(mesa.quitarArchivo(estado, 9), estado);
});

test('quitar hojas deja el archivo en la mesa', () => {
  const estado = conArchivos(3);
  const sin = mesa.quitarHojas(estado, new Set(['1:2']));
  assert.deepEqual(claves(sin), ['1:1', '1:3']);
  assert.equal(sin.archivos.length, 1);
  assert.equal(mesa.quitarHojas(estado, []), estado);
  assert.equal(mesa.quitarHojas(estado, ['9:9']), estado);
});

test('girar suma de 90 en 90 y da la vuelta', () => {
  let estado = conArchivos(2);
  for (const esperado of [90, 180, 270, 0]) {
    estado = congelar(mesa.girar(estado, ['1:1']));
    assert.deepEqual(estado.hojas.map((hoja) => hoja.giro), [esperado, 0]);
  }
  assert.equal(mesa.girar(estado, ['1:1'], -90).hojas[0].giro, 270);
  assert.equal(mesa.girar(estado, ['1:1'], 360), estado);
  assert.equal(mesa.girar(estado, []), estado);
});

test('mover un grupo lo deja junto, en su orden, en el lugar pedido', () => {
  const estado = conArchivos(5);
  const casos = [
    [0, ['1:2', '1:4', '1:1', '1:3', '1:5']],
    [1, ['1:1', '1:2', '1:4', '1:3', '1:5']],
    [3, ['1:1', '1:3', '1:5', '1:2', '1:4']],
    [99, ['1:1', '1:3', '1:5', '1:2', '1:4']],
    [-2, ['1:2', '1:4', '1:1', '1:3', '1:5']],
  ];
  for (const [posicion, orden] of casos) {
    assert.deepEqual(claves(mesa.mover(estado, ['1:4', '1:2'], posicion)), orden, `${posicion}`);
  }
  assert.equal(mesa.mover(estado, ['1:2'], 1), estado);
  assert.equal(mesa.mover(estado, [], 3), estado);
});

test('elegir una alterna, un rango suma en cualquier sentido y se eligen todas', () => {
  const estado = conArchivos(5);
  let elegido = congelar(mesa.elegir(estado, '1:2'));
  assert.deepEqual(elegidas(elegido), ['1:2']);
  assert.deepEqual(elegidas(mesa.elegir(elegido, '1:2')), []);
  assert.deepEqual(elegidas(mesa.elegir(elegido, 'no-hay')), ['1:2']);
  elegido = mesa.elegirRango(elegido, '1:5', '1:4');
  assert.deepEqual(elegidas(elegido), ['1:2', '1:4', '1:5']);
  assert.equal(mesa.elegirRango(elegido, '1:1', 'no-hay'), elegido);
  assert.equal(mesa.elegirTodas(estado).elegidas.size, 5);
  assert.equal(mesa.elegirNinguna(elegido).elegidas.size, 0);
  assert.equal(elegido.pasado, estado.pasado, 'elegir no se deshace');
});

test('vaciar deja la mesa sin nada y sin historial: no se puede deshacer', () => {
  const vacia = mesa.vaciar(mesa.quitarArchivo(mesa.elegirTodas(conArchivos(2, 1)), 1));
  assert.deepEqual(vacia, mesa.mesaVacia());
  assert.equal(mesa.deshacer(vacia), vacia);
  assert.equal(mesa.archivosEnUso(vacia).size, 0);
});

test('deshacer y rehacer recorren los pasos; un cambio nuevo borra lo rehecho', () => {
  const uno = conArchivos(3);
  const dos = congelar(mesa.girar(uno, ['1:1']));
  const tres = congelar(mesa.quitarHojas(dos, ['1:3']));
  const atras = congelar(mesa.deshacer(mesa.deshacer(tres)));
  assert.deepEqual(atras.hojas, uno.hojas);
  assert.deepEqual(mesa.rehacer(atras).hojas, dos.hojas);
  assert.deepEqual(mesa.rehacer(mesa.rehacer(atras)).hojas, tres.hojas);
  assert.equal(mesa.rehacer(tres), tres);
  const nueva = mesa.mesaVacia();
  assert.equal(mesa.deshacer(nueva), nueva);
  assert.equal(mesa.girar(atras, ['1:2']).futuro.length, 0);
});

test('deshacer conserva la elección de las hojas que siguen', () => {
  const estado = mesa.elegirTodas(conArchivos(2, 2));
  const atras = mesa.deshacer(estado);
  assert.deepEqual(elegidas(atras), ['1:1', '1:2']);
  assert.deepEqual(elegidas(mesa.rehacer(atras)), ['1:1', '1:2']);
});

test('se guardan hasta 100 pasos', () => {
  let estado = conArchivos(1);
  for (let i = 0; i < 150; i++) estado = mesa.girar(estado, ['1:1']);
  assert.equal(estado.pasado.length, 100);
  let pasos = 0;
  for (; estado.pasado.length; pasos++) estado = mesa.deshacer(estado);
  assert.equal(pasos, 100);
  assert.equal(estado.hojas[0].giro, (50 * 90) % 360);
});

test('un archivo sigue en uso mientras deshacer o rehacer puedan devolverlo', () => {
  let estado = conArchivos(1, 1);
  estado = mesa.quitarArchivo(estado, 1);
  assert.deepEqual([...mesa.archivosEnUso(estado)].sort(), [1, 2]);
  assert.deepEqual([...mesa.archivosEnUso(mesa.deshacer(mesa.deshacer(estado)))].sort(), [1, 2]);
  for (let i = 0; i < 100; i++) estado = mesa.girar(estado, ['2:1']);
  assert.deepEqual([...mesa.archivosEnUso(estado)], [2]);
});

test('salidas: todo junto, solo elegidas, una por hoja y cada N', () => {
  const estado = mesa.elegir(mesa.elegir(conArchivos(3, 2), '2:1'), '1:2');
  const todas = ['1:1', '1:2', '1:3', '2:1', '2:2'];
  assert.deepEqual(nombres(mesa.todoJunto(estado)), [todas]);
  assert.deepEqual(nombres(mesa.soloElegidas(estado)), [['1:2', '2:1']]);
  assert.deepEqual(nombres(mesa.unaPorHoja(estado)), todas.map((clave) => [clave]));
  assert.deepEqual(nombres(mesa.cadaN(estado, 2)), [['1:1', '1:2'], ['1:3', '2:1'], ['2:2']]);
  assert.deepEqual(nombres(mesa.cadaN(estado, 50)), [todas]);
  for (const n of [0, -1, 1.5, NaN, '2']) assert.throws(() => mesa.cadaN(estado, n), RangeError);
});

test('salidas por rangos: cada rango es un archivo', () => {
  const estado = mesa.mover(conArchivos(9), ['1:9'], 0);
  const paginas = (texto) =>
    mesa.porRangos(estado, texto).map((hojas) => hojas.map((hoja) => hoja.pagina));
  assert.deepEqual(paginas('1-3, 5, 8-'), [[9, 1, 2], [4], [7, 8]]);
  assert.deepEqual(paginas(' 2 - 2 ,9,9'), [[1], [8], [8]]);
  assert.deepEqual(paginas('9-'), [[8]]);
});

test('rangos mal escritos: el error dice cuál y por qué', () => {
  const estado = conArchivos(9);
  const casos = [
    ['', /Falta un rango/],
    ['1-3,', /Falta un rango/],
    ['uno', /«uno» no es un rango/],
    ['-3', /«-3» no es un rango/],
    ['1-2-3', /no es un rango/],
    ['1.5', /no es un rango/],
    ['0', /se sale: las hojas van de la 1 a la 9/],
    ['10', /se sale/],
    ['4-12', /«4-12» se sale/],
    ['10-', /«10-» se sale/],
    ['5-3', /«5-3» está al revés/],
    ['1, 99999999999999999999', /se sale/],
  ];
  for (const [texto, mensaje] of casos) {
    const esperado = { name: 'RangeError', message: mensaje };
    assert.throws(() => mesa.porRangos(estado, texto), esperado, texto);
  }
});

test('para exportar, cada archivo se nombra por su posición y solo viaja el que se usa', () => {
  const estado = mesa.girar(conArchivos(1, 1, 2), ['3:2']);
  const salidas = [[estado.hojas[3], estado.hojas[0]], [estado.hojas[2]]];
  assert.deepEqual(mesa.paraExportar(salidas), {
    claves: [3, 1],
    salidas: [
      [
        { archivo: 0, pagina: 2, giro: 90 },
        { archivo: 1, pagina: 1, giro: 0 },
      ],
      [{ archivo: 0, pagina: 1, giro: 0 }],
    ],
  });
});

test('la numeración sigue de un archivo al siguiente y el total cuenta todas las hojas', () => {
  const salidas = [['a', 'b', 'c'], ['d'], ['e', 'f']];
  const numeros = (inicio) =>
    mesa.conNumeros(salidas, inicio).map(({ hojas, inicio: suyo, total }) => [hojas, suyo, total]);
  assert.deepEqual(numeros(), [
    [salidas[0], 1, 6],
    [salidas[1], 4, 6],
    [salidas[2], 5, 6],
  ]);
  assert.deepEqual(numeros(3).map(([, inicio, total]) => [inicio, total]), [[3, 8], [6, 8], [7, 8]]);
});
