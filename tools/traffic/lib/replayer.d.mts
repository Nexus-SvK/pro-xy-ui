// Types for replayer.mjs, used by the app's TypeScript tests.

export interface ReplayOptions {
  file: string;
  port?: number;
  host?: string;
  /** 1 = original timing, 2 = twice as fast, 0 = everything at once. */
  speed?: number;
  loop?: boolean;
  log?: (message: string) => void;
}

export interface Replay {
  url: string;
  eventCount: number;
  close(): Promise<void>;
}

export function startReplay(options: ReplayOptions): Promise<Replay>;
