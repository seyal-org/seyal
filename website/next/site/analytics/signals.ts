// Visitor signals that switch counting off. Read at the moment of every send, not once at start.

export type SignalSource = {
  readonly globalPrivacyControl?: unknown;
  readonly doNotTrack?: unknown;
  readonly msDoNotTrack?: unknown;
};

/**
 * True when the visitor asked not to be tracked: Global Privacy Control
 * (https://privacycg.github.io/gpc-spec/) or Do Not Track ('1' or 'yes', also the legacy window and
 * msDoNotTrack spellings).
 */
export function isOptedOut(nav: SignalSource, win: { readonly doNotTrack?: unknown } = {}): boolean {
  if (nav.globalPrivacyControl === true) return true;
  const dnt = [nav.doNotTrack, win.doNotTrack, nav.msDoNotTrack];
  return dnt.some((v) => v === '1' || v === 1 || v === 'yes');
}
