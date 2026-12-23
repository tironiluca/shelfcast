export interface PriceParts {
  whole: string;
  separator: string;
  cents: string;
}

const formatters = new Map<string, Intl.NumberFormat>();

function formatter(locale: string): Intl.NumberFormat {
  let found = formatters.get(locale);
  if (!found) {
    // `always` because Italian drops the separator below 10.000, and a tag should not.
    found = new Intl.NumberFormat(locale, { style: 'currency', currency: 'EUR', useGrouping: 'always' });
    formatters.set(locale, found);
  }
  return found;
}

export function formatPrice(cents: number, locale: string): string {
  return formatter(locale).format(cents / 100);
}

/** The price in pieces, for tags that print the cents smaller. */
export function priceParts(cents: number, locale: string): PriceParts {
  const parts = formatter(locale).formatToParts(cents / 100);
  const pick = (...types: string[]) =>
    parts
      .filter((part) => types.includes(part.type))
      .map((part) => part.value)
      .join('');
  return { whole: pick('integer', 'group'), separator: pick('decimal'), cents: pick('fraction') };
}
