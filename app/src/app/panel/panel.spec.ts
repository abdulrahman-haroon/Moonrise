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
});
