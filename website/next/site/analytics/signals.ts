// Visitor signals that switch counting off. Read at the moment of every send, not once at start.

/** The visitor's own switch on the privacy page. The only analytics key in local storage, present only when set to 'off'. */
export const OPT_OUT_KEY = 'seyal.analytics';

export type SignalSource = {
  readonly globalPrivacyControl?: unknown;
  readonly doNotTrack?: unknown;
  readonly msDoNotTrack?: unknown;
};

export type ReadStore = { readonly getItem: (key: string) => string | null };

/**
 * True when the visitor asked not to be counted: Global Privacy Control (https://privacycg.github.io/gpc-spec/),
 * Do Not Track ('1' or 'yes', also the legacy window and msDoNotTrack spellings), or the site's own switch
 * (`seyal.analytics` = `off`). Storage that cannot be read counts as no switch.
 */
export function isOptedOut(nav: SignalSource, win: { readonly doNotTrack?: unknown } = {}, store?: () => ReadStore | undefined): boolean {
  if (nav.globalPrivacyControl === true) return true;
  const dnt = [nav.doNotTrack, win.doNotTrack, nav.msDoNotTrack];
  if (dnt.some((v) => v === '1' || v === 1 || v === 'yes')) return true;
  try {
    return store?.()?.getItem(OPT_OUT_KEY) === 'off';
  } catch {
    return false;
  }
}
