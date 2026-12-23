import { loadEnv } from '@/lib/env';
import { appImage, type AppImageId } from '@site/images.ts';

/**
 * One app capture as <picture> (AVIF, WebP, JPEG fallback, three widths each) with explicit width and height,
 * so the browser reserves the box before the file arrives. Server Component: no JS.
 */
export function AppPicture({
  id,
  alt,
  sizes,
  eager = false,
  className,
}: {
  id: AppImageId;
  alt: string;
  sizes: string;
  eager?: boolean;
  className?: string | undefined;
}) {
  const base = loadEnv().basePath;
  const image = appImage(id);
  const prefix = (set: string) => set.replace(/(^|, )/g, `$1${base}/`);
  return (
    <picture>
      <source type="image/avif" srcSet={prefix(image.srcset.avif)} sizes={sizes} />
      <source type="image/webp" srcSet={prefix(image.srcset.webp)} sizes={sizes} />
      <img
        className={className}
        src={`${base}/${image.fallback}`}
        srcSet={prefix(image.srcset.jpg)}
        sizes={sizes}
        width={image.width}
        height={image.height}
        alt={alt}
        loading={eager ? 'eager' : 'lazy'}
        decoding="async"
      />
    </picture>
  );
}
