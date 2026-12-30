import type { LangEntry } from './langs.ts';

// The spellings of the name that the public hero shows. Every language is an equal: same order rule, same
// colours, no language singled out. The list grows towards the full set in langs.ts as spellings are confirmed.
export const PUBLIC_LANGS: readonly LangEntry[] = [
  { code: 'en', language: 'English', script: 'Latin', text: 'Seyal', lang: 'en', reviewed: false },
  { code: 'ta', language: 'Tamil', script: 'Tamil', text: 'செயல்', lang: 'ta', reviewed: false },
  { code: 'ml', language: 'Malayalam', script: 'Malayalam', text: 'സെയൽ', lang: 'ml', reviewed: false },
  { code: 'hi', language: 'Hindi', script: 'Devanagari', text: 'सेयल', lang: 'hi', reviewed: false },
  { code: 'kn', language: 'Kannada', script: 'Kannada', text: 'ಸೆಯಲ್', lang: 'kn', reviewed: false },
];
