import type { LangEntry } from './langs.ts';

// Only the brand spelling and its Tamil source word appear in a public build.
// The remaining proposed transliterations stay in langs.ts for later native-speaker review.
// Tamil Lexicon, p. 1604: https://protamil.com/tamil-dictionaries/chennai-univercity-tamil-lexicon-dictionary/tamil-lexicon-dictionary-1604.html
export const PUBLIC_LANGS: readonly LangEntry[] = [
  { code: 'en', language: 'English', script: 'Latin', text: 'Seyal', lang: 'en', reviewed: false },
  { code: 'ta', language: 'Tamil', script: 'Tamil', text: 'செயல்', lang: 'ta', reviewed: false, origin: true },
];
