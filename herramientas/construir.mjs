import { execFileSync } from 'node:child_process';
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { parseArgs } from 'node:util';
import { CARPETA_CARGO, programaRust, prologoSw, RAIZ } from './comun.mjs';

const OBJETIVO = 'wasm32-unknown-unknown';
const COMPILADO = join(RAIZ, 'target', OBJETIVO, 'release');
const DIST = join(RAIZ, 'dist');
const WEB = join(RAIZ, 'web');

const { values: opciones } = parseArgs({ options: { telefono: { type: 'boolean' } } });

function compilar() {
  const sysroot = execFileSync(programaRust('rustc'), ['--print', 'sysroot'], {
    cwd: RAIZ,
    encoding: 'utf8',
  }).trim();
  const banderas = [
    [RAIZ, '/pdfpaisa'],
    [CARPETA_CARGO, '/cargo'],
    [sysroot, '/rust'],
  ].flatMap(([local, neutra]) => ['--remap-path-prefix', `${local}=${neutra}`]);
  const env = { ...process.env };
  // Cualquiera de las dos anularía las banderas de .cargo/config.toml.
  delete env.RUSTFLAGS;
  delete env.CARGO_ENCODED_RUSTFLAGS;
  execFileSync(
    programaRust('cargo'),
    [
      'build',
      '--release',
      '--locked',
      `--target=${OBJETIVO}`,
      `--target-dir=${join(RAIZ, 'target')}`,
      `--config=target.${OBJETIVO}.rustflags=${JSON.stringify(banderas)}`,
    ],
    { cwd: RAIZ, env, stdio: 'inherit' },
  );
}

// Se copia como texto a cada módulo generado: la política no deja pedir el .wasm por la red.
const deBase64 = (texto) => {
  if (Uint8Array.fromBase64) return Uint8Array.fromBase64(texto);
  const binario = atob(texto);
  const bytes = new Uint8Array(binario.length);
  for (let i = 0; i < binario.length; i++) bytes[i] = binario.charCodeAt(i);
  return bytes;
};

const envolver = (pieza) => {
  const base64 = readFileSync(join(COMPILADO, `${pieza}.wasm`)).toString('base64');
  writeFileSync(join(DIST, `${pieza}.mjs`), `export default (${deBase64})('${base64}');\n`);
};

compilar();
rmSync(DIST, { recursive: true, force: true });
mkdirSync(DIST);
const PRODUCTO = [
  'index.html',
  'mesa.css',
  'letra',
  'app.mjs',
  'motor.mjs',
  'mesa',
  'pantalla',
  '_headers',
];
for (const nombre of PRODUCTO) {
  cpSync(join(WEB, nombre), join(DIST, nombre), { recursive: true });
}
envolver('armar');
envolver('dibujar');
if (opciones.telefono) cpSync(join(RAIZ, 'pruebas', 'telefono'), DIST, { recursive: true });
writeFileSync(join(DIST, 'sw.js'), prologoSw(DIST) + readFileSync(join(WEB, 'sw.js'), 'utf8'));
