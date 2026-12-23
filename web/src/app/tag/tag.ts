import { NgTemplateOutlet } from '@angular/common';
import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';
import { eanPath } from '../core/ean';
import { textIn } from '../core/i18n';
import { ShelfItem } from '../core/models';
import { formatPrice, priceParts } from '../core/price';

/**
 * A shelf tag: the same on paper and on screen. It fills its box and sizes itself on it, so the
 * parent only decides how big it is.
 */
@Component({
  selector: 'app-tag',
  imports: [NgTemplateOutlet],
  changeDetection: ChangeDetectionStrategy.OnPush,
  templateUrl: './tag.html',
  styleUrl: './tag.scss',
  host: { '[class.discount]': 'discount()', '[class.paper]': 'barcode()' },
})
export class Tag {
  readonly item = input.required<ShelfItem>();
  readonly locale = input.required<string>();
  /** Paper tags carry the barcode. */
  readonly barcode = input(false);
  /** How many details fit. */
  readonly details = input(3);

  /** A sale that cannot prove its discount is shown as a normal price. */
  protected readonly discount = computed(() => {
    const sale = this.item().sale;
    return sale?.status === 'valid' && sale.prior_cents !== null
      ? { ...sale, prior_cents: sale.prior_cents }
      : null;
  });
  protected readonly price = computed(() => priceParts(this.item().price_cents, this.locale()));
  protected readonly prior = computed(() => {
    const discount = this.discount();
    if (!discount) return null;
    const days = discount.prior_days ?? 30;
    return {
      price: formatPrice(discount.prior_cents, this.locale()),
      label:
        days >= 30
          ? textIn(this.locale(), 'lowest')
          : textIn(this.locale(), 'lowestDays', { n: Math.max(days, 1) }),
    };
  });
  protected readonly facts = computed(() => Object.entries(this.item().attributes).slice(0, this.details()));
  protected readonly energyLabel = computed(() => textIn(this.locale(), 'energyClass'));
  protected readonly bars = computed(() => (this.barcode() ? eanPath(this.item().ean) : null));
}
