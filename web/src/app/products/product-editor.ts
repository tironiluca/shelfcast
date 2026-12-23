import { HttpClient, httpResource } from '@angular/common/http';
import {
  afterNextRender,
  ChangeDetectionStrategy,
  Component,
  computed,
  ElementRef,
  inject,
  input,
  linkedSignal,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { applyEach, form, FormField, min, required, validate } from '@angular/forms/signals';
import { firstValueFrom } from 'rxjs';
import { I18n } from '../core/i18n';
import { PricePeriod, ShelfItem } from '../core/models';
import { formatPrice } from '../core/price';
import { errorText, Session } from '../core/session';
import { Tag } from '../tag/tag';

interface Draft {
  ean: string;
  brand: string;
  model: string;
  description: string;
  category: string;
  energyClass: string;
  listPrice: number | null;
  salePrice: number | null;
  attributes: { name: string; value: string }[];
}

const euros = (cents: number) => cents / 100;
const cents = (euros: number) => Math.round(euros * 100);

@Component({
  selector: 'app-product-editor',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [FormField, Tag],
  templateUrl: './product-editor.html',
  styleUrl: './product-editor.scss',
})
export class ProductEditor {
  protected readonly i18n = inject(I18n);
  protected readonly session = inject(Session);
  private readonly http = inject(HttpClient);

  readonly item = input.required<ShelfItem | null>();
  /** Emits whether something was saved. */
  readonly closed = output<boolean>();

  private readonly dialog = viewChild.required<ElementRef<HTMLDialogElement>>('dialog');
  private changed = false;

  private readonly draft = linkedSignal<Draft>(() => {
    const item = this.item();
    return {
      ean: item?.ean ?? '',
      brand: item?.brand ?? '',
      model: item?.model ?? '',
      description: item?.description ?? '',
      category: item?.category ?? '',
      energyClass: item?.energy_class ?? '',
      listPrice: item ? euros(item.list_cents) : null,
      salePrice: item?.sale ? euros(item.price_cents) : null,
      attributes: Object.entries(item?.attributes ?? {}).map(([name, value]) => ({ name, value })),
    };
  });
  protected readonly form = form(this.draft, (path) => {
    required(path.ean);
    required(path.listPrice);
    min(path.listPrice, 0.01);
    min(path.salePrice, 0.01);
    validate(path.salePrice, ({ value, valueOf }) => {
      const sale = value();
      return sale !== null && sale >= (valueOf(path.listPrice) ?? 0) ? { kind: 'notLower' } : null;
    });
    applyEach(path.attributes, (attribute) => required(attribute.name));
  });

  protected readonly history = httpResource<PricePeriod[]>(() => {
    const item = this.item();
    return item
      ? { url: `/api/products/${item.ean}/history`, params: { store: this.session.storeId()! } }
      : undefined;
  });
  protected readonly locale = computed(() => this.session.store()!.locale);
  protected readonly busy = signal(false);
  protected readonly error = signal('');
  protected readonly queued = signal(false);

  constructor() {
    afterNextRender(() => this.dialog().nativeElement.showModal());
  }

  protected addAttribute(): void {
    this.draft.update((draft) => ({ ...draft, attributes: [...draft.attributes, { name: '', value: '' }] }));
  }

  protected removeAttribute(index: number): void {
    this.draft.update((draft) => ({ ...draft, attributes: draft.attributes.filter((_, i) => i !== index) }));
  }

  protected async save(event: Event): Promise<void> {
    event.preventDefault();
    if (this.form().invalid()) return;
    const draft = this.draft();
    await this.run(async () => {
      await firstValueFrom(
        this.http.put(`/api/products/${encodeURIComponent(draft.ean.trim())}`, {
          // The price is of this store; the texts are shared by all of them.
          store: this.session.store()!.code,
          category: draft.category,
          brand: draft.brand,
          model: draft.model,
          description: draft.description,
          energy_class: draft.energyClass,
          attributes: Object.fromEntries(draft.attributes.map(({ name, value }) => [name.trim(), value])),
          list_cents: cents(draft.listPrice!),
          sale_cents: draft.salePrice === null ? null : cents(draft.salePrice),
        }),
      );
      this.changed = true;
      this.dialog().nativeElement.close();
    });
  }

  protected async queueTag(): Promise<void> {
    await this.run(async () => {
      const body = { store: this.session.storeId(), eans: [this.item()!.ean] };
      await firstValueFrom(this.http.post('/api/print-queue', body));
      this.changed = true;
      this.queued.set(true);
    });
  }

  private async run(action: () => Promise<void>): Promise<void> {
    this.busy.set(true);
    this.error.set('');
    try {
      await action();
    } catch (error) {
      this.error.set(errorText(error, this.i18n.t('offline')));
    } finally {
      this.busy.set(false);
    }
  }

  protected onClose(): void {
    this.closed.emit(this.changed);
  }

  protected price(value: number): string {
    return formatPrice(value, this.i18n.locale());
  }

  protected date(value: string): string {
    return new Date(value).toLocaleDateString(this.i18n.locale(), { dateStyle: 'medium' });
  }
}
