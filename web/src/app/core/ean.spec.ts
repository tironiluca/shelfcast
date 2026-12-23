import { eanModules, eanPath } from './ean';

describe('eanModules', () => {
  it('draws EAN-13 as the standard does', () => {
    // The worked example of the GS1 specification for 5901234123457.
    expect(eanModules('5901234123457')).toBe(
      '101' +
        '0001011' +
        '0100111' +
        '0110011' +
        '0010011' +
        '0111101' +
        '0011101' +
        '01010' +
        '1100110' +
        '1101100' +
        '1000010' +
        '1011100' +
        '1001110' +
        '1000100' +
        '101',
    );
  });

  it('draws EAN-8 with 67 modules', () => {
    expect(eanModules('96385074')).toHaveLength(67);
  });

  it('refuses what it cannot draw', () => {
    expect(eanModules('10614141000415')).toBeNull();
    expect(eanPath('')).toBeNull();
  });
});
