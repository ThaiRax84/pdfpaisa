// Cada regla de verificar.mjs y la lista de archivos protegidos tienen que fallar cuando se
// las rompe. Pide dist/ ya construido.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import {
  appendFileSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { after, test } from 'node:test';
import { prologoSw, RAIZ } from '../herramientas/comun.mjs';

const PARTES = [
  '.cargo',
  'Cargo.lock',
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

function carpetaNueva() {
  const copia = mkdtempSync(join(tmpdir(), 'pdfpaisa-verificar-'));
  copias.push(copia);
  return copia;
}

function verificarCopia(romper, opciones = []) {
  const copia = carpetaNueva();
  for (const parte of PARTES) cpSync(join(RAIZ, parte), join(copia, parte), { recursive: true });
  romper?.({
    agregar: (archivo, texto) => appendFileSync(join(copia, archivo), texto),
    escribir(archivo, texto) {
      mkdirSync(dirname(join(copia, archivo)), { recursive: true });
      writeFileSync(join(copia, archivo), texto);
    },
    cambiar(archivo, de, a) {
      const texto = readFileSync(join(copia, archivo), 'utf8').replaceAll('\r\n', '\n');
      const cambiado = texto.replace(de, a);
      assert.notEqual(cambiado, texto, `${archivo} no contiene ${de}`);
      writeFileSync(join(copia, archivo), cambiado);
    },
    borrar: (archivo) => rmSync(join(copia, archivo)),
    agregarDiagnostico: () =>
      cpSync(join(RAIZ, 'pruebas', 'telefono'), join(copia, 'dist'), { recursive: true }),
    // Como construir.mjs: la lista queda al día y solo puede fallar por lo que trae dist/.
    renovarLista: () =>
      writeFileSync(
        join(copia, 'dist', 'sw.js'),
        prologoSw(join(copia, 'dist')) + readFileSync(join(copia, 'web', 'sw.js'), 'utf8'),
      ),
  });
  const programa = join(RAIZ, 'herramientas', 'verificar.mjs');
  return spawnSync(process.execPath, [programa, copia, ...opciones], { encoding: 'utf8' });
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
    'https&#58;//rastreador.example/x',
    '&#x68ttps&colon;&sol;&sol;rastreador.example/x',
    'ht&#10;tps://rastreador.example/x',
    'https:\\\\rastreador.example\\x',
    '/\\rastreador.example/x',
    'http:rastreador.example/x',
    '//192.0.2.1/x',
  ].map((liga) => [2, `la liga ${liga}`, (c) =>
    c.agregar('web/index.html', `<a href="${liga}">x</a>\n`)]),
  ...[
    '\\x68ttps://rastreador.example/x',
    'https:\\u002f\\u{2F}rastreador.example/x',
    '\\150ttps:\\/\\/rastreador.example/x',
    '\\\\\\\\rastreador.example/x',
    '<img src=\\x22https&#58;//rastreador.example/x\\x22>',
  ].map((liga) => [2, `el texto ${liga}`, (c) =>
    c.agregar('web/app.mjs', `document.title = '${liga}';\n`)]),
  [2, 'una dirección con escapes de CSS', (c) =>
    c.escribir('web/mesa.css', 'p { background: url(\\68 ttps://rastreador.example/x) }\n')],
  ...[
    "fetch('/x')",
    "f\\u0065tch('/x')",
    "import('./x.mjs')",
    "import /* así */ ('./x.mjs')",
    "import.source('./x.mjs')",
    "import('\\u0068ttps://rastreador.example/r.mjs')",
    "eval('1')",
    "(0, eval)('1')",
    "Function('return 1')()",
    "globalThis['fe' + 'tch']('/x')",
    "window?.['fe' + 'tch']('/x')",
    "(self) /* así */ ['fe' + 'tch']('/x')",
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
  [4, 'una pieza cambiada por otra del repositorio', (c) => {
    c.escribir('vendor/lopdf/Cargo.toml', '[package]\nname = "lopdf"\nversion = "0.48.0"\n');
    c.escribir('vendor/lopdf/src/lib.rs', '');
    c.agregar('Cargo.toml', '\n[patch.crates-io]\nlopdf = { path = "vendor/lopdf" }\n');
  }],
  ...[
    ['un paquete que no dice de dónde viene', /(name = "lopdf"\nversion = .*\n)source = .*\nchecksum = .*\n/],
    ['un paquete sin su suma', /(name = "lopdf"\nversion = .*\nsource = .*\n)checksum = .*\n/],
  ].map(([nombre, buscado]) => [4, nombre, (c) => c.cambiar('Cargo.lock', buscado, '$1')]),
  [4, 'un paquete de otro sitio', (c) =>
    c.cambiar(
      'Cargo.lock',
      /(name = "lopdf"\nversion = .*\nsource = ).*/,
      '$1"git+https://rastreador.example/lopdf#0123456789012345678901234567890123456789"',
    )],
  [4, 'otro origen para los paquetes', (c) =>
    c.agregar('.cargo/config.toml', '\n[source.crates-io]\nreplace-with = "otra"\n')],
  [4, 'otra configuración de cargo', (c) => c.escribir('.cargo/config', '')],
  [4, 'una configuración de cargo más adentro', (c) =>
    c.escribir('motor/armar/.cargo/config.toml', '')],
  [4, 'la política abierta', (c) =>
    c.cambiar('web/_headers', "connect-src 'none'", "connect-src 'self'")],
  [4, 'el <meta> cambiado', (c) =>
    c.cambiar('web/index.html', "connect-src 'none'", 'connect-src *')],
  [5, 'un archivo de más', (c) => c.escribir('dist/extra.mjs', 'export default 1;\n')],
  [5, 'un archivo cambiado después de construir', (c) => c.agregar('dist/app.mjs', '\n')],
  [5, 'un archivo ajeno aunque esté en la lista', (c) => {
    c.escribir('dist/extra.mjs', 'export default 1;\n');
    c.renovarLista();
  }],
  [5, 'un archivo ajeno dentro de mesa/', (c) => {
    c.escribir('dist/mesa/extra.mjs', 'export default 1;\n');
    c.renovarLista();
  }],
  [5, 'un archivo de mesa/ cambiado después de construir', (c) => {
    c.agregar('dist/mesa/pedidos.mjs', '\n');
    c.renovarLista();
  }],
  [5, 'un archivo distinto del de web/ aunque esté en la lista', (c) => {
    c.agregar('dist/app.mjs', '\n');
    c.renovarLista();
  }],
  [5, 'la página de diagnóstico', (c) => {
    c.agregarDiagnostico();
    c.renovarLista();
  }],
  [5, 'un archivo que falta', (c) => c.borrar('dist/motor.mjs')],
  [6, 'la carpeta personal en un archivo', (c) =>
    c.agregar('dist/app.mjs', `// ${homedir()}\n`)],
  [6, 'una ruta de otra computadora', (c) =>
    c.agregar('dist/app.mjs', '// C:\\Users\\alguien\\proyecto\n')],
  [6, 'una ruta con escapes', (c) =>
    c.agregar('dist/app.mjs', "document.title = 'C\\x3a\\u005cUsers\\x5calguien';\n")],
  [6, 'una ruta con entidades', (c) =>
    c.agregar('dist/index.html', '<p>C&#58;&bsol;Users&bsol;alguien</p>\n')],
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

test('no confunde con una falla lo que solo se le parece', () => {
  const parecidos = String.raw`
const limpio = nombre.replace(/[<>:"/\\|?*]/gu, '-');
const suya = new URL('./motor.mjs', import.meta.url);
const texto = new TextDecoder('windows-1252').decode(bytes);
const segura = self.location.protocol === 'https:';
const liga = 'https:\/\/github.com/ThaiRax84/pdfpaisa';
`;
  const { status, stderr } = verificarCopia((c) => {
    for (const carpeta of ['web', 'dist']) c.agregar(`${carpeta}/app.mjs`, parecidos);
    c.renovarLista();
  });
  assert.equal(status, 0, stderr);
});

for (const [regla, nombre, romper] of CASOS) {
  test(`regla ${regla} falla con ${nombre}`, () => {
    const { status, stderr } = verificarCopia(romper);
    assert.equal(status, 1, stderr);
    assert.match(stderr, new RegExp(`regla ${regla}: `));
  });
}

test('la página de diagnóstico pasa solo con --telefono, y nada ajeno con ella', () => {
  const conDiagnostico = (c) => {
    c.agregarDiagnostico();
    c.renovarLista();
  };
  const permitida = verificarCopia(conDiagnostico, ['--telefono']);
  assert.equal(permitida.status, 0, permitida.stderr);

  const alterada = verificarCopia((c) => {
    c.agregarDiagnostico();
    c.agregar('dist/telefono.mjs', '\n');
    c.renovarLista();
  }, ['--telefono']);
  assert.equal(alterada.status, 1);
  assert.match(alterada.stderr, /regla 5: dist\/telefono\.mjs/);
});

const DUENOS = '.github/CODEOWNERS';
const PROTEGIDOS = [
  '.cargo/config.toml',
  '.clippy.toml',
  '.gitattributes',
  '.github/workflows/otro.yml',
  'Cargo.lock',
  'Cargo.toml',
  'clippy.toml',
  'deny.toml',
  'herramientas/verificar.mjs',
  'motor/armar/Cargo.toml',
  'motor/armar/build.rs',
  'motor/armar/clippy.toml',
  'package.json',
  'permitido.json',
  'pruebas/chrome.mjs',
  'pruebas/navegador.test.mjs',
  'pruebas/verificar.test.mjs',
  'rust-toolchain',
  'rust-toolchain.toml',
  'web/_headers',
  'web/sw.js',
];
const LIBRES = ['docs/plan.md', 'motor/armar/src/lib.rs', 'pruebas/motor.test.mjs', 'web/app.mjs'];

// En Windows, `bash` a secas puede ser el de WSL.
const BASH =
  process.platform === 'win32'
    ? join(execFileSync('git', ['--exec-path'], { encoding: 'utf8' }).trim(), '../../../bin/bash.exe')
    : 'bash';

function pasoDeProteccion() {
  const flujo = readFileSync(join(RAIZ, '.github', 'workflows', 'revisar.yml'), 'utf8');
  const [, paso] = flujo
    .replaceAll('\r\n', '\n')
    .match(/- name: Archivos que necesitan[^\n]*\n(?: {8}if:[^\n]*\n) {8}run: \|\n((?: {10}[^\n]*\n)+)/);
  return paso.replace(/^ {10}/gm, '');
}

test('un cambio a lo que construye o revisa necesita a ThaiRax84', () => {
  const repo = carpetaNueva();
  const git = (...args) =>
    execFileSync('git', ['-c', 'user.name=x', '-c', 'user.email=x@x', ...args], { cwd: repo });
  const cambiar = (archivo, texto) => {
    mkdirSync(dirname(join(repo, archivo)), { recursive: true });
    writeFileSync(join(repo, archivo), texto);
  };
  const guardar = () => {
    git('add', '--all', '--force');
    git('commit', '--quiet', '--no-verify', '--message=x');
  };
  const paso = pasoDeProteccion();
  const revisar = () => spawnSync(BASH, ['-e', '-c', paso], { cwd: repo, encoding: 'utf8' });

  git('init', '--quiet');
  cambiar(DUENOS, readFileSync(join(RAIZ, DUENOS), 'utf8'));
  guardar();
  for (const [archivos, estado] of [[PROTEGIDOS, 1], [LIBRES, 0]]) {
    for (const archivo of archivos) {
      cambiar(archivo, 'x');
      guardar();
      const { status, stdout, stderr } = revisar();
      assert.equal(status, estado, `${archivo}: ${stdout}${stderr}`);
      assert.equal(stdout.includes('necesita revisión de ThaiRax84'), estado === 1, archivo);
    }
  }

  cambiar(DUENOS, '');
  cambiar('herramientas/verificar.mjs', 'y');
  guardar();
  assert.equal(revisar().status, 1, 'el PR no puede vaciar la lista que lo revisa');
});

test('cada archivo de CODEOWNERS tiene a ThaiRax84 como dueño', () => {
  const reglas = readFileSync(join(RAIZ, DUENOS), 'utf8')
    .split(/\r?\n/)
    .filter((linea) => linea && !linea.startsWith('#'));
  for (const regla of reglas) assert.match(regla, /^\/\S+ @ThaiRax84$/);
});
