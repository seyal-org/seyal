import { render, screen, within } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import Home from '@/app/page';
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

  it('states the preview status and offers both buttons', () => {
    renderHome();
    expect(screen.getByText('Preview. macOS Apple Silicon. No public release yet: this page describes the development build.')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'See the difference' })).toHaveAttribute('href', '#compare');
    expect(screen.getAllByRole('link', { name: 'Read the docs' })[0]).toHaveAttribute('href', expect.stringMatching(/^\/docs\/?$/));
    expect(document.getElementById('compare')).not.toBeNull();
  });

  it('renders both caption lines', () => {
    renderHome();
    expect(screen.getByText(/Seyal, in the scripts people write it/)).toBeInTheDocument();
    expect(screen.getByText(/Less talk, more doing/)).toBeInTheDocument();
  });

  it('lists all names once, with lang and dir, in one details element', () => {
    const { container } = renderHome();
    const details = container.querySelectorAll('details');
    expect(details).toHaveLength(1);
    expect(within(details[0] as HTMLElement).getByText('Seyal in 64 languages')).toBeInTheDocument();
    const items = details[0]?.querySelectorAll('li') ?? [];
    expect(items).toHaveLength(64);
    const ar = container.querySelector('li [lang="ar"]');
    expect(ar).toHaveAttribute('dir', 'rtl');
    expect(container.querySelector('li [lang="ta"]')).toHaveTextContent('செயல்');
    expect(container.querySelector('li [lang="bn"]')).toBeNull();
    expect(container.querySelectorAll('[lang]:not(li *)').length).toBeGreaterThan(0);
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
