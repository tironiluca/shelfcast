/** Splits a screen into cells as close as possible to the shape of a tag. */
export function gridFor(count: number, width: number, height: number): { columns: number; rows: number } {
  const IDEAL = 1.5;
  let best = { columns: 1, rows: count };
  let bestScore = Infinity;
  for (let columns = 1; columns <= count; columns++) {
    const rows = Math.ceil(count / columns);
    const shape = width / columns / (height / rows);
    const wasted = (columns * rows - count) / count;
    const score = Math.abs(Math.log(shape / IDEAL)) + wasted;
    if (score < bestScore) {
      best = { columns, rows };
      bestScore = score;
    }
  }
  return best;
}
