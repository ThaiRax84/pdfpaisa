// Chrome sin ventana manejado por su puerto de depuración, para probar en el navegador de verdad.
import { spawn } from 'node:child_process';
import { EventEmitter, once } from 'node:events';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const CHROME =
  process.env.CHROME ??
  (process.platform === 'win32'
    ? 'C:/Program Files/Google/Chrome/Application/chrome.exe'
    : 'google-chrome');

const direccionDeDepuracion = (proceso) =>
  new Promise((listo, fallar) => {
    let salida = '';
    proceso.stderr.on('data', (trozo) => {
      salida += trozo;
      const hallada = salida.match(/ws:\/\/\S+/);
      if (hallada) listo(hallada[0]);
    });
    proceso.on('error', fallar);
    proceso.on('exit', () => fallar(new Error(`Chrome se cerró al abrir: ${salida}`)));
  });

// La página puede cerrar un worker recién nacido antes de que oiga lo que se le pide.
export const siSigueAbierto = (pedido) =>
  pedido.catch((error) => {
    if (!error.message.includes('Session with given id not found')) throw error;
  });

export async function abrirChrome() {
  const perfil = mkdtempSync(join(tmpdir(), 'pdfpaisa-chrome-'));
  const proceso = spawn(
    CHROME,
    [
      '--headless=new',
      '--no-first-run',
      '--no-default-browser-check',
      '--remote-debugging-port=0',
      `--user-data-dir=${perfil}`,
      'about:blank',
    ],
    { stdio: ['ignore', 'ignore', 'pipe'] },
  );
  const socket = new WebSocket(await direccionDeDepuracion(proceso));
  await once(socket, 'open');

  const eventos = new EventEmitter();
  const esperas = new Map();
  let ultimo = 0;
  socket.addEventListener('message', ({ data }) => {
    const { id, method, params, sessionId, result, error } = JSON.parse(data);
    if (!id) return eventos.emit(method, params, sessionId);
    const { listo, fallar } = esperas.get(id);
    esperas.delete(id);
    if (error) fallar(new Error(error.message));
    else listo(result);
  });
  const enviar = (method, params = {}, sessionId) =>
    new Promise((listo, fallar) => {
      esperas.set(++ultimo, { listo, fallar });
      socket.send(JSON.stringify({ id: ultimo, method, params, sessionId }));
    });

  const evaluar = async (expresion, sesion) => {
    const { result, exceptionDetails } = await enviar(
      'Runtime.evaluate',
      { expression: expresion, awaitPromise: true, returnByValue: true },
      sesion,
    );
    if (exceptionDetails) {
      throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    }
    return result.value;
  };

  // `antesDelWorker` corre dentro de cada worker de la página antes que su código.
  async function abrirPagina({ antesDelWorker } = {}) {
    const { targetId } = await enviar('Target.createTarget', { url: 'about:blank' });
    const { sessionId } = await enviar('Target.attachToTarget', { targetId, flatten: true });
    const errores = [];
    const trabajadores = [];
    eventos.on('Runtime.exceptionThrown', ({ exceptionDetails }, sesion) => {
      if (sesion === sessionId) errores.push(exceptionDetails.exception?.description);
    });
    eventos.on('Target.attachedToTarget', async (hijo, sesion) => {
      if (sesion !== sessionId || hijo.targetInfo.type !== 'worker') return;
      trabajadores.push(hijo.sessionId);
      if (!antesDelWorker) return;
      // El worker nace detenido: se prepara y se suelta.
      await siSigueAbierto(evaluar(antesDelWorker, hijo.sessionId));
      await siSigueAbierto(enviar('Runtime.runIfWaitingForDebugger', {}, hijo.sessionId));
    });
    await enviar('Runtime.enable', {}, sessionId);
    await enviar('Page.enable', {}, sessionId);
    await enviar(
      'Target.setAutoAttach',
      { autoAttach: true, waitForDebuggerOnStart: Boolean(antesDelWorker), flatten: true },
      sessionId,
    );

    const cargada = async (accion) => {
      const evento = once(eventos, 'Page.loadEventFired');
      await accion();
      await evento;
    };

    return {
      errores,
      trabajadores,
      sesion: sessionId,
      // Para pedirle al navegador lo demás: teclas, ratón, tamaño, red y capturas.
      enviar: (method, params) => enviar(method, params, sessionId),
      // Se llama con la versión nueva ya esperando; la promesa devuelta avisa cuando queda activa.
      // Chrome también cuenta los service workers de sus extensiones, que no son del sitio.
      async vigilarRelevo(sitio) {
        let esperando;
        const activada = new Promise((listo) => {
          eventos.on('ServiceWorker.workerVersionUpdated', ({ versions }) => {
            const suyas = versions.filter(({ scriptURL }) => scriptURL.startsWith(sitio));
            for (const { versionId, status } of suyas) {
              if (status === 'installed') esperando = versionId;
              else if (versionId === esperando && status === 'activated') listo();
            }
          });
        });
        await enviar('ServiceWorker.enable', {}, sessionId);
        return { activada };
      },
      navegar: (url) => cargada(() => enviar('Page.navigate', { url }, sessionId)),
      recargar: () => cargada(() => enviar('Page.reload', {}, sessionId)),
      evaluar: (expresion, sesion = sessionId) => evaluar(expresion, sesion),
      cerrar: () => enviar('Target.closeTarget', { targetId }),
    };
  }

  async function cerrar() {
    const salida = once(proceso, 'exit');
    await enviar('Browser.close');
    await salida;
    rmSync(perfil, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
  }

  return { abrirPagina, cerrar, enviar, eventos };
}
