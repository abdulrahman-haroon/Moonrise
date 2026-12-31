import { NgTemplateOutlet } from '@angular/common';
import {
  ChangeDetectionStrategy,
  Component,
  DestroyRef,
  ElementRef,
  afterNextRender,
  computed,
  effect,
  inject,
  signal,
  viewChild,
} from '@angular/core';

import {
  BRIDGE,
  Bridge,
  Config,
  Events,
  Health,
  Logged,
  Models,
  OrbState,
  Spending,
  Spent,
} from '../bridge';
import { OrbRenderer } from '../orb/renderer';

export const PAGES = ['settings', 'models', 'permissions', 'activity', 'setup'] as const;
export type Page = (typeof PAGES)[number];
type Switch = 'wake' | 'read_aloud' | 'reduce_motion' | 'autostart' | 'claude';

const TITLES: Record<Page, string> = {
  settings: 'General',
  models: 'Models',
  permissions: 'Permissions',
  activity: 'Activity',
  setup: 'Check setup',
};

const SUGGESTED_MODELS = ['qwen3.5:9b', 'qwen3.5:4b'];
const DOMAINS = ['mail.google.com', 'github.com', 'youtube.com', 'google.com', 'duckduckgo.com'];
const FILTERS = ['All', 'Left this PC', 'Refused'] as const;
const TIERS: Record<string, string> = {
  read: 'Read only',
  reversible: 'Can be undone',
  irreversible: 'Asked first',
  blocked: 'Refused',
};
const NOTICE_MS = 5000;

@Component({
  selector: 'app-panel',
  imports: [NgTemplateOutlet],
  templateUrl: './panel.html',
  changeDetection: ChangeDetectionStrategy.OnPush,
})
export class Panel {
  private readonly bridge = inject(BRIDGE);
  private readonly canvas = viewChild.required<ElementRef<HTMLCanvasElement>>('orb');
  private readonly content = viewChild.required<ElementRef<HTMLElement>>('content');
  private readonly renderer = signal<OrbRenderer | null>(null);
  private readonly muted = signal(false);
  private readonly notice = signal<{ text: string; state: OrbState } | null>(null);
  private readonly problem = signal<{ at: string; text: string } | null>(null);
  private readonly nameDraft = signal<string | null>(null);
  private readonly aboutDraft = signal<string | null>(null);
  private fade?: ReturnType<typeof setTimeout>;

  protected readonly pages = PAGES;
  protected readonly titles = TITLES;
  protected readonly filters = FILTERS;
  protected readonly tiers = TIERS;
  protected readonly page = signal<Page>('setup');
  protected readonly config = signal<Config | null>(null);
  protected readonly models = signal<Models | null>(null);
  protected readonly health = signal<Health | null>(null);
  protected readonly spending = signal<Spending | null>(null);
  protected readonly microphones = signal<string[]>([]);
  protected readonly unplugged = computed(() => {
    const chosen = this.config()?.microphone;
    return chosen && !this.microphones().includes(chosen) ? chosen : null;
  });
  protected readonly entries = signal<Logged[]>([]);
  protected readonly filter = signal<(typeof FILTERS)[number]>('All');
  protected readonly pulling = signal<Events['pull'] | null>(null);
  protected readonly removing = signal<string | null>(null);
  protected readonly loading = signal(false);
  protected readonly update = signal<string | null | undefined>(undefined);
  protected readonly updating = signal(false);

  private readonly preferences = computed(() => this.config()?.preferences.join('\n') ?? '');
  protected readonly name = computed(() => this.nameDraft() ?? this.config()?.nickname ?? '');
  protected readonly about = computed(() => this.aboutDraft() ?? this.preferences());
  protected readonly renamed = computed(
    () => this.name().trim() !== (this.config()?.nickname ?? ''),
  );
  protected readonly described = computed(
    () => facts(this.about()).join('\n') !== this.preferences(),
  );
  protected readonly silent = computed(() => this.health()?.microphone === false);
  protected readonly line = computed(() => {
    const notice = this.notice();
    const pulling = this.pulling();
    const config = this.config();
    if (notice) return notice.text;
    if (pulling) return `Downloading ${pulling.model}`;
    if (this.silent()) return 'No microphone found';
    if (this.muted()) return 'Muted. Unmute it from the tray.';
    if (config?.wake && config.nickname) return `Say “${config.nickname}”, or hold Ctrl+Alt+Period`;
    return 'Hold Ctrl+Alt+Period to talk';
  });
  protected readonly checks = computed(() => {
    const health = this.health();
    if (!health) return [];
    const check = (name: string, good: boolean, yes: string, no: string) => ({
      name,
      good,
      result: good ? yes : no,
    });
    return [
      check('Microphone', health.microphone, 'Ready', 'Not found'),
      check('Ollama on 127.0.0.1', health.ollama, 'Running', 'Not running'),
      check(`Planner model ${this.config()?.planner_model}`, health.planner, 'Ready', 'Missing'),
      check(`Speech model ${this.config()?.speech_model}`, health.speech, 'Ready', 'Missing'),
      check('Voice detector', health.voice_detector, 'Ready', 'Missing'),
      check('Talk key Ctrl+Alt+Period', health.hotkey, 'Ready', 'Taken by another app'),
    ];
  });
  private readonly mood = computed<OrbState>(() => {
    const notice = this.notice();
    if (notice) return notice.state;
    if (this.pulling()) return 'executing';
    return this.silent() || this.muted() ? 'muted' : 'idle';
  });

  protected readonly shown = computed(() => {
    const filter = this.filter();
    return this.entries().filter(
      (e) => filter === 'All' || (filter === 'Refused' ? e.tier === 'blocked' : e.left_pc),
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
  protected readonly domains = computed(() => union(DOMAINS, this.config()?.permissions.domains));
  protected readonly suggestions = computed(() => {
    const installed = new Set(this.models()?.installed.map((m) => m.name));
    return SUGGESTED_MODELS.filter((name) => !installed.has(name));
  });

  constructor() {
    const destroy = inject(DestroyRef);
    effect(() => this.renderer()?.show(this.mood()));
    effect(() => this.renderer()?.calm(this.config()?.reduce_motion ?? false));
    afterNextRender(() => this.renderer.set(new OrbRenderer(this.canvas().nativeElement)));
    destroy.onDestroy(() => {
      clearTimeout(this.fade);
      this.renderer()?.destroy();
    });
    void this.connect(destroy);
  }

  protected frame(action: Parameters<Bridge['frame']>[0]): void {
    void this.bridge.frame(action);
  }

  protected longDate(date: string): string {
    return new Date(`${date}T00:00`).toLocaleDateString('en-GB', { dateStyle: 'long' });
  }

  protected failure(at: string): string | null {
    const problem = this.problem();
    return problem?.at === at ? problem.text : null;
  }

  protected describedBy(at: string): string {
    return this.failure(at) ? `${at}-hint ${at}-error` : `${at}-hint`;
  }

  protected async open(page: Page): Promise<void> {
    if (page !== this.page()) this.content().nativeElement.scrollTop = 0;
    this.page.set(page);
    this.clear();
    this.removing.set(null);
    this.loading.set(true);
    await this.attempt(page, async () => {
      if (page === 'models') this.models.set(await this.bridge.call<Models>('models'));
      if (page === 'activity') this.entries.set(await this.bridge.call<Logged[]>('activity'));
      if (page === 'settings') {
        this.microphones.set(await this.bridge.call<string[]>('microphones'));
        this.spending.set(await this.bridge.call<Spending>('usage'));
      }
      if (page === 'setup' || page === 'settings')
        this.health.set(await this.bridge.call<Health>('health'));
    });
    this.loading.set(false);
  }

  protected save(at: string, change: Partial<Config>, done: string): Promise<boolean> {
    return this.attempt(at, async () => {
      const current = this.config();
      if (!current) throw new Error('The settings have not loaded yet');
      const next = { ...current, ...change };
      await this.bridge.call('save', {
        change: {
          domains: next.permissions.domains,
          planner_model: next.planner_model,
          speech_model: next.speech_model,
          read_aloud: next.read_aloud,
          reduce_motion: next.reduce_motion,
          autostart: next.autostart,
          nickname: next.nickname,
          wake: next.wake,
          preferences: next.preferences,
          claude: next.claude,
        },
      });
      this.config.set(next);
      this.announce(done, 'done');
    });
  }

  protected isOn(key: Switch): boolean {
    return this.config()?.[key] ?? false;
  }

  protected async flip(key: Switch, box: HTMLInputElement): Promise<void> {
    if (!(await this.save(key, { [key]: box.checked }, 'Saved'))) box.checked = !box.checked;
  }

  protected async toggle(domain: string, box: HTMLInputElement): Promise<void> {
    const kept = (this.config()?.permissions.domains ?? []).filter((d) => d !== domain);
    const permissions = { domains: box.checked ? [...kept, domain] : kept };
    if (!(await this.save(`domains-${domain}`, { permissions }, 'Permissions saved')))
      box.checked = !box.checked;
  }

  protected async listenOn(select: HTMLSelectElement): Promise<void> {
    const name = select.value;
    const saved = await this.attempt('microphone', async () => {
      await this.bridge.call('use_microphone', { name });
      this.announce('Microphone saved', 'done');
    });
    if (!saved) select.value = this.config()?.microphone ?? '';
  }

  protected editName(value: string): void {
    this.nameDraft.set(value);
    this.clear();
  }

  protected editAbout(value: string): void {
    this.aboutDraft.set(value);
    this.clear();
  }

  protected async rename(): Promise<void> {
    if (!this.renamed()) return;
    const draft = this.nameDraft();
    const nickname = this.name().trim();
    const config = this.config();
    const wake = nickname !== '' && (config?.nickname ? config.wake : true);
    const done = nickname ? 'Wake name saved' : 'Wake name removed';
    if ((await this.save('nickname', { nickname, wake }, done)) && this.nameDraft() === draft)
      this.nameDraft.set(null);
  }

  protected async describe(): Promise<void> {
    const draft = this.aboutDraft();
    const preferences = facts(this.about());
    if ((await this.save('about', { preferences }, 'Facts saved')) && this.aboutDraft() === draft)
      this.aboutDraft.set(null);
  }

  protected async pull(name: string, at = `pull-${name}`): Promise<void> {
    this.pulling.set({ model: name, status: 'starting', percent: null });
    const pulled = await this.attempt(at, () => this.bridge.call('pull', { name }));
    this.pulling.set(null);
    if (!pulled) return;
    this.announce(`Downloaded ${name}`, 'done');
    await this.attempt('models', async () =>
      this.models.set(await this.bridge.call<Models>('models')),
    );
  }

  protected async pullFromClipboard(): Promise<void> {
    await this.attempt('pull-copied', async () => {
      const name = await this.bridge.call<string>('clipboard_model');
      await this.pull(name, 'pull-copied');
    });
  }

  protected async remove(name: string): Promise<void> {
    if (this.removing() !== name) {
      this.removing.set(name);
      return;
    }
    await this.attempt(`model-${name}`, async () => {
      await this.bridge.call('delete_model', { name });
      this.announce(`Deleted ${name}`, 'done');
      this.models.set(await this.bridge.call<Models>('models'));
    });
    this.removing.set(null);
  }

  protected async chooseFolder(): Promise<void> {
    await this.attempt('folder', () => this.bridge.call('choose_folder'));
  }

  protected used({ requests, input, output, cost }: Spent): string {
    const tokens = (input + output).toLocaleString('en');
    return `${requests} requests, ${tokens} tokens, about $${cost.toFixed(2)}`;
  }

  protected async checkForUpdate(): Promise<void> {
    await this.updateStep(async () =>
      this.update.set(await this.bridge.call<string | null>('check_update')),
    );
  }

  protected async installUpdate(): Promise<void> {
    await this.updateStep(() => this.bridge.call('install_update'));
  }

  private async updateStep(work: () => Promise<unknown>): Promise<void> {
    this.updating.set(true);
    await this.attempt('update', work);
    this.updating.set(false);
  }

  private async connect(destroy: DestroyRef): Promise<void> {
    const listeners = await Promise.all([
      this.bridge.on('page', (page) => {
        if ((PAGES as readonly string[]).includes(page)) void this.open(page as Page);
      }),
      this.bridge.on('config', (config) => this.config.set(config)),
      this.bridge.on('muted', (muted) => this.muted.set(muted)),
      this.bridge.on('pull', (progress) => this.pulling.set(progress)),
    ]);
    destroy.onDestroy(() => listeners.forEach((stop) => stop()));
    const initial = await this.bridge.call<{ config: Config; muted: boolean }>('initial');
    this.muted.set(initial.muted);
    this.config.set(initial.config);
    await this.open(this.page());
  }

  private async attempt(at: string, work: () => Promise<unknown>): Promise<boolean> {
    this.clear();
    try {
      await work();
      return true;
    } catch (error) {
      const text = error instanceof Error ? error.message : String(error);
      this.problem.set({ at, text });
      this.announce(text, 'error');
      return false;
    }
  }

  private announce(text: string, state: OrbState): void {
    clearTimeout(this.fade);
    this.notice.set({ text, state });
    this.fade = setTimeout(() => this.notice.set(null), NOTICE_MS);
  }

  private clear(): void {
    clearTimeout(this.fade);
    this.notice.set(null);
    this.problem.set(null);
  }
}

function facts(text: string): string[] {
  return text
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line !== '');
}

function union(base: string[], extra: string[] = []): string[] {
  return [...new Set([...base, ...extra])];
}
