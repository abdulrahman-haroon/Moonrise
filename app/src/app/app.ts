import { ChangeDetectionStrategy, Component } from '@angular/core';

import { Orb } from './orb/orb';
import { Panel } from './panel/panel';

@Component({
  selector: 'app-root',
  imports: [Orb, Panel],
  template: `@if (panel) {
      <app-panel />
    } @else {
      <app-orb />
    }`,
  changeDetection: ChangeDetectionStrategy.OnPush,
})
export class App {
  protected readonly panel = location.hash === '#panel';

  constructor() {
    document.body.classList.add(this.panel ? 'panel' : 'overlay');
  }
}
