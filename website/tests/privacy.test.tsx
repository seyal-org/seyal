import { fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import PrivacyPage, { generateMetadata } from '@/app/privacy/page';
import { WIRED_EVENT_NAMES } from '@site/analytics/events.ts';

afterEach(() => vi.unstubAllEnvs());

describe('privacy page', () => {
  it('says the app collects nothing, separately from the site, and lists the wired events', () => {
    render(<PrivacyPage />);
    const app = screen.getByRole('region', { name: 'The Seyal app' });
    expect(within(app).getByText('The Seyal app collects no telemetry or analytics.')).toBeTruthy();
    const site = screen.getByRole('region', { name: 'This website' });
    expect(within(site).getByText('This website does not count visits.')).toBeTruthy();
    const table = screen.getByRole('table');
    for (const n of WIRED_EVENT_NAMES) expect(within(table).getByText(n)).toBeTruthy();
    // Events with no markup yet are not listed.
    for (const n of ['download_click', 'copy_install_command', 'section_reached', 'demo_replay']) expect(within(table).queryByText(n)).toBeNull();
    expect(screen.queryByRole('region', { name: 'The provider' })).toBeNull();
    expect(screen.getByRole('heading', { level: 1, name: 'Privacy' })).toBeTruthy();
  });

  it('names the provider, region, endpoint host and retention when counting is on', () => {
    vi.stubEnv('ANALYTICS_PROVIDER', 'plausible');
    vi.stubEnv('ANALYTICS_DOMAIN', 'example.org');
    render(<PrivacyPage />);
    expect(screen.getByText('This website counts visits without cookies.')).toBeTruthy();
    const site = screen.getByRole('region', { name: 'This website' });
    expect(site.textContent).toContain('European Union');
    expect(site.textContent).toContain('plausible.io');
    const provider = screen.getByRole('region', { name: 'The provider' });
    expect(provider.textContent).toContain('30 days');
    expect(provider.textContent).toContain('does not store raw IP addresses');
  });

  it('lists all three stored keys and offers the switch only when counting is on', () => {
    const { unmount } = render(<PrivacyPage />);
    for (const k of ['seyal.theme', 'seyal.motion', 'seyal.analytics']) expect(screen.getAllByText(k).length).toBeGreaterThan(0);
    expect(screen.queryByRole('switch')).toBeNull();
    unmount();
    vi.stubEnv('ANALYTICS_PROVIDER', 'plausible');
    vi.stubEnv('ANALYTICS_DOMAIN', 'example.org');
    render(<PrivacyPage />);
    const sw = screen.getByRole('switch', { name: "Don't count my visits" });
    expect(sw.getAttribute('aria-checked')).toBe('false');
    expect(localStorage.getItem('seyal.analytics')).toBeNull();
    fireEvent.click(sw);
    expect(localStorage.getItem('seyal.analytics')).toBe('off');
    expect(screen.getByRole('switch').getAttribute('aria-checked')).toBe('true');
    fireEvent.click(screen.getByRole('switch'));
    expect(localStorage.getItem('seyal.analytics')).toBeNull();
  });

  it('keeps the meta description true: it claims counting only when counting is on', () => {
    expect(String(generateMetadata().description)).toContain('does not count visits');
    vi.stubEnv('ANALYTICS_PROVIDER', 'plausible');
    vi.stubEnv('ANALYTICS_DOMAIN', 'example.org');
    expect(String(generateMetadata().description)).toContain('counts visits without cookies');
  });

  it('states the opt-out, the no-cookie facts and a contact', () => {
    render(<PrivacyPage />);
    const text = document.body.textContent ?? '';
    expect(text).toContain('Global Privacy Control');
    expect(text).toContain('Do Not Track');
    expect(text).toContain('No cookies');
    expect(text).toContain('No text you type');
    expect(screen.getByRole('link', { name: 'issue tracker' }).getAttribute('href')).toBe('https://github.com/seyal-org/seyal/issues');
    expect(document.querySelector('time')?.getAttribute('datetime')).toMatch(/^\d{4}-\d{2}-\d{2}$/);
  });
});
