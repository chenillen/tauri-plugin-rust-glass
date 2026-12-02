import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

/** Opens a glass window: spawns the host process and resolves after the
 *  first frame is presented. Returns the window id. */
export async function open(scene: string, payload?: unknown): Promise<string> {
  return await invoke<string>('plugin:rust-glass|open', { scene, payload: payload ?? null });
}

/** Sends a message to the scene's `message` handler. */
export async function post(id: string, data: unknown): Promise<void> {
  return await invoke('plugin:rust-glass|post', { id, data });
}

/** Closes the window gracefully; the host process exits. */
export async function close(id: string): Promise<void> {
  return await invoke('plugin:rust-glass|close', { id });
}

/** Shows a hidden window. */
export async function show(id: string): Promise<void> {
  return await invoke('plugin:rust-glass|show', { id });
}

/** Hides the window; the process keeps running. */
export async function hide(id: string): Promise<void> {
  return await invoke('plugin:rust-glass|hide', { id });
}

interface EventPayload {
  id: string;
  name: string;
  data: unknown;
}

/** Listen for events emitted by one glass window's scene. */
export async function onGlassEvent(
  id: string,
  handler: (name: string, data: unknown) => void,
): Promise<UnlistenFn> {
  return await listen<EventPayload>('rust-glass://event', (e) => {
    if (e.payload.id === id) handler(e.payload.name, e.payload.data);
  });
}

/** Listen for a glass window closing (any cause, including host crashes). */
export async function onGlassClosed(id: string, handler: (clean: boolean) => void): Promise<UnlistenFn> {
  return await listen<{ id: string; clean: boolean }>('rust-glass://closed', (e) => {
    if (e.payload.id === id) handler(e.payload.clean);
  });
}

/** Listen for errors reported by a glass window's host process. */
export async function onGlassError(id: string, handler: (message: string) => void): Promise<UnlistenFn> {
  return await listen<{ id: string; message: string }>('rust-glass://error', (e) => {
    if (e.payload.id === id) handler(e.payload.message);
  });
}
