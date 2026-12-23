// The Home page below the hero, in order. One entry per section; `HomeSections` renders them. Each is a Server
// Component whose copy is plain HTML, so no-JS visitors, crawlers and agents read everything. The `id` is the
// anchor (the hero's "See the difference" button links to #compare).
//
// Then the interactive stages (hand-off, approvals), the exploded view, the doors into one action, and the closing. The one-checkout-per-change section (diffs) is not built yet; add it here when it is.
import type { ComponentType } from 'react';
import { Compare } from '@/components/scenes/compare/Compare';
import { NeedsYou } from '@/components/scenes/needs-you/NeedsYou';
import { Asks, Doors, Handover } from '@/components/scenes/Stages';
import { Exploded } from '@/components/scenes/exploded/Exploded';
import { Follow } from '@/components/scenes/follow/Follow';
import { RealApp } from '@/components/scenes/real-app/RealApp';

export type HomeSection = {
  readonly id: string;
  readonly Component: ComponentType;
};

// Status chips on a section come from <ClaimChip>, which runs the claims rules when it renders.

export const HOME_SECTIONS: readonly HomeSection[] = [
  { id: 'compare', Component: Compare },
  { id: 'needs-you', Component: NeedsYou },
  { id: 'real-app', Component: RealApp },
  { id: 'handover', Component: Handover },
  { id: 'asks', Component: Asks },
  { id: 'how', Component: Exploded },
  { id: 'doors', Component: Doors },
  { id: 'follow', Component: Follow },
];
