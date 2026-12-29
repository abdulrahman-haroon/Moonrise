import {
  ChangeDetectionStrategy,
  Component,
  DestroyRef,
  computed,
  inject,
  signal,
} from '@angular/core';

import { BRIDGE, Config, Events, Health, Logged, Models } from '../bridge';

export const PAGES = ['settings', 'models', 'permissions', 'activity', 'setup'] as const;
export type Page = (typeof PAGES)[number];

const TITLES: Record<Page, string> = {
  settings: 'Settings',
  models: 'Models',
  permissions: 'Permissions',
  activity: 'Activity',
  setup: 'Check setup',
};

const ICONS: Record<Page, string> = {
  settings: 'M4 8h9m4 0h3M4 16h3m4 0h9M15 6v4M9 14v4',
  models: 'M7 7h10v10H7zM10 3v4m4-4v4m-4 10v4m4-4v4M3 10h4m-4 4h4m10-4h4m-4 4h4',
  permissions: 'M12 3l7 3v5c0 5-3 8-7 10-4-2-7-5-7-10V6zM9 12l2 2 4-4',
  activity: 'M3 12h4l3-7 4 14 3-7h4',
  setup: 'M12 3a9 9 0 100 18 9 9 0 000-18M8 12l3 3 5-6',
};
const APP_NAMES: Record<string, string> = {
  firefox: 'Firefox',
  code: 'VS Code',
  devenv: 'Visual Studio',
  notepad: 'Notepad',
  explorer: 'File Explorer',
  msedge: 'Edge',
  chrome: 'Chrome',
  winword: 'Word',
};
const SUGGESTED_MODELS = ['qwen3.5:9b', 'qwen3.5:4b'];
const APPS = ['firefox', 'code', 'devenv', 'notepad', 'explorer', 'msedge', 'chrome', 'winword'];
const DOMAINS = ['mail.google.com', 'github.com', 'youtube.com', 'google.com', 'duckduckgo.com'];
const FILTERS = ['All', 'Left this PC', 'Blocked'] as const;

@Component({
  selector: 'app-panel',
  templateUrl: './panel.html',
  changeDetection: ChangeDetectionStrategy.OnPush,
})
export class Panel {
  private readonly bridge = inject(BRIDGE);

  protected readonly pages = PAGES;
  protected readonly titles = TITLES;
  protected readonly icons = ICONS;
  protected readonly filters = FILTERS;
  protected readonly page = signal<Page>('setup');
  protected readonly config = signal<Config | null>(null);
  protected readonly models = signal<Models | null>(null);
  protected readonly health = signal<Health | null>(null);
  protected readonly entries = signal<Logged[]>([]);
  protected readonly filter = signal<(typeof FILTERS)[number]>('All');
  protected readonly pulling = signal<Events['pull'] | null>(null);
  protected readonly removing = signal<string | null>(null);
  protected readonly message = signal('');

  protected readonly shown = computed(() => {
    const filter = this.filter();
    return this.entries().filter(
      (e) => filter === 'All' || (filter === 'Blocked' ? e.tier === 'blocked' : e.left_pc),
    );
  });
  protected readonly days = computed(() => {
    const days: { date: string; entries: Logged[] }[] = [];
    for (const entry of this.shown()) {
      const date = entry.at.slice(0, 10);
      const last = days.at(-1);
      if (last?.date === date) last.entries.push(entry);
      else days.push({ date, entries: [entry] });
    }
    return days;
  });
  protected readonly apps = computed(() => union(APPS, this.config()?.permissions.apps));
  protected readonly domains = computed(() => union(DOMAINS, this.config()?.permissions.domains));
  protected readonly suggestions = computed(() => {
    const installed = new Set(this.models()?.installed.map((m) => m.name));
    return SUGGESTED_MODELS.filter((name) => !installed.has(name));
  });

  constructor() {
    const destroy = inject(DestroyRef);
    void this.connect(destroy);
  }

  protected label(app: string): string {
    return APP_NAMES[app] ?? app;
  }

  protected async open(page: Page): Promise<void> {
    this.page.set(page);
    this.message.set('');
    this.removing.set(null);
    await this.attempt(async () => {
      if (page === 'models') this.models.set(await this.bridge.call<Models>('models'));
      if (page === 'activity') this.entries.set(await this.bridge.call<Logged[]>('activity'));
      if (page === 'setup') {
        this.health.set(null);
        this.health.set(await this.bridge.call<Health>('health'));
      }
    });
  }

  protected async update(change: Partial<Config>): Promise<void> {
    const current = this.config();
    if (!current) return;
    const next = { ...current, ...change };
    await this.attempt(async () => {
      await this.bridge.call('save', {
        change: {
          apps: next.permissions.apps,
          domains: next.permissions.domains,
          planner_model: next.planner_model,
          speech_model: next.speech_model,
          read_aloud: next.read_aloud,
          reduce_motion: next.reduce_motion,
          autostart: next.autostart,
          nickname: next.nickname,
          wake: next.wake,
          preferences: next.preferences,
        },
      });
      this.config.set(next);
    });
  }

  private async save(change: Partial<Config>): Promise<void> {
    this.message.set('');
    await this.update(change);
    if (!this.message()) this.message.set('Saved');
  }

  protected toggle(list: 'apps' | 'domains', value: string, on: boolean): void {
    const permissions = this.config()?.permissions;
    if (!permissions) return;
    const kept = permissions[list].filter((v) => v !== value);
    void this.update({ permissions: { ...permissions, [list]: on ? [...kept, value] : kept } });
  }

  protected rename(value: string): void {
    const nickname = value.trim();
    void this.save({ nickname, wake: nickname !== '' });
  }

  protected describe(value: string): void {
    const preferences = value
      .split('\n')
      .map((line) => line.trim())
      .filter((line) => line !== '');
    void this.save({ preferences });
  }

  protected async pull(name: string): Promise<void> {
    this.pulling.set({ model: name, status: 'starting', percent: null });
    await this.attempt(async () => {
      await this.bridge.call('pull', { name });
      this.message.set(`Downloaded ${name}`);
    });
    this.pulling.set(null);
    this.models.set(await this.bridge.call<Models>('models'));
  }

  protected async pullFromClipboard(): Promise<void> {
    await this.attempt(async () => {
      const name = await this.bridge.call<string>('clipboard_model');
      await this.pull(name);
    });
  }

  protected async remove(name: string): Promise<void> {
    if (this.removing() !== name) {
      this.removing.set(name);
      return;
    }
    await this.attempt(async () => {
      await this.bridge.call('delete_model', { name });
      this.message.set(`Deleted ${name}`);
      this.models.set(await this.bridge.call<Models>('models'));
    });
    this.removing.set(null);
  }

  protected async chooseFolder(): Promise<void> {
    await this.attempt(() => this.bridge.call('choose_folder'));
  }

  private async connect(destroy: DestroyRef): Promise<void> {
    const listeners = await Promise.all([
      this.bridge.on('page', (page) => {
        if ((PAGES as readonly string[]).includes(page)) void this.open(page as Page);
      }),
      this.bridge.on('config', (config) => this.config.set(config)),
      this.bridge.on('pull', (progress) => this.pulling.set(progress)),
    ]);
    destroy.onDestroy(() => listeners.forEach((stop) => stop()));
    const initial = await this.bridge.call<{ config: Config }>('initial');
    this.config.set(initial.config);
    await this.open(this.page());
  }

  private async attempt(work: () => Promise<unknown>): Promise<void> {
    try {
      await work();
    } catch (error) {
      this.message.set(String(error));
    }
  }
}

function union(base: string[], extra: string[] = []): string[] {
  return [...new Set([...base, ...extra])];
}
