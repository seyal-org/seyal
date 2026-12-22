import { HomeSections } from '@/components/home/HomeSections';
import { HOME_SECTIONS, HOME_SURFACE } from '@/components/home/sections';
import { Hero } from '@/components/scenes/Hero';
import { CLAIMS } from '@site/claims.ts';
import { assertClaims } from '@site/claims-check.ts';
import { DOCS_RELEASE, DOCS_ROOT } from '@site/docs-source.ts';
import { RELEASE_PIN } from '@site/release-pin.ts';

export default function Home() {
  // Build-time truth gate: every claim the sections show must satisfy the registry rules (site/claims-check.ts).
  assertClaims(
    CLAIMS,
    { docsRoot: DOCS_ROOT, pinTag: RELEASE_PIN.kind === 'release' ? RELEASE_PIN.tag : null, docsRelease: DOCS_RELEASE },
    HOME_SECTIONS.flatMap((s) => s.claims.map((id) => ({ id, surface: HOME_SURFACE }))),
  );
  return (
    <>
      <Hero />
      <HomeSections />
    </>
  );
}
