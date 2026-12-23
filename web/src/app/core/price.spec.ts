import { formatPrice, priceParts } from './price';

describe('prices', () => {
  it('writes Italian prices with a separator from one thousand', () => {
    expect(formatPrice(129_900, 'it-IT')).toMatch(/^1\.299,00\s€$/);
    expect(formatPrice(129_900, 'en-GB')).toBe('€1,299.00');
  });

  it('splits a price for the tag', () => {
    expect(priceParts(129_905, 'it-IT')).toEqual({ whole: '1.299', separator: ',', cents: '05' });
    expect(priceParts(99, 'it-IT')).toEqual({ whole: '0', separator: ',', cents: '99' });
  });
});
