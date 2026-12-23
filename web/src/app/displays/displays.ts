import { HttpClient, httpResource } from '@angular/common/http';
import { ChangeDetectionStrategy, Component, DestroyRef, inject, signal } from '@angular/core';
import { firstValueFrom } from 'rxjs';
import { I18n } from '../core/i18n';
import { DisplayStatus } from '../core/models';
import { errorText, Session } from '../core/session';
import { DisplayEditor } from './display-editor';

@Component({
  selector: 'app-displays',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [DisplayEditor],
  templateUrl: './displays.html',
  styleUrl: './displays.scss',
})
export class Displays {
  protected readonly i18n = inject(I18n);
  protected readonly session = inject(Session);
  private readonly http = inject(HttpClient);

  protected readonly displays = httpResource<DisplayStatus[]>(() => ({
    url: '/api/displays',
    params: { store: this.session.storeId()! },
  }));
  /** `null` is a new one, `undefined` is none. */
  protected readonly editing = signal<DisplayStatus | null | undefined>(undefined);
  protected readonly copied = signal('');
  protected readonly error = signal('');

  constructor() {
    // Whether a screen is connected changes by itself.
    const timer = setInterval(() => this.displays.reload(), 5000);
    inject(DestroyRef).onDestroy(() => clearInterval(timer));
  }

  protected content(display: DisplayStatus): string {
    if (display.picked.length) return this.i18n.t('pickedCount', { n: display.picked.length });
    const what = display.category || this.i18n.t('everything');
    return display.only_on_sale ? `${what}, ${this.i18n.t('onSale')}` : what;
  }

  protected link(display: DisplayStatus): string {
    return `${location.origin}/d/${display.id}`;
  }

  protected async copy(display: DisplayStatus): Promise<void> {
    try {
      await navigator.clipboard.writeText(this.link(display));
      this.copied.set(display.id);
    } catch {
      // Without https the browser has no clipboard: let the user copy it.
      prompt(this.i18n.t('copyLink'), this.link(display));
    }
  }

  protected async remove(display: DisplayStatus): Promise<void> {
    if (!confirm(this.i18n.t('deleteDisplay'))) return;
    this.error.set('');
    try {
      await firstValueFrom(this.http.delete(`/api/displays/${display.id}`));
      this.displays.reload();
    } catch (error) {
      this.error.set(errorText(error, this.i18n.t('offline')));
    }
  }

  protected closed(changed: boolean): void {
    this.editing.set(undefined);
    if (changed) this.displays.reload();
  }
}
