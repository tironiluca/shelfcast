/** Draws EAN-13 and EAN-8 barcodes, so a tag can be scanned at the till. */

const L = [
  '0001101',
  '0011001',
  '0010011',
  '0111101',
  '0100011',
  '0110001',
  '0101111',
  '0111011',
  '0110111',
  '0001011',
];
const R = L.map((code) => [...code].map((bit) => (bit === '0' ? '1' : '0')).join(''));
const G = R.map((code) => [...code].reverse().join(''));
/** Which digits of the left half use G instead of L: this is how the first digit is written. */
const PARITY = [
  'LLLLLL',
  'LLGLGG',
  'LLGGLG',
  'LLGGGL',
  'LGLLGG',
  'LGGLLG',
  'LGGGLL',
  'LGLGLG',
  'LGLGGL',
  'LGGLGL',
];

/** The bars as a string of modules, 1 = black; `null` for a code that is not EAN-13 or EAN-8. */
export function eanModules(ean: string): string | null {
  if (!/^(\d{8}|\d{13})$/.test(ean)) return null;
  const digits = [...ean].map(Number);
  const half = ean.length === 13 ? 6 : 4;
  const left = ean.length === 13 ? digits.slice(1, 7) : digits.slice(0, 4);
  const parity = ean.length === 13 ? PARITY[digits[0]] : 'LLLL';
  return [
    '101',
    ...left.map((digit, i) => (parity[i] === 'L' ? L : G)[digit]),
    '01010',
    ...digits.slice(-half).map((digit) => R[digit]),
    '101',
  ].join('');
}

/** The same bars as an SVG path, one unit per module and one unit high. */
export function eanPath(ean: string): { path: string; width: number } | null {
  const modules = eanModules(ean);
  if (!modules) return null;
  const path = [...modules.matchAll(/1+/g)]
    .map((run) => `M${run.index} 0h${run[0].length}v1h-${run[0].length}z`)
    .join('');
  return { path, width: modules.length };
}
