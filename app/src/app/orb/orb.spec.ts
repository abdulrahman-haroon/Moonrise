import { TestBed } from '@angular/core/testing';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { BRIDGE, Bridge, Config, IDLE, View } from '../bridge';
import { Orb } from './orb';

const config: Config = {
  permissions: { domains: [] },
  folder: null,
  planner_model: 'm',
  microphone: '',
  speech_model: 's',
  read_aloud: false,
  reduce_motion: false,
  autostart: true,
  nickname: '',
  wake: false,
  preferences: [],
  claude: false,
};

describe('Orb', () => {
  const calls: [string, unknown][] = [];
  const listeners = new Map<string, (payload: never) => void>();
  const bridge = {
    call: (command: string, args?: unknown) => {
      calls.push([command, args]);
      return Promise.resolve(command === 'initial' ? { view: IDLE, config, muted: false } : null);
    },
    on: (event: string, handler: (payload: never) => void) => {
      listeners.set(event, handler);
      return Promise.resolve(() => undefined);
    },
  } as unknown as Bridge;

  const show = (view: View) => listeners.get('view')?.(view as never);
  const lastFit = () => calls.filter(([command]) => command === 'fit').at(-1)?.[1];

  beforeEach(() => {
    calls.length = 0;
    listeners.clear();
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe(): void {}
        disconnect(): void {}
      },
    );
    vi.stubGlobal('matchMedia', () => ({ matches: false }));
    HTMLCanvasElement.prototype.getContext = () => null;
    TestBed.configureTestingModule({ providers: [{ provide: BRIDGE, useValue: bridge }] });
  });

  afterEach(() => vi.unstubAllGlobals());

  it('stays hidden until there is something to show', async () => {
    const fixture = TestBed.createComponent(Orb);
    fixture.detectChanges();
    await vi.waitFor(() => expect(lastFit()).toEqual({ height: 190, visible: false }));

    show({ ...IDLE, state: 'replying', line: 'Hello' });
    fixture.detectChanges();
    await vi.waitFor(() => expect(lastFit()).toMatchObject({ visible: true }));
    fixture.destroy();
  });

  it('shows every reply and step under the orb', async () => {
    const fixture = TestBed.createComponent(Orb);
    fixture.detectChanges();
    await vi.waitFor(() => expect(calls.map(([command]) => command)).toContain('initial'));
    await fixture.whenStable();
    const open = () => (fixture.nativeElement as HTMLElement).querySelector('.say.open');
    const see = (view: View) => {
      show(view);
      fixture.detectChanges();
      return open();
    };

    expect(see({ ...IDLE, state: 'executing', line: 'Working' })).not.toBeNull();
    expect(see({ ...IDLE, state: 'replying', line: 'Done' })).not.toBeNull();
    expect(see({ ...IDLE, state: 'listening', line: 'Listening' })).toBeNull();
    expect(see({ ...IDLE, state: 'replying', line: 'word '.repeat(60) })).not.toBeNull();
    expect(see({ ...IDLE, state: 'confirm', line: 'Go ahead?', question: 1 })).not.toBeNull();
    fixture.destroy();
  });
});
