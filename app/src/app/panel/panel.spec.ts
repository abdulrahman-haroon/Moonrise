import { ComponentFixture, TestBed } from '@angular/core/testing';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { BRIDGE, Bridge, Config, Logged } from '../bridge';
import { Panel } from './panel';

const CONFIG: Config = {
  permissions: { domains: ['mail.google.com'] },
  folder: null,
  planner_model: 'planner',
  microphone: '',
  speech_model: 'speech',
  read_aloud: false,
  reduce_motion: true,
  autostart: false,
  nickname: 'Nova',
  wake: false,
  preferences: [],
  claude: false,
};
const HEALTH = {
  microphone: true,
  ollama: true,
  planner: true,
  speech: true,
  voice_detector: true,
  hotkey: true,
  models_folder: 'models',
};

const entry = (at: string, tier = 'read'): Logged => ({
  at,
  heard: 'open firefox',
  action: 'Open Firefox',
  tier,
  result: 'Done',
  left_pc: false,
});

describe('Panel', () => {
  let answers: Record<string, unknown>;
  let fixture: ComponentFixture<Panel>;
  let host: HTMLElement;
  const frame = vi.fn(() => Promise.resolve());
  const call = vi.fn((command: string): Promise<unknown> => {
    const answer = answers[command];
    return answer instanceof Error ? Promise.reject(answer) : Promise.resolve(answer);
  });

  const find = <T extends HTMLElement>(selector: string) => host.querySelector(selector) as T;
  const saveName = () => find<HTMLButtonElement>('[aria-label="Save wake name"]');
  const type = (selector: string, value: string) => {
    const field = find<HTMLInputElement>(selector);
    field.value = value;
    field.dispatchEvent(new Event('input'));
    fixture.detectChanges();
  };
  const go = async (title: string) => {
    const tab = [...host.querySelectorAll<HTMLButtonElement>('nav button')].find(
      (b) => b.textContent.trim() === title,
    );
    tab?.click();
    await fixture.whenStable();
    fixture.detectChanges();
  };
  const start = async (config: Partial<Config> = {}, page = 'General') => {
    answers['initial'] = { config: { ...CONFIG, ...config }, muted: false };
    fixture = TestBed.createComponent(Panel);
    host = fixture.nativeElement as HTMLElement;
    fixture.detectChanges();
    await vi.waitFor(() => expect(call).toHaveBeenCalledWith('health'));
    await go(page);
  };
  const saved = (change: Partial<Config>) =>
    vi.waitFor(() => {
      fixture.detectChanges();
      expect(call).toHaveBeenLastCalledWith('save', {
        change: expect.objectContaining(change) as unknown,
      });
    });

  beforeEach(() => {
    HTMLCanvasElement.prototype.getContext = () => null;
    call.mockClear();
    frame.mockClear();
    answers = { health: HEALTH, microphones: [] };
    const bridge = {
      call,
      frame,
      on: () => Promise.resolve(() => undefined),
    } as unknown as Bridge;
    TestBed.configureTestingModule({ providers: [{ provide: BRIDGE, useValue: bridge }] });
  });

  it('controls its own window from the title bar', async () => {
    await start();
    for (const name of ['Minimise', 'Maximise', 'Close']) find(`[aria-label="${name}"]`).click();

    expect(frame.mock.calls).toEqual([['minimize'], ['toggleMaximize'], ['close']]);
  });

  it('groups activity by day, newest first', async () => {
    answers['activity'] = [
      entry('2026-12-29 10:00:00', 'blocked'),
      entry('2026-12-29 09:00:00'),
      entry('2026-12-28 08:00:00'),
    ];
    await start({}, 'Activity');

    await vi.waitFor(() => {
      fixture.detectChanges();
      expect([...host.querySelectorAll('h2')].map((h) => h.textContent)).toEqual([
        '29 December 2026',
        '28 December 2026',
      ]);
    });
    expect(find('.chip.bad').textContent).toBe('Refused');
  });

  it('saves what you type about yourself, one fact per line', async () => {
    await start();
    type('#about', ' I fly from Dublin \n\nI like window seats');
    find('[aria-label="Save facts"]').click();

    await saved({ preferences: ['I fly from Dublin', 'I like window seats'] });
  });

  it('enables Save only while something has changed', async () => {
    await start();
    expect(saveName().disabled).toBe(true);
    type('#nickname', 'Ada');
    expect(saveName().disabled).toBe(false);
    type('#nickname', 'Nova ');
    expect(saveName().disabled).toBe(true);
  });

  it('starts a new page at the top and keeps unsaved text', async () => {
    await start();
    type('#nickname', 'Ada');
    find('main').scrollTop = 200;
    await go('Permissions');
    expect(find('main').scrollTop).toBe(0);
    await go('General');

    expect(find<HTMLInputElement>('#nickname').value).toBe('Ada');
  });

  it.each([
    { from: 'Nova', wake: false, to: 'Ada', expected: false },
    { from: 'Nova', wake: true, to: 'Ada', expected: true },
    { from: '', wake: false, to: 'Ada', expected: true },
    { from: 'Nova', wake: true, to: '', expected: false },
  ])('renaming "$from" to "$to" with listening $wake gives $expected', async (test) => {
    await start({ nickname: test.from, wake: test.wake });
    type('#nickname', test.to);
    saveName().click();

    await saved({ nickname: test.to, wake: test.expected });
    await vi.waitFor(() => {
      fixture.detectChanges();
      expect(saveName().disabled).toBe(true);
    });
  });

  it('shows what Claude has used', async () => {
    const spent = { requests: 3, input: 4000, output: 200, cost: 0.05 };
    answers['usage'] = { today: spent, month: spent };
    await start();
    expect(host.textContent).toContain('3 requests, 4,200 tokens, about $0.05');
  });

  it.each([
    { page: 'General', selector: '#read_aloud', on: false },
    { page: 'General', selector: '#claude', on: false },
    { page: 'Permissions', selector: '.tiles input', on: true },
  ])('puts a $page switch back and explains when saving fails', async (test) => {
    answers['save'] = new Error('Disk full');
    await start({}, test.page);
    const box = find<HTMLInputElement>(test.selector);
    expect(box.checked).toBe(test.on);
    box.click();

    await vi.waitFor(() => {
      fixture.detectChanges();
      expect(box.checked).toBe(test.on);
      expect(box.closest('li')?.querySelector('.error')?.textContent).toBe('Disk full');
    });
    expect(find('[role="status"]').textContent).toBe('Disk full');
  });

  it('keeps the typed name and marks the field when saving it fails', async () => {
    answers['save'] = new Error('Disk full');
    await start();
    type('#nickname', 'Ada');
    saveName().click();

    await vi.waitFor(() => {
      fixture.detectChanges();
      expect(find('#nickname').getAttribute('aria-invalid')).toBe('true');
    });
    expect(find<HTMLInputElement>('#nickname').value).toBe('Ada');
    expect(find('#nickname-error').textContent).toBe('Disk full');
    expect(saveName().disabled).toBe(false);
  });

  it.each([
    { wake: false, disabled: true },
    { wake: true, disabled: false },
  ])('without a microphone, listening $wake can only be turned off', async (test) => {
    answers['health'] = { ...HEALTH, microphone: false };
    await start({ wake: test.wake });

    await vi.waitFor(() => {
      fixture.detectChanges();
      expect(find<HTMLInputElement>('#wake').disabled).toBe(test.disabled);
      expect(find('[role="status"]').textContent).toBe('No microphone found');
    });
  });

  it('switches to the chosen microphone', async () => {
    answers['microphones'] = ['Headset', 'Webcam'];
    await start();
    const select = find<HTMLSelectElement>('#microphone');
    select.value = 'Webcam';
    select.dispatchEvent(new Event('change'));

    await vi.waitFor(() => expect(call).toHaveBeenCalledWith('use_microphone', { name: 'Webcam' }));
  });

  it('offers a newer version and installs it only when asked', async () => {
    answers['check_update'] = '9.9.9';
    await start();
    const button = (label: string) =>
      [...host.querySelectorAll('button')].find((b) => b.textContent.trim() === label);
    button('Check for updates')?.click();

    await vi.waitFor(() => {
      fixture.detectChanges();
      expect(button('Update and restart')).toBeDefined();
    });
    expect(call).not.toHaveBeenCalledWith('install_update');
    button('Update and restart')?.click();
    await vi.waitFor(() => expect(call).toHaveBeenCalledWith('install_update'));
  });
});
