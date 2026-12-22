import type { ReactNode } from 'react';

/** Plain text with `backtick` spans shown as code. Content is data, never markup. */
export function Inline({ text }: { text: string }) {
  const parts: ReactNode[] = [];
  text.split('`').forEach((chunk, i) => {
    if (chunk === '') return;
    parts.push(i % 2 === 1 ? <code key={i}>{chunk}</code> : chunk);
  });
  return <>{parts}</>;
}
