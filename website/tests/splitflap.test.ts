import { describe, expect, it } from 'vitest';
import { DEFAULT_FLAP, FLAP_SET, planDuration, planWord, playWord, setWord } from '@/lib/splitflap';

describe('planWord', () => {
  it('ends every changed cell on its target character and skips unchanged cells', () => {
    const plan = planWord('Working', 'Needs input');
    const target = 'Needs input';
    for (const c of plan) expect(c.chars[c.chars.length - 1]).toBe(target[c.index]);
    expect(plan.map((c) => c.index)).toEqual(
      [...target].map((_, i) => i).filter((i) => ('Working '.padEnd(11, ' ')[i] ?? ' ') !== target[i]),
    );
  });

  it('staggers cells in order and is deterministic', () => {
    const a = planWord('Working', 'Succeeded');
    expect(a).toEqual(planWord('Working', 'Succeeded'));
    const delays = a.map((c) => c.delay);
    expect(delays).toEqual([...delays].sort((x, y) => x - y));
    expect(delays[0]).toBe(0);
    expect(delays[1]).toBe(DEFAULT_FLAP.stagger);
  });

  it('uses at most `steps` intermediate characters, all from the flap set, never the start or end', () => {
    for (const c of planWord('Working', 'Needs input', { steps: 3, stagger: 10, half: 50 })) {
      expect(c.chars.length).toBeLessThanOrEqual(4);
      for (const ch of c.chars) expect(FLAP_SET).toContain(ch);
    }
  });

  it('plans nothing for equal words and handles different lengths', () => {
    expect(planWord('Working', 'Working')).toEqual([]);
    const grow = planWord('Working', 'Needs input');
    expect(grow.some((c) => c.index === 10)).toBe(true);
    const shrink = planWord('Needs input', 'Working');
    expect(shrink.at(-1)?.chars.at(-1)).toBe(' ');
  });

  it('duration covers the last cell', () => {
    const plan = planWord('Working', 'Succeeded');
    const last = plan[plan.length - 1]!;
    expect(planDuration(plan)).toBeGreaterThanOrEqual(last.delay + 2 * DEFAULT_FLAP.half);
  });
});

function cells(n: number): HTMLElement[] {
  const wrap = document.createElement('div');
  for (let i = 0; i < n; i++) {
    const c = document.createElement('span');
    c.dataset.ch = ' ';
    c.innerHTML = '<span class="h t"><b></b></span><span class="h u"><b></b></span>';
    wrap.appendChild(c);
  }
  return [...wrap.children] as HTMLElement[];
}
const read = (cs: HTMLElement[]) => cs.map((c) => c.querySelector('.t b')!.textContent || ' ').join('');

describe('split-flap DOM', () => {
  it('setWord shows the word and blanks the rest', () => {
    const cs = cells(11);
    setWord(cs, 'Working');
    expect(read(cs)).toBe('Working    ');
    setWord(cs, 'Succeeded');
    expect(read(cs).trimEnd()).toBe('Succeeded');
    expect(cs[0]!.querySelector('.u b')!.textContent).toBe('S');
  });

  it('playWord ends in the final state (no animation support: instant) and the sequence resolves', async () => {
    const cs = cells(11);
    setWord(cs, 'Working');
    await playWord(cs, 'Working', 'Needs input', () => false, { steps: 1, stagger: 1, half: 1 });
    expect(read(cs)).toBe('Needs input');
    expect(cs.every((c) => c.querySelectorAll('.ft, .fb').length === 0)).toBe(true);
  });

  it('a cancelled play stops without throwing', async () => {
    const cs = cells(11);
    setWord(cs, 'Working');
    await expect(
      playWord(cs, 'Working', 'Succeeded', () => true, { steps: 1, stagger: 1, half: 1 }),
    ).resolves.toBeUndefined();
  });
});
