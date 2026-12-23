import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('next/navigation', () => ({ useRouter: () => ({ push: vi.fn() }), usePathname: () => '/' }));
// The chunk fails to load (offline, stale deploy): importing the module rejects.
vi.mock('@/components/chrome/Palette', () => {
  throw new Error('chunk load failed');
});

import { PaletteProvider } from '@/components/chrome/PaletteProvider';

afterEach(() => vi.restoreAllMocks());

describe('palette load failure', () => {
  it('releases the page and tells the visitor instead of leaving it inert', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    render(
      <PaletteProvider>
        <p>page</p>
      </PaletteProvider>,
    );
    fireEvent.keyDown(document.body, { key: 'P', ctrlKey: true, shiftKey: true });
    expect(await screen.findByRole('alert')).toHaveTextContent('Search could not load');
    expect(document.getElementById('site-root')).not.toHaveAttribute('inert');
    expect(document.documentElement).not.toHaveAttribute('data-palette-open');
    fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }));
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  });
});
