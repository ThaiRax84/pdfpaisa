// Cada regla de verificar.mjs tiene que fallar cuando se la rompe. Pide dist/ ya construido.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { appendFileSync, cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';
import { RAIZ } from '../herramientas/comun.mjs';

const PARTES = [
  '.cargo',
  'Cargo.toml',
  'dist',
  'motor',
  'permitido.json',
  'pruebas/telefono',
  'rust-toolchain.toml',
  'web',
];
const copias = [];
after(() => copias.forEach((copia) => rmSync(copia, { recursive: true, force: true })));

function verificarCopia(romper) {
  const copia = mkdtempSync(join(tmpdir(), 'pdfpaisa-verificar-'));
  copias.push(copia);
  for (const parte of PARTES) cpSync(join(RAIZ, parte), join(copia, parte), { recursive: true });
  romper?.({
    agregar: (archivo, texto) => appendFileSync(join(copia, archivo), texto),
    escribir: (archivo, texto) => writeFileSync(join(copia, archivo), texto),
    cambiar(archivo, de, a) {
      const texto = readFileSync(join(copia, archivo), 'utf8');
      assert.ok(texto.includes(de), `${archivo} no contiene ${de}`);
      writeFileSync(join(copia, archivo), texto.replace(de, a));
    },
    borrar: (archivo) => rmSync(join(copia, archivo)),
  });
  const programa = join(RAIZ, 'herramientas', 'verificar.mjs');
  return spawnSync(process.execPath, [programa, copia], { encoding: 'utf8' });
}

// Un módulo mínimo que importa env.f
const CON_IMPORTACION = [
  0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 96, 0, 0, 2, 9, 1, 3, 101, 110, 118, 1, 102, 0, 0,
];

const CASOS = [
  [1, 'un módulo con importaciones', (c) =>
    c.escribir('dist/armar.mjs', `export default new Uint8Array([${CON_IMPORTACION}]);\n`)],
  [1, 'un .wasm suelto con importaciones', (c) =>
    c.escribir('dist/otro.wasm', Uint8Array.from(CON_IMPORTACION))],
  [2, 'una liga a otro dominio', (c) =>
    c.agregar('web/index.html', '<a href="https://rastreador.example/x">x</a>\n')],
  [2, 'una dirección sin protocolo', (c) =>
    c.agregar('web/app.mjs', "import('//rastreador.example/r.mjs');\n")],
  [2, 'un dominio que empieza como el permitido', (c) =>
    c.cambiar('dist/index.html', 'github.com/', 'github.com.rastreador.example/')],
  ...[
    "fetch('/x')",
    'new XMLHttpRequest()',
    "new WebSocket('x')",
    "new EventSource('x')",
    "navigator.sendBeacon('x')",
    'document.cookie',
    'localStorage.x',
    'sessionStorage.x',
    'indexedDB.open()',
  ].map((uso) => [3, uso, (c) => c.agregar('web/app.mjs', `${uso};\n`)]),
  [4, 'una dependencia nueva de Rust', (c) => c.agregar('motor/armar/Cargo.toml', 'serde = "1"\n')],
  [4, 'una función de lopdf encendida', (c) =>
    c.cambiar('motor/armar/Cargo.toml', 'default-features = false', 'default-features = true')],
  [4, 'una dependencia de JavaScript', (c) =>
    c.escribir('package.json', '{ "dependencies": { "x": "1" } }')],
  [4, 'la política abierta', (c) =>
    c.cambiar('web/_headers', "connect-src 'none'", "connect-src 'self'")],
  [4, 'el <meta> cambiado', (c) =>
    c.cambiar('web/index.html', "connect-src 'none'", 'connect-src *')],
  [5, 'un archivo de más', (c) => c.escribir('dist/extra.mjs', 'export default 1;\n')],
  [5, 'un archivo cambiado después de construir', (c) => c.agregar('dist/app.mjs', '\n')],
  [5, 'un archivo que falta', (c) => c.borrar('dist/motor.mjs')],
  [6, 'la carpeta personal en un archivo', (c) =>
    c.agregar('dist/app.mjs', `// ${homedir()}\n`)],
  [6, 'una ruta de otra computadora', (c) =>
    c.agregar('dist/app.mjs', '// C:\\Users\\alguien\\proyecto\n')],
  [6, 'una ruta dentro del módulo', (c) => {
    const modulo = [0, 97, 115, 109, 1, 0, 0, 0];
    const texto = [...Buffer.from(`x/home/alguien/y`)];
    // Sección personalizada llamada «r» con la ruta como contenido.
    modulo.push(0, texto.length + 2, 1, 114, ...texto);
    c.escribir('dist/armar.mjs', `export default new Uint8Array([${modulo}]);\n`);
  }],
];

test('una copia sin cambios pasa', () => {
  const { status, stderr } = verificarCopia();
  assert.equal(status, 0, stderr);
});

for (const [regla, nombre, romper] of CASOS) {
  test(`regla ${regla} falla con ${nombre}`, () => {
    const { status, stderr } = verificarCopia(romper);
    assert.equal(status, 1, stderr);
    assert.match(stderr, new RegExp(`regla ${regla}: `));
  });
}
