import { open, post, close, show, hide, onGlassEvent, onGlassClosed } from 'tauri-plugin-rust-glass';

const logEl = document.getElementById('log')!;
function log(line: string) {
  logEl.textContent += `${new Date().toLocaleTimeString()}  ${line}\n`;
  logEl.scrollTop = logEl.scrollHeight;
}

let settingsId: string | null = null;
let overlayId: string | null = null;

async function openWindow(scene: string, payload: unknown): Promise<string | null> {
  try {
    const id = await open(scene, payload);
    log(`opened ${scene}: ${id}`);

    await onGlassEvent(id, (name, data) => {
      log(`[${scene}] event ${name}: ${JSON.stringify(data)}`);
    });

    await onGlassClosed(id, (clean) => {
      log(`[${scene}] closed (clean: ${clean})`);
      if (scene === 'settings') settingsId = null;
      if (scene === 'overlay') overlayId = null;
    });
    return id;
  } catch (e) {
    log(`failed to open ${scene}: ${e}`);
    return null;
  }
}

document.getElementById('open-settings')!.addEventListener('click', async () => {
  if (settingsId) return log('settings already open');
  settingsId = await openWindow('settings', { volume: 0.3, wifi: true });
});

document.getElementById('open-overlay')!.addEventListener('click', async () => {
  if (overlayId) return log('overlay already open');
  overlayId = await openWindow('overlay', null);
});

document.getElementById('send-volume')!.addEventListener('click', async () => {
  if (!settingsId) return log('settings is not open');
  const value = parseFloat((document.getElementById('volume') as HTMLInputElement).value);
  await post(settingsId, { type: 'set-volume', value });
  log(`sent set-volume ${value}`);
});

document.getElementById('hide-settings')!.addEventListener('click', async () => {
  if (settingsId) await hide(settingsId);
});
document.getElementById('show-settings')!.addEventListener('click', async () => {
  if (settingsId) await show(settingsId);
});
document.getElementById('close-settings')!.addEventListener('click', async () => {
  if (settingsId) await close(settingsId);
});
