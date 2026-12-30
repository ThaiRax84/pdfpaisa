import { execFile } from 'node:child_process';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs, promisify } from 'node:util';
import {
  archivos,
  CARPETA_CARGO,
  encabezadosDe,
  leerReglas,
  programaRust,
  prologoSw,
  RAIZ,
} from './comun.mjs';
import { lecturas } from './lecturas.mjs';

const CRATES = 'registry+https://github.com/rust-lang/crates.io-index';
// El navegador toma `\` por `/` en una dirección y no exige las dos.
const DIRECCION =
  /(?:\b(?:https?|wss?|ftp):|(?<=["'`(=\s])[\\/]{2,}(?=[\w-]+\.\w))[^\s"'`<>()]+/gi;
const ESPACIO = String.raw`(?:\s|/\*[^]*?\*/|//[^\n]*\n)*`;
const PROHIBIDAS = [
  ...[
    'fetch',
    'XMLHttpRequest',
    'WebSocket',
    'EventSource',
    'sendBeacon',
    'document\\s*\\.\\s*cookie',
    'localStorage',
    'sessionStorage',
    'indexedDB',
    "(?<!'wasm-unsafe-)eval",
    'Function',
  ].map((palabra) => `\\b${palabra}\\b`),
  // `import()`, también en sus variantes con punto; `import.meta` no pide nada.
  `\\bimport${ESPACIO}(?:\\.${ESPACIO}\\w+${ESPACIO})?\\(`,
  `\\b(?:globalThis|window|self)(?:${ESPACIO}\\))*${ESPACIO}(?:\\?\\.${ESPACIO})?\\[`,
].map((prohibida) => new RegExp(prohibida));
const CONFIGURACION = '.cargo/config.toml';
const RUTA_AJENA = [/\b[a-z]:[\\/]+users[\\/]/i, /\/(?:home|users)\/[\w.-]+\//i];

const GENERADOS = ['armar.mjs', 'dibujar.mjs'];

const { values: opciones, positionals } = parseArgs({
  options: { telefono: { type: 'boolean' } },
  allowPositionals: true,
});
const raiz = resolve(positionals[0] ?? RAIZ);
const dist = join(raiz, 'dist');
const web = join(raiz, 'web');
const telefono = join(raiz, 'pruebas', 'telefono');
const fallas = [];
const fallar = (regla, mensaje) => fallas.push(`regla ${regla}: ${mensaje}`);
const leer = (...partes) => readFileSync(join(...partes), 'utf8').replaceAll('\r\n', '\n');
async function correr(programa, args) {
  const ajustes = { cwd: raiz, maxBuffer: Number.POSITIVE_INFINITY };
  return (await promisify(execFile)(programaRust(programa), args, ajustes)).stdout;
}

async function modulosDeDist() {
  const sueltos = archivos(dist).filter((nombre) => nombre.endsWith('.wasm'));
  const modulos = [];
  for (const nombre of [...GENERADOS, ...sueltos]) {
    try {
      const ruta = join(dist, nombre);
      const bytes = nombre.endsWith('.wasm')
        ? readFileSync(ruta)
        : (await import(pathToFileURL(ruta))).default;
      modulos.push({ nombre, bytes: Buffer.from(bytes), modulo: new WebAssembly.Module(bytes) });
    } catch (error) {
      fallar(1, `no se pudo leer el módulo dist/${nombre}: ${error.message}`);
    }
  }
  return modulos;
}

function sinImportaciones(modulos) {
  for (const { nombre, modulo } of modulos) {
    const importa = WebAssembly.Module.imports(modulo).map((i) => `${i.module}.${i.name}`);
    if (importa.length) fallar(1, `dist/${nombre} importa ${importa.join(', ')}`);
  }
}

// En latin1 cada byte es un carácter, así también se comparan archivos que no son texto.
const contenidoDe = (...partes) =>
  readFileSync(join(...partes), 'latin1').replaceAll('\r\n', '\n');

const esCopiaDe = (carpeta, nombre) =>
  existsSync(join(carpeta, nombre)) && contenidoDe(carpeta, nombre) === contenidoDe(dist, nombre);

const esDiagnostico = (nombre) => Boolean(opciones.telefono) && esCopiaDe(telefono, nombre);

function textosPublicables() {
  return [
    ...archivos(web).map((nombre) => [`web/${nombre}`, leer(web, nombre)]),
    ...archivos(dist)
      .filter((nombre) => !nombre.endsWith('.wasm') && !esDiagnostico(nombre))
      .map((nombre) => [`dist/${nombre}`, leer(dist, nombre)]),
  ];
}

const esPermitida = (direccion, ligas) => {
  const completa = /^[\\/]/.test(direccion) ? `https:${direccion}` : direccion;
  return URL.canParse(completa) && ligas.includes(new URL(completa).hostname);
};

function sinDireccionesExternas(textos, { ligas }) {
  for (const [nombre, texto] of textos) {
    // Dentro de una dirección el navegador se salta los renglones y las tabulaciones.
    const leidos = lecturas(texto).flatMap((leido) => [leido, leido.replace(/[\t\n\r]/g, '')]);
    const halladas = leidos.flatMap((leido) => leido.match(DIRECCION) ?? []);
    for (const direccion of new Set(halladas)) {
      if (!esPermitida(direccion, ligas)) fallar(2, `${nombre} apunta a ${direccion}`);
    }
  }
}

function sinRedNiAlmacenamiento() {
  for (const nombre of archivos(web)) {
    const leidos = lecturas(leer(web, nombre));
    for (const prohibida of PROHIBIDAS) {
      const hallada = leidos.map((leido) => leido.match(prohibida)?.[0]).find(Boolean);
      if (!hallada || (hallada === 'fetch' && nombre === 'sw.js')) continue;
      fallar(3, `web/${nombre} usa ${hallada}`);
    }
  }
}

const canonica = (dependencias) =>
  dependencias
    .map((dependencia) => JSON.stringify(Object.entries(dependencia).sort()))
    .sort()
    .join('\n');

// Con `--locked` falla si Cargo.lock no es lo que piden los Cargo.toml: un `[patch]` lo cambiaría.
const piezasDeRust = () =>
  correr('cargo', [
    'metadata',
    '--locked',
    '--offline',
    '--filter-platform=wasm32-unknown-unknown',
    '--format-version=1',
  ]);

function dependenciasDirectas(metadatos) {
  const { packages, workspace_members: propias } = JSON.parse(metadatos);
  const piezas = packages.filter(({ id }) => propias.includes(id));
  return piezas.flatMap(({ name, dependencies }) =>
    dependencies.map((d) => ({
      pieza: name,
      nombre: d.name,
      version: d.req,
      porOmision: d.uses_default_features,
      funciones: d.features,
      ...(d.kind && { clase: d.kind }),
      ...(d.target && { destino: d.target }),
      ...(d.rename && { alias: d.rename }),
      ...(d.source !== CRATES && { origen: d.source ?? d.path }),
    })),
  );
}

async function sinDependenciasNuevas({ dependencias }) {
  if (canonica(dependenciasDirectas(await piezasDeRust())) !== canonica(dependencias)) {
    fallar(4, 'las dependencias directas de Rust no coinciden con permitido.json');
  }
  if (!existsSync(join(raiz, 'package.json'))) return;
  const paquete = JSON.parse(leer(raiz, 'package.json'));
  if (Object.keys(paquete).some((clave) => /dependencies$/i.test(clave))) {
    fallar(4, 'package.json declara dependencias de JavaScript y no se permite ninguna');
  }
}

function soloDeCratesIo({ dependencias }) {
  const propias = dependencias.map(({ pieza }) => pieza);
  const dato = (paquete, clave) => paquete.match(new RegExp(`^${clave} = "(.*)"$`, 'm'))?.[1];
  for (const paquete of leer(raiz, 'Cargo.lock').split('[[package]]').slice(1)) {
    const [nombre, origen, suma] = ['name', 'source', 'checksum'].map((c) => dato(paquete, c));
    const esAjeno = origen !== undefined || !propias.includes(nombre);
    if (esAjeno && (origen !== CRATES || !/^[\da-f]{64}$/.test(suma))) {
      fallar(4, `${nombre} no viene de crates.io con su suma en Cargo.lock`);
    }
  }
}

// Lo que se construye y lo que guarda git no son del repositorio, y pesan mucho.
const NO_SE_MIRAN = ['.git', 'dist', 'target'];

// También lo que no es un archivo, como un enlace; una carpeta de la raíz va solo por lo que trae.
const rutasDelRepo = () =>
  readdirSync(raiz, { withFileTypes: true })
    .filter(({ name }) => !NO_SE_MIRAN.includes(name))
    .flatMap((parte) => {
      if (!parte.isDirectory()) return [parte.name];
      const dentro = readdirSync(join(raiz, parte.name), { recursive: true });
      return dentro.map((ruta) => `${parte.name}/${ruta.replaceAll('\\', '/')}`);
    });

function configuracionIntacta({ cargo }) {
  if (leer(raiz, CONFIGURACION).trimEnd() !== cargo.join('\n')) {
    fallar(4, `${CONFIGURACION} no coincide con la de permitido.json`);
  }
  for (const ruta of rutasDelRepo()) {
    if (/(?:^|\/)\.cargo(?:\/|$)/i.test(ruta) && ruta !== CONFIGURACION) {
      fallar(4, `${ruta} es otra configuración de cargo`);
    }
  }
}

function politicaIntacta({ encabezados }) {
  const esperados = encabezados.join('\n');
  const politica = encabezadosDe(leerReglas(esperados), '/')['content-security-policy'];
  const meta = politica.replace(/; frame-ancestors [^;]+/, '');
  for (const carpeta of ['web', 'dist']) {
    if (leer(raiz, carpeta, '_headers').trimEnd() !== esperados) {
      fallar(4, `${carpeta}/_headers no coincide con la política de permitido.json`);
    }
    const politicas = [
      ...leer(raiz, carpeta, 'index.html').matchAll(
        /<meta http-equiv="Content-Security-Policy" content="([^"]*)">/g,
      ),
    ];
    if (politicas.length !== 1 || politicas[0][1] !== meta) {
      fallar(4, `el <meta> de ${carpeta}/index.html no repite la política de permitido.json`);
    }
  }
}

function soloElProducto() {
  for (const nombre of archivos(dist)) {
    // sw.js no es copia: lleva la lista, y listaDelServiceWorker lo compara entero.
    if (nombre === 'sw.js' || GENERADOS.includes(nombre)) continue;
    if (!esCopiaDe(web, nombre) && !esDiagnostico(nombre)) {
      fallar(5, `dist/${nombre} no es del producto o no es igual al de web/`);
    }
  }
}

function listaDelServiceWorker() {
  if (leer(dist, 'sw.js') !== prologoSw(dist) + leer(web, 'sw.js')) {
    fallar(5, 'la lista de dist/sw.js no coincide con los archivos de dist/; vuelve a construir');
  }
}

async function sinRutasLocales(modulos) {
  const sysroot = (await correr('rustc', ['--print', 'sysroot'])).trim();
  const locales = [homedir(), raiz, RAIZ, CARPETA_CARGO, sysroot].flatMap((ruta) =>
    [ruta, ruta.replaceAll('\\', '/'), ruta.replaceAll('/', '\\')].flatMap((variante) =>
      // En un módulo, los bytes de la ruta; en un texto, sus letras.
      [variante, Buffer.from(variante).toString('latin1')].map((una) => una.toLowerCase()),
    ),
  );
  const contenidos = [
    ...archivos(dist)
      .filter((nombre) => !nombre.endsWith('.wasm'))
      .map((nombre) => [`dist/${nombre}`, lecturas(leer(dist, nombre))]),
    ...modulos.map(({ nombre, bytes }) => [
      `el módulo de dist/${nombre}`,
      [bytes.toString('latin1')],
    ]),
  ];
  const conRuta = (texto) => {
    const minusculas = texto.toLowerCase();
    const esLocal = locales.some((ruta) => minusculas.includes(ruta));
    return esLocal || RUTA_AJENA.some((ruta) => ruta.test(texto));
  };
  for (const [nombre, leidos] of contenidos) {
    if (leidos.some(conRuta)) {
      fallar(6, `${nombre} contiene una ruta de la computadora donde se construyó`);
    }
  }
}

if (!existsSync(dist)) {
  console.error(`verificar: no existe ${dist}; corre construir.mjs`);
  process.exit(1);
}

// Un archivo que falta o no se puede leer hace fallar su regla, sin tapar las demás.
const revisar = async (regla, comprobar) => {
  try {
    await comprobar();
  } catch (error) {
    fallar(regla, `no se pudo comprobar: ${error.message}`);
  }
};

const permitido = JSON.parse(leer(raiz, 'permitido.json'));
const modulos = await modulosDeDist();
// Las que esperan a cargo o a rustc van primero, para que corran mientras se revisa lo demás.
await Promise.all([
  revisar(4, () => sinDependenciasNuevas(permitido)),
  revisar(6, () => sinRutasLocales(modulos)),
  revisar(1, () => sinImportaciones(modulos)),
  revisar(2, () => sinDireccionesExternas(textosPublicables(), permitido)),
  revisar(3, sinRedNiAlmacenamiento),
  revisar(4, () => soloDeCratesIo(permitido)),
  revisar(4, () => configuracionIntacta(permitido)),
  revisar(4, () => politicaIntacta(permitido)),
  revisar(5, soloElProducto),
  revisar(5, listaDelServiceWorker),
]);

for (const falla of fallas.sort()) console.error(`verificar: ${falla}`);
if (fallas.length) process.exitCode = 1;
else console.log('verificar: todo en orden');
