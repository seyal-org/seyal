// What leaves the page about where it is: an origin and a path, never a query string, a fragment,
// credentials or a long path. Pure functions so every rule has a unit test.

const MAX_PATH = 200;

/** `https://host/path/` from any URL: query, fragment and credentials removed. Null when not http(s). */
export function sanitizeUrl(href: string): string | null {
  let u: URL;
  try {
    u = new URL(href);
  } catch {
    return null;
  }
  if (u.protocol !== 'http:' && u.protocol !== 'https:') return null;
  return `${u.origin}${u.pathname.slice(0, MAX_PATH)}`;
}

/** The referrer reduced to its origin; empty for the same site, a bad value or a non-http scheme. */
export function sanitizeReferrer(referrer: string, ownOrigin: string): string {
  const clean = referrer === '' ? null : sanitizeUrl(referrer);
  if (clean === null) return '';
  const origin = new URL(clean).origin;
  return origin === ownOrigin ? '' : origin;
}
