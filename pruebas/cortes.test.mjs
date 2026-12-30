// Los cortes siguen a sus hojas cuando la mesa cambia.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { agregarArchivo, girar, mesaVacia, mover, quitarArchivo, quitarHojas } from '../web/mesa/documento.mjs';
import { seguirHojas } from '../web/pantalla/hojas.mjs';

const conArchivo = (mesa, clave, paginas) =>
  agregarArchivo(mesa, { clave, nombre: `${clave}.pdf`, tipo: 'pdf', paginas });
const MESA = conArchivo(conArchivo(mesaVacia(), 1, 7), 2, 5);
const quitar = (...lugares) => quitarHojas(MESA, lugares.map((lugar) => MESA.hojas[lugar - 1].clave));
const seguir = (rangos, despues, modo = 'rangos') => seguirHojas(MESA, despues, { modo, rangos });
const TODO = { modo: 'todo' };
const quedan = (rangos) => ({ modo: 'rangos', rangos });

test('al quitar hojas, cada tramo pierde las suyas y los números se recorren', () => {
  const casos = [
    ['1-4, 6-7, 8-12', [3], '1-3, 5-6, 7-11'],
    ['1-4, 6-7, 8-12', [5], '1-4, 5-6, 7-11'],
    ['1-4, 6-7, 8-12', [6, 7], '1-4, 6-10'],
    ['1-4, 6-7, 8-12', [1, 6, 12], '1-3, 5, 6-9'],
    ['8-, 1-3', [2], '7-11, 1-2'],
    ['1-3, 2-5', [2], '1-2, 2-4'],
    ['4, 4, 9', [1], '3, 3, 8'],
  ];
  for (const [antes, fuera, despues] of casos) {
    assert.deepEqual(seguir(antes, quitar(...fuera)), quedan(despues), `${antes} sin ${fuera}`);
  }
  assert.deepEqual(seguir('1-4, 6-7, 8-12', quitarArchivo(MESA, 2)), quedan('1-4, 6-7'));
  assert.deepEqual(seguir('1-4, 6-7, 8-12', quitarArchivo(MESA, 1)), TODO);
});

test('sin tramos, o con uno que lleva todas las hojas, vuelve a todo en un PDF', () => {
  assert.deepEqual(seguir('2, 5-6', quitar(2, 5, 6)), TODO);
  assert.deepEqual(seguir('1-3, 4-12', quitar(1, 2, 3)), TODO);
  assert.deepEqual(seguir('1-10', quitar(11, 12)), TODO);
  assert.deepEqual(seguir('1-', quitar(1)), TODO);
  assert.deepEqual(seguir('1-3', quitarHojas(MESA, MESA.hojas.map(({ clave }) => clave))), TODO);
});

test('al agregar, las nuevas entran donde estaba la última hoja o quedan fuera', () => {
  const con = conArchivo(MESA, 3, 2);
  assert.deepEqual(seguir('1-4, 6-7, 8-12', con), quedan('1-4, 6-7, 8-14'));
  assert.deepEqual(seguir('12, 1-3', con), quedan('12-14, 1-3'));
  assert.deepEqual(seguir('1-3, 8-12, 10-12', con), quedan('1-3, 8-14, 10-14'));
  assert.deepEqual(seguir('1-4, 6-7', con), {});
});

test('el texto se queda como se escribió si todavía dice lo mismo', () => {
  assert.deepEqual(seguir('1 - 3,5, 8-', conArchivo(MESA, 3, 2)), {});
  assert.deepEqual(seguir('1 - 3,5, 8-', quitar(12)), {});
  assert.deepEqual(seguir(' 1-3,5', quitar(9)), {});
});

test('mover y girar dejan los cortes en su lugar de la mesa', () => {
  const [{ clave }] = MESA.hojas;
  assert.deepEqual(seguir('1-4, 6-7, 8-12', mover(MESA, [clave], 9)), {});
  assert.deepEqual(seguir('1-4, 6-7, 8-12', girar(MESA, [clave])), {});
});

test('un texto que no vale o que no se está usando no se toca', () => {
  for (const texto of ['', '1-3,', '5-3', '1-40', 'uno']) assert.deepEqual(seguir(texto, quitar(1)), {});
  for (const modo of ['todo', 'elegidas', 'una']) assert.deepEqual(seguir('1-3, 5', quitar(1), modo), {});
  assert.deepEqual(seguirHojas(MESA, quitar(1), { modo: 'cada', cada: 2, rangos: '1-3' }), {});
});
