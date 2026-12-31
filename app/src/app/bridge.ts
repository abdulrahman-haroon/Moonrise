import { InjectionToken } from '@angular/core';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';

export type OrbState =
  | 'idle'
  | 'listening'
  | 'thinking'
  | 'replying'
  | 'confirm'
  | 'executing'
  | 'done'
  | 'stopped'
  | 'error'
  | 'muted';

export interface View {
  state: OrbState;
  line: string;
  note: string | null;
  choices: string[];
  preview: [string, string][];
  steps: string[];
  at: number;
  leaves_pc: boolean | null;
  question: number | null;
}

export interface Config {
  permissions: { domains: string[] };
  folder: string | null;
  planner_model: string;
  speech_model: string;
  microphone: string;
  read_aloud: boolean;
  reduce_motion: boolean;
  autostart: boolean;
  nickname: string;
  wake: boolean;
  preferences: string[];
  claude: boolean;
}

export interface Spent {
  requests: number;
  input: number;
  output: number;
  cost: number;
}

export interface Spending {
  today: Spent;
  month: Spent;
}

export interface Model {
  name: string;
  gigabytes: number;
  quantization: string;
  license: string;
  fit: string;
  benchmark: string | null;
  recommended: boolean;
}

export interface Models {
  installed: Model[];
  computer: { video_gigabytes: number | null; memory_gigabytes: number };
  speech: string[];
}

export interface Logged {
  at: string;
  heard: string;
  action: string;
  tier: string;
  result: string;
  left_pc: boolean;
}

export interface Health {
  microphone: boolean;
  ollama: boolean;
  planner: boolean;
  speech: boolean;
  voice_detector: boolean;
  hotkey: boolean;
  models_folder: string;
}

export interface Events {
  view: View;
  mic: { active: boolean; level: number };
  muted: boolean;
  attending: boolean;
  level: number;
  config: Config;
  page: string;
  pull: { model: string; status: string; percent: number | null };
}

export interface Bridge {
  call<T = void>(command: string, args?: Record<string, unknown>): Promise<T>;
  on<K extends keyof Events>(event: K, handler: (payload: Events[K]) => void): Promise<() => void>;
  frame(action: 'minimize' | 'toggleMaximize' | 'close'): Promise<void>;
}

export const BRIDGE = new InjectionToken<Bridge>('bridge', {
  providedIn: 'root',
  factory: () => ({
    call: <T>(command: string, args?: Record<string, unknown>) => invoke<T>(command, args),
    on: <K extends keyof Events>(event: K, handler: (payload: Events[K]) => void) =>
      listen<Events[K]>(event, (e) => handler(e.payload)),
    frame: (action) => getCurrentWindow()[action](),
  }),
});

export const IDLE: View = {
  state: 'idle',
  line: '',
  note: null,
  choices: [],
  preview: [],
  steps: [],
  at: 0,
  leaves_pc: null,
  question: null,
};
