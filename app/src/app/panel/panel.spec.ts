import { TestBed } from '@angular/core/testing';
import { describe, expect, it, vi } from 'vitest';

import { BRIDGE, Bridge, Logged } from '../bridge';
import { Panel } from './panel';

const entry = (at: string): Logged => ({
  at,
  heard: 'open firefox',
  action: 'Open Firefox',
  tier: 'read',
  result: 'Done',
  left_pc: false,
});

describe('Panel', () => {
  it('groups activity by day, newest first', async () => {
    const entries = [
      entry('2026-12-29 10:00:00'),
      entry('2026-12-29 09:00:00'),
      entry('2026-12-28 08:00:00'),
    ];
    const bridge = {
      call: (command: string) =>
        Promise.resolve(command === 'activity' ? entries : { config: null }),
      on: () => Promise.resolve(() => undefined),
    } as unknown as Bridge;
    TestBed.configureTestingModule({ providers: [{ provide: BRIDGE, useValue: bridge }] });
    const fixture = TestBed.createComponent(Panel);
    const host = fixture.nativeElement as HTMLElement;
    fixture.detectChanges();
    const activity = [...host.querySelectorAll('nav button')].find(
      (b) => b.textContent.trim() === 'Activity',
    );
    (activity as HTMLButtonElement).click();

    await vi.waitFor(() => {
      fixture.detectChanges();
      expect([...host.querySelectorAll('h2')].map((h) => h.textContent)).toEqual([
        '2026-12-29',
        '2026-12-28',
      ]);
    });
    fixture.destroy();
  });

  it('saves what you type about yourself, one fact per line', async () => {
    const config = { permissions: { apps: [], domains: [] }, preferences: [] };
    const call = vi.fn((command: string) =>
      Promise.resolve(command === 'initial' ? { config } : null),
    );
    const bridge = { call, on: () => Promise.resolve(() => undefined) } as unknown as Bridge;
    TestBed.configureTestingModule({ providers: [{ provide: BRIDGE, useValue: bridge }] });
    const fixture = TestBed.createComponent(Panel);
    const host = fixture.nativeElement as HTMLElement;
    await vi.waitFor(() => expect(call).toHaveBeenCalledWith('initial'));
    const settings = [...host.querySelectorAll('nav button')].find(
      (b) => b.textContent.trim() === 'Settings',
    );
    (settings as HTMLButtonElement).click();
    fixture.detectChanges();
    const about = host.querySelector('textarea') as HTMLTextAreaElement;
    about.value = ' I fly from Dublin \n\nI like window seats';
    (about.closest('ul')?.querySelector('button') as HTMLButtonElement).click();

    await vi.waitFor(() =>
      expect(call).toHaveBeenCalledWith(
        'save',
        expect.objectContaining({
          change: expect.objectContaining({
            preferences: ['I fly from Dublin', 'I like window seats'],
          }) as unknown,
        }),
      ),
    );
    fixture.destroy();
  });
});
