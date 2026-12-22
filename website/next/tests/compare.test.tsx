import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { PrefsProvider } from '@/components/chrome/PrefsProvider';
import { CompareSlider } from '@/components/scenes/compare/CompareSlider';
import {
  clamp01,
  easeInOut,
  fractionForKey,
  fractionFromPointer,
  percent,
  pressedSide,
  valueText,
} from '@/components/scenes/compare/compare-math';

describe('compare maths', () => {
  it('maps a pointer to a clamped fraction', () => {
    expect(fractionFromPointer(150, 100, 200)).toBe(0.25);
    expect(fractionFromPointer(0, 100, 200)).toBe(0);
    expect(fractionFromPointer(999, 100, 200)).toBe(1);
    expect(fractionFromPointer(5, 0, 0)).toBe(0.5);
    expect(clamp01(-3)).toBe(0);
  });

  it('keys: arrows 5 percent, page keys 20, Home and End jump, others ignored, always clamped', () => {
    expect(fractionForKey('ArrowRight', 0.5)).toBeCloseTo(0.55);
    expect(fractionForKey('ArrowLeft', 0.5)).toBeCloseTo(0.45);
    expect(fractionForKey('ArrowUp', 0.5)).toBeCloseTo(0.55);
    expect(fractionForKey('ArrowDown', 0.5)).toBeCloseTo(0.45);
    expect(fractionForKey('PageUp', 0.5)).toBeCloseTo(0.7);
    expect(fractionForKey('PageDown', 0.1)).toBe(0);
    expect(fractionForKey('ArrowRight', 0.99)).toBe(1);
    expect(fractionForKey('Home', 0.5)).toBe(0);
    expect(fractionForKey('End', 0.5)).toBe(1);
    expect(fractionForKey('a', 0.5)).toBeNull();
  });

  it('value text, percent, pressed side and easing', () => {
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
  return screen.getByRole('slider');
}

describe('CompareSlider', () => {
  it('renders both panes as real content and a labelled slider at 50', () => {
    const h = setup();
    expect(screen.getByText('plain pane')).toBeInTheDocument();
    expect(screen.getByText('app pane')).toBeInTheDocument();
    expect(h).toHaveAttribute('aria-valuenow', '50');
    expect(h).toHaveAttribute('aria-valuemin', '0');
    expect(h).toHaveAttribute('aria-valuemax', '100');
    expect(h).toHaveAccessibleName(/Before and after divider/);
    expect(h).toHaveAttribute('tabindex', '0');
  });

  it('moves with the keyboard and keeps aria-valuenow, the CSS variable and the buttons in step', () => {
    const h = setup();
    const box = h.parentElement!;
    fireEvent.keyDown(h, { key: 'ArrowRight' });
    expect(h).toHaveAttribute('aria-valuenow', '55');
    expect(box.style.getPropertyValue('--f')).toBe('0.5500');
    fireEvent.keyDown(h, { key: 'End' });
    expect(h).toHaveAttribute('aria-valuenow', '100');
    expect(h).toHaveAttribute('aria-valuetext', 'Before: a plain terminal');
    expect(screen.getByRole('button', { name: 'Before' })).toHaveAttribute('aria-pressed', 'true');
    fireEvent.keyDown(h, { key: 'Home' });
    expect(h).toHaveAttribute('aria-valuenow', '0');
    expect(screen.getByRole('button', { name: 'After' })).toHaveAttribute('aria-pressed', 'true');
    fireEvent.keyDown(h, { key: 'PageUp' });
    expect(h).toHaveAttribute('aria-valuenow', '20');
  });

  it('buttons jump when motion is off (instant)', () => {
    document.documentElement.dataset.motion = 'off';
    try {
      const h = setup();
      fireEvent.click(screen.getByRole('button', { name: 'Before' }));
      expect(h).toHaveAttribute('aria-valuenow', '100');
      fireEvent.click(screen.getByRole('button', { name: 'After' }));
      expect(h).toHaveAttribute('aria-valuenow', '0');
    } finally {
      document.documentElement.dataset.motion = 'on';
    }
  });

  it('a mouse press on the picture sets the position; a touch press off the handle does not', () => {
    const h = setup();
    const box = h.parentElement!;
    box.getBoundingClientRect = () => ({
      left: 0,
      width: 400,
      top: 0,
      height: 225,
      right: 400,
      bottom: 225,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });
    box.setPointerCapture = () => undefined;
    fireEvent.pointerDown(box, { clientX: 100, pointerType: 'mouse', button: 0, pointerId: 1 });
    expect(h).toHaveAttribute('aria-valuenow', '25');
    fireEvent.pointerMove(box, { clientX: 300, pointerType: 'mouse', pointerId: 1 });
    expect(h).toHaveAttribute('aria-valuenow', '75');
    fireEvent.pointerUp(box, { pointerId: 1 });
    fireEvent.pointerMove(box, { clientX: 20, pointerType: 'mouse', pointerId: 1 });
    expect(h).toHaveAttribute('aria-valuenow', '75');
    fireEvent.pointerDown(box, { clientX: 20, pointerType: 'touch', pointerId: 2 });
    expect(h).toHaveAttribute('aria-valuenow', '75');
  });
});
