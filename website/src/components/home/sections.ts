// The Home page below the hero, in order. One entry per section; `HomeSections` renders them. Each is a Server
// Component whose copy is plain HTML, so no-JS visitors, crawlers and agents read everything. The `id` is the
// anchor (the hero's "See the difference" button links to #compare).
//
// Slice 4b's sections follow the first three: 'how' (exploded view), 'actions' (the action scene) and 'follow'
// (the closing). The one-checkout-per-change section (diffs) is not built yet; add it here when it is.
import type { ComponentType } from 'react';
import { Compare } from '@/components/scenes/compare/Compare';
import { NeedsYou } from '@/components/scenes/needs-you/NeedsYou';
import { Actions } from '@/components/scenes/actions/Actions';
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
  { id: 'how', Component: Exploded },
  { id: 'actions', Component: Actions },
  { id: 'follow', Component: Follow },
];
