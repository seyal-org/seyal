import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const push = vi.fn();
vi.mock('next/navigation', () => ({ useRouter: () => ({ push }), usePathname: () => '/' }));

import { PaletteButton } from '@/components/chrome/PaletteButton';
import { PaletteProvider } from '@/components/chrome/PaletteProvider';
import { PAGES } from '@site/nav.ts';

function setup() {
  render(
    <PaletteProvider>
      <button type="button">before</button>
      <input aria-label="field" />
      <PaletteButton />
    </PaletteProvider>,
  );
}

const dialog = () => screen.findByRole('dialog', { name: 'Jump to anything' });

beforeEach(() => push.mockClear());

describe('palette', () => {
  it('is not loaded or rendered until opened', () => {
    setup();
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it.each([
    ['Ctrl+Shift+P', { key: 'P', ctrlKey: true, shiftKey: true }],
    ['Cmd+Shift+P', { key: 'P', metaKey: true, shiftKey: true }],
    ['slash', { key: '/' }],
  ])('opens with %s and focuses the combobox', async (_n, init) => {
    setup();
    fireEvent.keyDown(document.body, init);
    await dialog();
    // Focus moves in an effect after the lazy dialog mounts: wait for it instead of reading it at once (flaky under load).
    await waitFor(() => expect(screen.getByRole('combobox')).toHaveFocus());
  });

  it('does not steal the slash key while typing in a field', async () => {
    setup();
    const field = screen.getByLabelText('field');
    field.focus();
    fireEvent.keyDown(field, { key: '/' });
    expect(screen.queryByRole('dialog')).toBeNull();
    fireEvent.keyDown(field, { key: 'P', ctrlKey: true, shiftKey: true });
    await dialog();
  });

  it('follows the combobox pattern and lists featured pages first', async () => {
    setup();
    fireEvent.keyDown(document.body, { key: 'P', ctrlKey: true, shiftKey: true });
    const combo = await screen.findByRole('combobox');
    const options = within(screen.getByRole('listbox')).getAllByRole('option');
    expect(options).toHaveLength(PAGES.filter((p) => p.featured).length);
    expect(combo).toHaveAttribute('aria-expanded', 'true');
    expect(combo).toHaveAttribute('aria-controls', screen.getByRole('listbox').id);
    expect(combo).toHaveAttribute('aria-activedescendant', options[0]?.id);
    expect(options[0]).toHaveAttribute('aria-selected', 'true');
  });

  it('moves with arrows (clamped), filters, and opens the chosen page with Enter', async () => {
    const user = userEvent.setup();
    setup();
    fireEvent.keyDown(document.body, { key: 'P', ctrlKey: true, shiftKey: true });
    const combo = await screen.findByRole('combobox');
    await user.keyboard('{ArrowDown}');
    const options = screen.getAllByRole('option');
    expect(options[1]).toHaveAttribute('aria-selected', 'true');
    expect(combo).toHaveAttribute('aria-activedescendant', options[1]?.id);
    await user.keyboard('{ArrowUp}{ArrowUp}');
    expect(screen.getAllByRole('option')[0]).toHaveAttribute('aria-selected', 'true');
    await user.clear(combo);
    await user.type(combo, 'chang');
    await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(1));
    await user.keyboard('{Enter}');
    expect(push).toHaveBeenCalledWith('/changelog/');
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  });

  it('shows an empty state without an empty listbox', async () => {
    const user = userEvent.setup();
    setup();
    fireEvent.keyDown(document.body, { key: 'P', ctrlKey: true, shiftKey: true });
    const combo = await screen.findByRole('combobox');
    await user.type(combo, 'zzzzqq');
    await waitFor(() => expect(screen.queryByRole('listbox')).toBeNull());
    expect(screen.getByText('Nothing matches.')).toBeInTheDocument();
    expect(combo).toHaveAttribute('aria-expanded', 'false');
    await user.keyboard('{Enter}');
    expect(push).not.toHaveBeenCalled();
  });

  it('closes with Escape and returns focus to the opener', async () => {
    const user = userEvent.setup();
    setup();
    const pill = screen.getByRole('button', { name: /^Search$/ });
    pill.focus();
    await user.keyboard('{Enter}');
    await dialog();
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(pill).toHaveFocus();
  });

  it('toggles closed with the shortcut and closes on an outside press', async () => {
    setup();
    fireEvent.keyDown(document.body, { key: 'P', ctrlKey: true, shiftKey: true });
    await dialog();
    fireEvent.keyDown(document.body, { key: 'P', ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    fireEvent.keyDown(document.body, { key: '/' });
    await dialog();
    fireEvent.mouseDown(document.body);
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  });

  it('traps Tab and Shift+Tab inside the dialog and makes the page inert', async () => {
    const user = userEvent.setup();
    setup();
    fireEvent.keyDown(document.body, { key: '/' });
    await dialog();
    const root = document.getElementById('site-root');
    expect(root).toHaveAttribute('inert');
    const input = screen.getByRole('combobox');
    const close = screen.getByRole('button', { name: 'Close search' });
    await user.tab();
    expect(close).toHaveFocus();
    await user.tab();
    expect(input).toHaveFocus();
    await user.tab({ shift: true });
    expect(close).toHaveFocus();
    await user.keyboard('{Escape}');
    await waitFor(() => expect(root).not.toHaveAttribute('inert'));
  });

  it('navigates on option click', async () => {
    const user = userEvent.setup();
    setup();
    fireEvent.keyDown(document.body, { key: '/' });
    await dialog();
    await user.click(screen.getByRole('option', { name: /Security/ }));
    expect(push).toHaveBeenCalledWith('/security/');
  });

  it('ignores Ctrl+K and slash in textareas and contenteditable', async () => {
    setup();
    fireEvent.keyDown(document.body, { key: 'k', ctrlKey: true });
    const area = document.createElement('textarea');
    const editable = document.createElement('div');
    editable.contentEditable = 'true';
    // jsdom does not implement isContentEditable; model what browsers report.
    Object.defineProperty(editable, 'isContentEditable', { value: true });
    document.body.append(area, editable);
    fireEvent.keyDown(area, { key: '/' });
    fireEvent.keyDown(editable, { key: '/' });
    expect(screen.queryByRole('dialog')).toBeNull();
    area.remove();
    editable.remove();
  });

  it('does not act on keys that belong to an input method composition', async () => {
    const user = userEvent.setup();
    setup();
    fireEvent.keyDown(document.body, { key: '/' });
    const combo = await screen.findByRole('combobox');
    await user.type(combo, 'sec');
    await waitFor(() => expect(screen.getAllByRole('option')).toHaveLength(1));
    fireEvent.keyDown(combo, { key: 'Enter', keyCode: 229, isComposing: true });
    expect(push).not.toHaveBeenCalled();
    fireEvent.keyDown(combo, { key: 'Enter' });
    expect(push).toHaveBeenCalledWith('/security/');
  });

  it('locks page scroll while open and restores it on close', async () => {
    setup();
    const html = document.documentElement;
    expect(html).not.toHaveAttribute('data-palette-open');
    fireEvent.keyDown(document.body, { key: '/' });
    await dialog();
    expect(html).toHaveAttribute('data-palette-open');
    fireEvent.keyDown(document.body, { key: 'Escape' });
    await waitFor(() => expect(html).not.toHaveAttribute('data-palette-open'));
  });

  it('marks the page ready once handlers are attached', () => {
    delete document.documentElement.dataset.ready;
    setup();
    expect(document.documentElement).toHaveAttribute('data-ready');
  });

  it('Escape right after opening (chunk may still be loading) leaves the page usable', async () => {
    setup();
    fireEvent.keyDown(document.body, { key: '/' });
    fireEvent.keyDown(document.body, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(document.getElementById('site-root')).not.toHaveAttribute('inert');
  });
});
