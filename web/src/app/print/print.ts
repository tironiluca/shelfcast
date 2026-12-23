import { HttpClient, httpResource } from '@angular/common/http';
import { ChangeDetectionStrategy, Component, computed, inject, linkedSignal, signal } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { firstValueFrom } from 'rxjs';
import { I18n } from '../core/i18n';
import { Page, ShelfItem } from '../core/models';
import { formatPrice } from '../core/price';
import { errorText, Session } from '../core/session';
import { Tag } from '../tag/tag';

/** How an A4 sheet is cut. */
const SIZES = {
  small: { label: '70 × 37 mm', perSheet: 24, details: 0 },
  medium: { label: '105 × 74 mm', perSheet: 8, details: 3 },
  large: { label: 'A5', perSheet: 2, details: 4 },
};
type Size = keyof typeof SIZES;

@Component({
  selector: 'app-print',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [FormsModule, Tag],
  templateUrl: './print.html',
  styleUrl: './print.scss',
})
export class Print {
  protected readonly i18n = inject(I18n);
  protected readonly session = inject(Session);
  private readonly http = inject(HttpClient);

  protected readonly queue = httpResource<Page<ShelfItem>>(() => ({
    url: '/api/products',
    params: { store: this.session.storeId()!, queued: true, limit: 1000 },
  }));
  private readonly items = computed(() => (this.queue.hasValue() ? this.queue.value().items : []));
  protected readonly skipped = linkedSignal<ShelfItem[], ReadonlySet<string>>({
    source: this.items,
    computation: () => new Set(),
  });
  protected readonly selected = computed(() => this.items().filter((item) => !this.skipped().has(item.ean)));

  protected readonly sizes = Object.entries(SIZES).map(([key, size]) => ({
    key: key as Size,
    label: size.label,
  }));
  protected readonly size = signal<Size>('medium');
  protected readonly details = computed(() => SIZES[this.size()].details);
  protected readonly sheets = computed(() => {
    const items = this.selected();
    const { perSheet } = SIZES[this.size()];
    return Array.from({ length: Math.ceil(items.length / perSheet) }, (_, i) =>
      items.slice(i * perSheet, (i + 1) * perSheet),
    );
  });

  /** What went to the printer, until the user says how it came out. */
  protected readonly printed = signal<ShelfItem[]>([]);
  protected readonly result = signal('');
  protected readonly error = signal('');

  protected toggle(ean: string): void {
    this.skipped.update((skipped) => {
      const next = new Set(skipped);
      if (!next.delete(ean)) next.add(ean);
      return next;
    });
  }

  protected print(): void {
    this.result.set('');
    window.print();
    this.printed.set(this.selected());
  }

  protected async clear(): Promise<void> {
    this.error.set('');
    const tags = this.printed().map(({ ean, price_cents }) => ({ ean, price_cents }));
    try {
      const { done, changed } = await firstValueFrom(
        this.http.post<{ done: number; changed: number }>('/api/print-queue/done', {
          store: this.session.storeId(),
          tags,
        }),
      );
      const messages = [this.i18n.t('tagsDone', { n: done })];
      if (changed) messages.push(this.i18n.t('tagsChanged', { n: changed }));
      this.result.set(messages.join(' '));
      this.printed.set([]);
      this.queue.reload();
    } catch (error) {
      this.error.set(errorText(error, this.i18n.t('offline')));
    }
  }

  protected price(cents: number): string {
    return formatPrice(cents, this.i18n.locale());
  }
}
