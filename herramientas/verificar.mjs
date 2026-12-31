import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import {
  archivos,
  CARPETA_CARGO,
  encabezadosDe,
  leerReglas,
  programaRust,
  prologoSw,
  RAIZ,
} from './comun.mjs';

const CRATES = 'registry+https://github.com/rust-lang/crates.io-index';
const DIRECCION =
  /(?:\b(?:https?|wss?|ftp):\/\/|(?<=["'`(=\s])\/\/(?=[\w-]+\.[a-z]{2,}))[^\s"'`<>()\\]*/gi;
const PROHIBIDAS = [
  'fetch',
  'XMLHttpRequest',
  'WebSocket',
  'EventSource',
  'sendBeacon',
  'document\\s*\\.\\s*cookie',
  'localStorage',
  'sessionStorage',
  'indexedDB',
];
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
const correr = (programa, args) =>
  execFileSync(programaRust(programa), args, { cwd: raiz, encoding: 'utf8' });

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
  const completa = direccion.startsWith('//') ? `https:${direccion}` : direccion;
  return URL.canParse(completa) && ligas.includes(new URL(completa).hostname);
};

function sinDireccionesExternas(textos, { ligas }) {
  for (const [nombre, texto] of textos) {
    for (const [direccion] of texto.replaceAll('\\/', '/').matchAll(DIRECCION)) {
      if (!esPermitida(direccion, ligas)) fallar(2, `${nombre} apunta a ${direccion}`);
    }
  }
}

function sinRedNiAlmacenamiento() {
  for (const nombre of archivos(web)) {
    const texto = leer(web, nombre);
    for (const prohibida of PROHIBIDAS) {
      if (prohibida === 'fetch' && nombre === 'sw.js') continue;
      const hallada = texto.match(new RegExp(`\\b${prohibida}\\b`));
      if (hallada) fallar(3, `web/${nombre} usa ${hallada[0]}`);
    }
  }
}

const canonica = (dependencias) =>
  dependencias
    .map((dependencia) => JSON.stringify(Object.entries(dependencia).sort()))
    .sort()
    .join('\n');

function dependenciasDirectas() {
  const { packages } = JSON.parse(
    correr('cargo', ['metadata', '--no-deps', '--offline', '--format-version=1']),
  );
  return packages.flatMap(({ name, dependencies }) =>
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

function sinDependenciasNuevas({ dependencias }) {
  if (canonica(dependenciasDirectas()) !== canonica(dependencias)) {
    fallar(4, 'las dependencias directas de Rust no coinciden con permitido.json');
  }
  if (!existsSync(join(raiz, 'package.json'))) return;
  const paquete = JSON.parse(leer(raiz, 'package.json'));
  if (Object.keys(paquete).some((clave) => /dependencies$/i.test(clave))) {
    fallar(4, 'package.json declara dependencias de JavaScript y no se permite ninguna');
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

function sinRutasLocales(modulos) {
  const sysroot = correr('rustc', ['--print', 'sysroot']).trim();
  const locales = [homedir(), raiz, RAIZ, CARPETA_CARGO, sysroot].flatMap((ruta) =>
    [ruta, ruta.replaceAll('\\', '/'), ruta.replaceAll('/', '\\')].map((variante) =>
      Buffer.from(variante).toString('latin1').toLowerCase(),
    ),
  );
  const contenidos = [
    ...archivos(dist).map((nombre) => [`dist/${nombre}`, readFileSync(join(dist, nombre))]),
    ...modulos.map(({ nombre, bytes }) => [`el módulo de dist/${nombre}`, bytes]),
  ];
  for (const [nombre, contenido] of contenidos) {
    const texto = contenido.toString('latin1');
    const minusculas = texto.toLowerCase();
    if (locales.some((ruta) => minusculas.includes(ruta)) || RUTA_AJENA.some((r) => r.test(texto))) {
      fallar(6, `${nombre} contiene una ruta de la computadora donde se construyó`);
    }
  }
}

if (!existsSync(dist)) {
  console.error(`verificar: no existe ${dist}; corre construir.mjs`);
  process.exit(1);
}

// Un archivo que falta o no se puede leer hace fallar su regla, sin tapar las demás.
const revisar = (regla, comprobar) => {
  try {
    comprobar();
  } catch (error) {
    fallar(regla, `no se pudo comprobar: ${error.message}`);
  }
};

const permitido = JSON.parse(leer(raiz, 'permitido.json'));
const modulos = await modulosDeDist();
revisar(1, () => sinImportaciones(modulos));
revisar(2, () => sinDireccionesExternas(textosPublicables(), permitido));
revisar(3, sinRedNiAlmacenamiento);
revisar(4, () => sinDependenciasNuevas(permitido));
revisar(4, () => politicaIntacta(permitido));
revisar(5, soloElProducto);
revisar(5, listaDelServiceWorker);
revisar(6, () => sinRutasLocales(modulos));

for (const falla of fallas) console.error(`verificar: ${falla}`);
if (fallas.length) process.exitCode = 1;
else console.log('verificar: todo en orden');
