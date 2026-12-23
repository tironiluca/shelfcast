import { gridFor } from './layout';

describe('gridFor', () => {
  it('follows the shape of the screen', () => {
    expect(gridFor(1, 1920, 1080)).toEqual({ columns: 1, rows: 1 });
    expect(gridFor(4, 1920, 1080)).toEqual({ columns: 2, rows: 2 });
    expect(gridFor(6, 1920, 1080)).toEqual({ columns: 3, rows: 2 });
    expect(gridFor(6, 1080, 1920)).toEqual({ columns: 2, rows: 3 });
    expect(gridFor(3, 1080, 1920)).toEqual({ columns: 1, rows: 3 });
  });
});
