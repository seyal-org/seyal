import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import Home from '@/app/page';
import { Hero } from '@/components/scenes/Hero';
import { PrefsProvider } from '@/components/chrome/PrefsProvider';

function renderHome() {
  return render(
    <PrefsProvider>
      <Home />
    </PrefsProvider>,
  );
}

describe('Home hero (server-rendered content)', () => {
  it('has one h1 with the product line', () => {
    renderHome();
    const h1 = screen.getAllByRole('heading', { level: 1 });
    expect(h1).toHaveLength(1);
    expect(h1[0]).toHaveTextContent('The terminal that keeps your work running.');
  });

  it('keeps unmeasured adjectives out of the copy', () => {
    const { container } = renderHome();
    expect(container.textContent).not.toMatch(/\b(fast|lightweight|blazing)\b/i);
  });

  it('states the release status and offers both buttons', () => {
    renderHome();
    expect(screen.getByText('Stable release for macOS on Apple Silicon.')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Download for Mac' })).toHaveAttribute('href', expect.stringMatching(/^\/download\/?$/));
    expect(screen.getByRole('link', { name: 'See the difference' })).toHaveAttribute('href', '#compare');
    expect(screen.getAllByRole('link', { name: 'Read the docs' })[0]).toHaveAttribute('href', expect.stringMatching(/^\/docs\/?$/));
    expect(document.getElementById('compare')).not.toBeNull();
  });

  it('uses public-beta wording while only a beta is public', () => {
    render(<PrefsProvider><Hero releaseState="prerelease-available" /></PrefsProvider>);
    expect(screen.getByText('Public beta for macOS on Apple Silicon. Signed and notarized by Apple.')).toBeInTheDocument();
  });

  it('uses stable-release wording when the release state is stable', () => {
    render(<PrefsProvider><Hero releaseState="stable" /></PrefsProvider>);
    expect(screen.getByText('Stable release for macOS on Apple Silicon.')).toBeInTheDocument();
    expect(screen.queryByText(/No stable release yet/)).toBeNull();
  });

  it('has no caption lines or name list under the terminal', () => {
    const { container } = renderHome();
    expect(container.querySelector('details')).toBeNull();
    expect(container.textContent).not.toMatch(/languages|transliteration|Less talk, more doing/);
  });

  it('hides the decorative terminal from assistive technology and has a static word layer', () => {
    const { container } = renderHome();
    const body = container.querySelector('[data-layer]');
    expect(body).toHaveAttribute('aria-hidden', 'true');
    expect(body).toHaveAttribute('data-layer', 'static');
    expect(container.querySelector('canvas')).toBeNull(); // made by the lazy chunk, fresh for every start
    expect(container.querySelector('[data-word="Seyal"]')).not.toBeNull();
  });
});
