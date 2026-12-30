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

import { BRIDGE, Config, IDLE, OrbState, View } from '../bridge';
import { OrbRenderer } from './renderer';

const IDLE_HEIGHT = 190;
const OVERLAY_TOP = 134;
const MARGIN = 40;
const COLLAPSE_MS = 450;
const READING_MS = 75;

const LINGER: Partial<Record<OrbState, number>> = {
  done: 3000,
  stopped: 2500,
  error: 7000,
  replying: 9000,
};

@Component({
  selector: 'app-orb',
  templateUrl: './orb.html',
  changeDetection: ChangeDetectionStrategy.OnPush,
})
export class Orb {
  private readonly bridge = inject(BRIDGE);
  private readonly canvas = viewChild.required<ElementRef<HTMLCanvasElement>>('canvas');
  private readonly say = viewChild.required<ElementRef<HTMLElement>>('say');

  protected readonly view = signal<View>(IDLE);
  protected readonly muted = signal(false);
  protected readonly attending = signal(false);
  protected readonly listening = signal(false);
  private readonly readAloud = signal(false);
  private readonly reduceMotion = signal(false);
  private readonly renderer = signal<OrbRenderer | null>(null);

  protected readonly state = computed<OrbState>(() => {
    if (this.muted()) return 'muted';
    return this.listening() ? 'listening' : this.view().state;
  });
  private readonly active = computed(
    () => this.attending() || (this.state() !== 'idle' && this.state() !== 'muted'),
  );
  private readonly line = computed(() => {
    const view = this.view();
    return (this.state() === 'executing' && view.steps[view.at]) || view.line;
  });
  protected readonly card = computed(() => {
    const view = this.view();
    switch (this.state()) {
      case 'confirm':
      case 'error':
        return true;
      case 'idle':
      case 'muted':
      case 'listening':
        return view.choices.length > 0;
      default:
        return !!this.line() || !!view.note || view.choices.length > 0;
    }
  });
  protected readonly words = computed(() => this.line().split(' '));

  private linger?: ReturnType<typeof setTimeout>;
  private shrink?: ReturnType<typeof setTimeout>;

  constructor() {
    const destroy = inject(DestroyRef);
    effect(() => this.renderer()?.show(this.attending() ? 'listening' : this.state()));
    effect(() => this.renderer()?.calm(this.reduceMotion()));
    effect(() => document.documentElement.classList.toggle('calm', this.reduceMotion()));
    void this.connect(destroy);
    afterNextRender(() => {
      this.renderer.set(new OrbRenderer(this.canvas().nativeElement));
      const observer = new ResizeObserver(() => this.fit());
      observer.observe(this.say().nativeElement);
      destroy.onDestroy(() => {
        observer.disconnect();
        this.renderer()?.destroy();
      });
    });
    effect(() => {
      this.active();
      this.card();
      this.fit();
    });
  }

  protected confirm(): void {
    void this.bridge.call('confirm', { question: this.view().question });
  }

  protected deny(): void {
    void this.bridge.call('deny');
  }

  protected pick(number: number): void {
    void this.bridge.call('pick', { number, question: this.view().question });
  }

  private async connect(destroy: DestroyRef): Promise<void> {
    const listeners = await Promise.all([
      this.bridge.on('view', (view) => this.receive(view)),
      this.bridge.on('mic', ({ active, level }) => {
        if (active) speechSynthesis?.cancel();
        this.listening.set(active);
        this.renderer()?.hear(level);
      }),
      this.bridge.on('muted', (muted) => this.muted.set(muted)),
      this.bridge.on('config', (config) => this.apply(config)),
      this.bridge.on('attending', (attending) => this.attending.set(attending)),
      this.bridge.on('level', (level) => this.renderer()?.hear(level)),
    ]);
    destroy.onDestroy(() => listeners.forEach((stop) => stop()));
    const initial = await this.bridge.call<{ view: View; config: Config; muted: boolean }>(
      'initial',
    );
    this.muted.set(initial.muted);
    this.apply(initial.config);
    this.receive(initial.view);
  }

  private receive(view: View): void {
    clearTimeout(this.linger);
    this.view.set(view);
    const linger = view.question === null ? LINGER[view.state] : undefined;
    if (linger) {
      const time = Math.max(linger, view.line.length * READING_MS);
      this.linger = setTimeout(() => this.view.set(IDLE), time);
    }
    this.speak(view);
  }

  private apply(config: Config): void {
    this.readAloud.set(config.read_aloud);
    this.reduceMotion.set(config.reduce_motion);
  }

  private speak(view: View): void {
    if (!this.readAloud() || view.state === 'executing' || view.state === 'thinking') return;
    const voice = speechSynthesis
      .getVoices()
      .find((v) => v.localService && v.lang.startsWith('en'));
    if (!voice || !view.line) return;
    const utterance = new SpeechSynthesisUtterance(view.line);
    utterance.voice = voice;
    const heard = (on: boolean) => void this.bridge.call('speaking', { on });
    utterance.onend = utterance.onerror = () => heard(false);
    speechSynthesis.cancel();
    heard(true);
    speechSynthesis.speak(utterance);
  }

  private fit(): void {
    clearTimeout(this.shrink);
    const apply = (height: number, visible: boolean) =>
      void this.bridge.call('fit', { height, visible });
    if (this.active()) {
      const card = this.card() ? OVERLAY_TOP + this.say().nativeElement.offsetHeight : 0;
      apply(Math.max(IDLE_HEIGHT, card + MARGIN), true);
    } else {
      this.shrink = setTimeout(() => apply(IDLE_HEIGHT, false), COLLAPSE_MS);
    }
  }
}
