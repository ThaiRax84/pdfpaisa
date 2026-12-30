const avisar = (texto) => {
  const aviso = document.createElement('p');
  aviso.setAttribute('role', 'alert');
  aviso.textContent = texto;
  document.body.append(aviso);
};

const motor = new Worker('motor.mjs', { type: 'module' });
motor.addEventListener('message', ({ data }) => {
  if (data.error === 'navegador-sin-soporte') {
    avisar('Tu navegador no puede abrir el motor de PDF Paisa. Actualízalo o prueba con otro.');
  }
});
motor.addEventListener('error', () => avisar('No se pudo arrancar el motor. Recarga la página.'));
// Un pedido vacío: la respuesta dice si este navegador puede con el motor.
motor.postMessage({ id: 0, accion: 'contar', bytes: new Uint8Array() });

navigator.serviceWorker.register('sw.js');
