import { httpResource } from '@angular/common/http';
import {
  ChangeDetectionStrategy,
  Component,
  computed,
  debounced,
  inject,
  linkedSignal,
  signal,
} from '@angular/core';
import { FormsModule } from '@angular/forms';
import { I18n } from '../core/i18n';
import { Category, Page, ShelfItem } from '../core/models';
import { formatPrice } from '../core/price';
import { Session } from '../core/session';
import { ProductEditor } from './product-editor';

const PAGE = 50;

@Component({
  selector: 'app-products',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [FormsModule, ProductEditor],
  templateUrl: './products.html',
  styleUrl: './products.scss',
})
export class Products {
  protected readonly i18n = inject(I18n);
  protected readonly session = inject(Session);

  protected readonly search = signal('');
  private readonly settledSearch = debounced(this.search, 250);
  protected readonly category = signal('');
  protected readonly onSale = signal(false);
  private readonly filter = computed(() => ({
    store: this.session.storeId()!,
    q: this.settledSearch.value() ?? '',
    category: this.category(),
    on_sale: this.onSale(),
  }));
  /** Back to the first page whenever the filter changes. */
  protected readonly offset = linkedSignal({ source: this.filter, computation: () => 0 });

  protected readonly products = httpResource<Page<ShelfItem>>(() => ({
    url: '/api/products',
    params: { ...this.filter(), limit: PAGE, offset: this.offset() },
  }));
  /** The previous page stays visible while the next one loads. */
  protected readonly page = linkedSignal<Page<ShelfItem> | undefined, Page<ShelfItem> | undefined>({
    source: () => (this.products.hasValue() ? this.products.value() : undefined),
    computation: (page, previous) => page ?? previous?.value,
  });
  protected readonly categories = httpResource<Category[]>(
    () => ({ url: '/api/categories', params: { store: this.session.storeId()! } }),
    { defaultValue: [] },
  );
  protected readonly filtered = computed(() => !!(this.search() || this.category() || this.onSale()));

  /** The product in the editor: `null` is a new one, `undefined` is none. */
  protected readonly editing = signal<ShelfItem | null | undefined>(undefined);

  protected readonly size = PAGE;

  protected price(cents: number): string {
    return formatPrice(cents, this.i18n.locale());
  }

  protected closed(changed: boolean): void {
    this.editing.set(undefined);
    if (changed) {
      this.products.reload();
      this.categories.reload();
    }
  }
}
