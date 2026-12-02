/**
 * Telemetry source selection.
 *
 *  - Inside the Tauri app: the native engine (Rust: btleplug BLE + the official Aidlab SDK
 *    core). No Python, this is the path that also works on iOS / Android.
 *  - In a plain browser (`npm run dev`): the Python WebSocket bridge, same as before.
 *
 * Both speak the same message schema (see types/telemetry.ts), covering Live Monitor,
 * Raw Data Recorder, and Replay. Add `?source=bridge` to the URL to force the Python
 * bridge inside Tauri (e.g. to compare both decoders).
 */

import { Channel, invoke } from '@tauri-apps/api/core';
import { BridgeCommand, BridgeMessage } from '../types/telemetry';
import { bridgeClient } from './bridgeClient';

export interface TelemetryTransport {
  readonly isOnline: boolean;
  /** Human readable description of where the data comes from. */
  readonly address: string;
  start(): void;
  stop(): void;
  send(cmd: BridgeCommand): boolean;
  onMessage(listener: (msg: BridgeMessage) => void): () => void;
  onConnection(listener: (online: boolean) => void): () => void;
}

export type TransportKind = 'native' | 'bridge';

class NativeTransport implements TelemetryTransport {
  readonly isOnline = true;
  readonly address = 'native BLE engine';
  private channel: Channel<BridgeMessage> | null = null;
  private listeners = new Set<(msg: BridgeMessage) => void>();

  start(): void {
    if (this.channel) return;
    const channel = new Channel<BridgeMessage>();
    channel.onmessage = (msg) => {
      for (const l of this.listeners) l(msg);
    };
    this.channel = channel;
    // The engine replays its current status/device list to the newly attached channel.
    invoke('native_attach', { onMessage: channel }).catch((err) => this.fail(`attach failed: ${err}`));
  }

  stop(): void {
    // The engine keeps running (a session survives a UI reload); just detach the listener.
    if (this.channel) this.channel.onmessage = () => undefined;
    this.channel = null;
  }

  send(cmd: BridgeCommand): boolean {
    invoke('native_command', { cmd }).catch((err) => this.fail(`${cmd.type} failed: ${err}`));
    return true;
  }

  onMessage(listener: (msg: BridgeMessage) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  onConnection(listener: (online: boolean) => void): () => void {
    listener(true);
    return () => undefined;
  }

  private fail(message: string): void {
    for (const l of this.listeners) l({ type: 'log', level: 'error', message: `Native engine: ${message}` });
  }
}

export const isTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
const forceBridge = typeof window !== 'undefined' && new URLSearchParams(window.location.search).get('source') === 'bridge';

export const transportKind: TransportKind = isTauri && !forceBridge ? 'native' : 'bridge';
export const telemetry: TelemetryTransport = transportKind === 'native' ? new NativeTransport() : bridgeClient;
