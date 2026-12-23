// Typed view of site/images.json (written by scripts/make-images.mjs). Components only use `appImage`.
import manifest from './images.json';

export type ImageFormat = 'avif' | 'webp' | 'jpg';
export type AppImageId =
  | 'activity-sidebar'
  | 'tabs-agent'
  | 'light-theme'
  | 'approval-toast'
  | 'session-switcher'
  | 'split-right'
  | 'palette-pane'
  | 'zoomed'
  | 'handover-idle'
  | 'handover-working'
  | 'handover-done'
  | 'approval-ask'
  | 'approval-allowed';

/** Image id of a capture named like its file in docs/screens (`26-activity-sidebar` is `activity-sidebar`). */
export const imageIdForScreen = (file: string): AppImageId => file.replace(/^\d+-/, '') as AppImageId;

type Variant = {
  file: string;
  format: string;
  width: number;
  height: number;
  bytes: number;
  sha256: string;
};
type Entry = {
  id: string;
  source: string;
  commit: string;
  sourceSha256: string;
  variants: Variant[];
};

export type AppImage = {
  readonly id: AppImageId;
  readonly source: string;
  /** Last commit that changed the source capture (the scene runner output was regenerated there). */
  readonly commit: string;
  /** Intrinsic size of the largest variant; every variant has the same aspect ratio. */
  readonly width: number;
  readonly height: number;
  /** `srcset` per format, URLs relative to `public/` (the caller adds the base path). */
  readonly srcset: Readonly<Record<ImageFormat, string>>;
  /** Largest JPEG, the fallback `src`. */
  readonly fallback: string;
};

const DIR = 'images/app';

export function appImage(id: AppImageId): AppImage {
  const entry = (manifest.images as Entry[]).find((e) => e.id === id);
  if (!entry) throw new Error(`unknown app image ${id}`);
  const byFormat = (f: ImageFormat) => entry.variants.filter((v) => v.format === f).sort((a, b) => a.width - b.width);
  const srcset = (f: ImageFormat) =>
    byFormat(f)
      .map((v) => `${DIR}/${v.file} ${v.width}w`)
      .join(', ');
  const jpg = byFormat('jpg');
  const largest = jpg[jpg.length - 1];
  if (!largest) throw new Error(`no variants for ${id}`);
  return {
    id,
    source: entry.source,
    commit: entry.commit,
    width: largest.width,
    height: largest.height,
    srcset: { avif: srcset('avif'), webp: srcset('webp'), jpg: srcset('jpg') },
    fallback: `${DIR}/${largest.file}`,
  };
}

/**
 * Caption wording (PRODUCTION-PLAN section 6f). The commit is the one that added the capture to the repository
 * (`git log -1 -- <source>`); it is not the build that rendered it, so the text does not say that.
 */
export function captionFor(image: AppImage): string {
  return `Synthetic sample from a development build, rendered offscreen by the scene runner. Added to the repository in ${image.commit}.`;
}
