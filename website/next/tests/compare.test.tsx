import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { PrefsProvider } from '@/components/chrome/PrefsProvider';
import { CompareSlider } from '@/components/scenes/compare/CompareSlider';
import {
  clamp01,
  easeInOut,
  fractionForKey,
  fromValue,
  percent,
  pressedSide,
  toValue,
  valueText,
} from '@/components/scenes/compare/compare-math';

describe('compare maths', () => {
  it('maps between the 0..1000 range value and the fraction, clamped', () => {
    expect(toValue(0.5)).toBe(500);
    expect(toValue(2)).toBe(1000);
    expect(fromValue(250)).toBe(0.25);
    expect(fromValue(-5)).toBe(0);
    expect(clamp01(-3)).toBe(0);
  });

  it('keys: arrows 5 percent, page keys 20, always clamped, others left to the input', () => {
    expect(fractionForKey('ArrowRight', 0.5)).toBeCloseTo(0.55);
    expect(fractionForKey('ArrowLeft', 0.5)).toBeCloseTo(0.45);
    expect(fractionForKey('ArrowUp', 0.5)).toBeCloseTo(0.55);
    expect(fractionForKey('ArrowDown', 0.5)).toBeCloseTo(0.45);
    expect(fractionForKey('PageUp', 0.5)).toBeCloseTo(0.7);
    expect(fractionForKey('PageDown', 0.1)).toBe(0);
    expect(fractionForKey('ArrowRight', 0.99)).toBe(1);
    expect(fractionForKey('Home', 0.5)).toBeNull();
    expect(fractionForKey('a', 0.5)).toBeNull();
  });

  it('value text, percent, chosen side and easing', () => {
    expect(percent(0.504)).toBe(50);
    expect(valueText(1)).toBe('Before: a plain terminal');
    expect(valueText(0)).toBe('After: Seyal');
    expect(valueText(0.25)).toMatch(/^25 percent plain terminal/);
    expect(pressedSide(1)).toBe('before');
    expect(pressedSide(0)).toBe('after');
    expect(pressedSide(0.5)).toBeNull();
    expect(easeInOut(0)).toBe(0);
    expect(easeInOut(1)).toBe(1);
    expect(easeInOut(0.5)).toBe(0.5);
  });
});

function setup() {
  render(
    <PrefsProvider>
      <CompareSlider before={<p>plain pane</p>} after={<p>app pane</p>} />
    </PrefsProvider>,
  );
  return screen.getByRole('slider') as HTMLInputElement;
}

describe('CompareSlider', () => {
  it('renders both panes as real content and a native range input as the slider', () => {
    const h = setup();
    expect(screen.getByText('plain pane')).toBeInTheDocument();
    expect(screen.getByText('app pane')).toBeInTheDocument();
    expect(h.tagName).toBe('INPUT');
    expect(h.type).toBe('range');
    expect(h.value).toBe('500');
    expect(h).toHaveAccessibleName(/Before and after divider/);
    expect(h).toHaveAttribute('aria-valuetext', '50 percent plain terminal, 50 percent Seyal');
  });

  it('offers Before and After as a labelled radio group with nothing chosen at the middle', () => {
    setup();
    const group = screen.getByRole('group', { name: 'Show the plain terminal or Seyal' });
    expect(group).toBeInTheDocument();
    const radios = screen.getAllByRole('radio');
    expect(radios.map((r) => (r as HTMLInputElement).value)).toEqual(['before', 'after']);
    expect(radios.some((r) => (r as HTMLInputElement).checked)).toBe(false);
  });

  it('arrow and page keys move it by 5 and 20 percent and keep the text, the variable and the radios in step', () => {
    const h = setup();
    const box = h.parentElement!;
    fireEvent.keyDown(h, { key: 'ArrowRight' });
    expect(h.value).toBe('550');
    expect(box.style.getPropertyValue('--f')).toBe('0.5500');
    fireEvent.keyDown(h, { key: 'PageDown' });
    expect(h.value).toBe('350');
    expect(h).toHaveAttribute('aria-valuetext', '35 percent plain terminal, 65 percent Seyal');
    for (let i = 0; i < 20; i++) fireEvent.keyDown(h, { key: 'ArrowRight' });
    expect(h.value).toBe('1000');
    expect(h).toHaveAttribute('aria-valuetext', 'Before: a plain terminal');
    expect((screen.getByRole('radio', { name: 'Before' }) as HTMLInputElement).checked).toBe(true);
  });

  it('a drag (input events) moves the divider and clears the radios', () => {
    const h = setup();
    fireEvent.keyDown(h, { key: 'ArrowRight' });
    fireEvent.input(h, { target: { value: '1000' } });
    expect((screen.getByRole('radio', { name: 'Before' }) as HTMLInputElement).checked).toBe(true);
    fireEvent.input(h, { target: { value: '300' } });
    expect(h.parentElement!.style.getPropertyValue('--f')).toBe('0.3000');
    expect((screen.getByRole('radio', { name: 'Before' }) as HTMLInputElement).checked).toBe(false);
    expect(h).toHaveAttribute('aria-valuetext', '30 percent plain terminal, 70 percent Seyal');
  });

  it('the radios jump to each end when motion is off (instant)', () => {
    document.documentElement.dataset.motion = 'off';
    try {
      const h = setup();
      fireEvent.click(screen.getByRole('radio', { name: 'Before' }));
      expect(h.value).toBe('1000');
      fireEvent.click(screen.getByRole('radio', { name: 'After' }));
      expect(h.value).toBe('0');
    } finally {
      document.documentElement.dataset.motion = 'on';
    }
  });
});
