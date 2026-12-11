/** Small fuzzy matcher: all query characters must appear in order. Higher is better. */
export function score(query: string, text: string): number {
  const q = query.toLowerCase().trim();
  if (!q) return 1;
  const t = text.toLowerCase();
  if (t === q) return 2000;
  const idx = t.indexOf(q);
  if (idx === 0) return 1000 - t.length;
  if (idx > 0) return (/\W/.test(t[idx - 1]) ? 800 : 600) - idx - t.length / 10;
  let ti = 0;
  let s = 0;
  let streak = 0;
  for (const c of q) {
    if (c === " ") continue;
    // Each character must continue the previous match or start a word,
    // so "sysmon" finds "System Monitor" but "lock" skips "LibreOffice Calc".
    let found = t.indexOf(c, ti);
    while (found >= 0 && !(found === ti && ti > 0) && !(found === 0 || /[\W_]/.test(t[found - 1]))) {
      found = t.indexOf(c, found + 1);
    }
    if (found < 0) return 0;
    streak = found === ti ? streak + 1 : 0;
    s += 10 + streak * 5 - Math.min(found - ti, 10);
    if (found === 0 || /\W/.test(t[found - 1])) s += 15;
    ti = found + 1;
  }
  return Math.max(1, s);
}

export function rank<T>(items: T[], query: string, text: (t: T) => string, limit = 50): T[] {
  if (!query.trim()) return items.slice(0, limit);
  return items
    .map((it) => ({ it, s: score(query, text(it)) }))
    .filter((x) => x.s > 0)
    .sort((a, b) => b.s - a.s)
    .slice(0, limit)
    .map((x) => x.it);
}
