// The product name written in 64 languages. These are TRANSLITERATIONS of the name as pronounced, never
// translations. Every entry needs a native-speaker review before launch (reviewed:false; slice 12 gates on it).
// Tamil is special: செயல் is an ordinary Tamil word meaning action, and it is where the name comes from.
// Bengali is left out on purpose: the usual spelling collides with the word for jackal.
// Font risk: Syriac, Ol Chiki, N'Ko, Tifinagh, Javanese (and to a lesser degree Thaana and Tibetan) are not in every
// system font stack. The hero atlas draws every name with the visitor's fonts and leaves out any name whose glyphs
// come out as the missing-glyph box or as nothing (atlas.ts isMissingGlyph), so no empty box is ever baked into the
// word. Left-out names stay in the page's list of names. The lang tag carries the script subtag whenever the text is
// not in the language's usual script (jv-Java); tests/langs.test.ts checks every tag against the text.
// This module is data only (it ships in the hero chunk); the zod schema lives in langs-schema.ts.

export type LangEntry = {
  /** Stable key, unique in the list. */
  readonly code: string;
  readonly language: string;
  readonly script: string;
  /** The name written in that script. */
  readonly text: string;
  /** BCP-47 tag for the lang attribute. */
  readonly lang: string;
  readonly reviewed: boolean;
  /** Only Tamil: the language the name comes from. */
  readonly origin?: true;
};

export const LANGS: readonly LangEntry[] = [
  { code: "en", language: "English", script: "Latin", text: "Seyal", lang: "en", reviewed: false },
  { code: "es", language: "Spanish", script: "Latin", text: "Seyal", lang: "es", reviewed: false },
  { code: "fr", language: "French", script: "Latin", text: "Seyal", lang: "fr", reviewed: false },
  { code: "pt", language: "Portuguese", script: "Latin", text: "Seial", lang: "pt", reviewed: false },
  { code: "de", language: "German", script: "Latin", text: "Sejal", lang: "de", reviewed: false },
  { code: "it", language: "Italian", script: "Latin", text: "Seial", lang: "it", reviewed: false },
  { code: "tr", language: "Turkish", script: "Latin", text: "Seyal", lang: "tr", reviewed: false },
  { code: "vi", language: "Vietnamese", script: "Latin", text: "Sê-yan", lang: "vi", reviewed: false },
  { code: "id", language: "Indonesian", script: "Latin", text: "Seyal", lang: "id", reviewed: false },
  { code: "sw", language: "Swahili", script: "Latin", text: "Seyal", lang: "sw", reviewed: false },
  { code: "ha", language: "Hausa", script: "Latin", text: "Seyal", lang: "ha", reviewed: false },
  { code: "yo", language: "Yoruba", script: "Latin", text: "Seyal", lang: "yo", reviewed: false },
  { code: "so", language: "Somali", script: "Latin", text: "Seyaal", lang: "so", reviewed: false },
  { code: "pl", language: "Polish", script: "Latin", text: "Sejal", lang: "pl", reviewed: false },
  { code: "nl", language: "Dutch", script: "Latin", text: "Seyal", lang: "nl", reviewed: false },
  { code: "ro", language: "Romanian", script: "Latin", text: "Seial", lang: "ro", reviewed: false },
  { code: "hu", language: "Hungarian", script: "Latin", text: "Szejal", lang: "hu", reviewed: false },
  { code: "cs", language: "Czech", script: "Latin", text: "Sejal", lang: "cs", reviewed: false },
  { code: "fil", language: "Filipino", script: "Latin", text: "Seyal", lang: "fil", reviewed: false },
  { code: "ru", language: "Russian", script: "Cyrillic", text: "Сейал", lang: "ru", reviewed: false },
  { code: "uk", language: "Ukrainian", script: "Cyrillic", text: "Сейал", lang: "uk", reviewed: false },
  { code: "bg", language: "Bulgarian", script: "Cyrillic", text: "Сейал", lang: "bg", reviewed: false },
  { code: "sr", language: "Serbian", script: "Cyrillic", text: "Сејал", lang: "sr", reviewed: false },
  { code: "kk", language: "Kazakh", script: "Cyrillic", text: "Сейал", lang: "kk", reviewed: false },
  { code: "mn", language: "Mongolian", script: "Cyrillic", text: "Сейал", lang: "mn", reviewed: false },
  { code: "el", language: "Greek", script: "Greek", text: "Σεγιάλ", lang: "el", reviewed: false },
  { code: "hy", language: "Armenian", script: "Armenian", text: "Սեյալ", lang: "hy", reviewed: false },
  { code: "ka", language: "Georgian", script: "Georgian", text: "სეიალ", lang: "ka", reviewed: false },
  { code: "he", language: "Hebrew", script: "Hebrew", text: "סיאל", lang: "he", reviewed: false },
  { code: "ar", language: "Arabic", script: "Arabic", text: "سيال", lang: "ar", reviewed: false },
  { code: "fa", language: "Persian", script: "Arabic", text: "سیال", lang: "fa", reviewed: false },
  { code: "ur", language: "Urdu", script: "Arabic", text: "سیال", lang: "ur", reviewed: false },
  { code: "ps", language: "Pashto", script: "Arabic", text: "سیال", lang: "ps", reviewed: false },
  { code: "ug", language: "Uyghur", script: "Arabic", text: "سېيال", lang: "ug", reviewed: false },
  { code: "sd", language: "Sindhi", script: "Arabic", text: "سيال", lang: "sd", reviewed: false },
  { code: "ckb", language: "Central Kurdish", script: "Arabic", text: "سەیاڵ", lang: "ckb", reviewed: false },
  { code: "hi", language: "Hindi", script: "Devanagari", text: "सेयल", lang: "hi", reviewed: false },
  { code: "mr", language: "Marathi", script: "Devanagari", text: "सेयल", lang: "mr", reviewed: false },
  { code: "ne", language: "Nepali", script: "Devanagari", text: "सेयल", lang: "ne", reviewed: false },
  { code: "pa", language: "Punjabi", script: "Gurmukhi", text: "ਸੇਯਲ", lang: "pa", reviewed: false },
  { code: "gu", language: "Gujarati", script: "Gujarati", text: "સેયલ", lang: "gu", reviewed: false },
  { code: "or", language: "Odia", script: "Odia", text: "ସେୟଲ୍", lang: "or", reviewed: false },
  { code: "ta", language: "Tamil", script: "Tamil", text: "செயல்", lang: "ta", reviewed: false, origin: true },
  { code: "te", language: "Telugu", script: "Telugu", text: "సేయల్", lang: "te", reviewed: false },
  { code: "kn", language: "Kannada", script: "Kannada", text: "ಸೇಯಲ್", lang: "kn", reviewed: false },
  { code: "ml", language: "Malayalam", script: "Malayalam", text: "സേയൽ", lang: "ml", reviewed: false },
  { code: "si", language: "Sinhala", script: "Sinhala", text: "සෙයල්", lang: "si", reviewed: false },
  { code: "th", language: "Thai", script: "Thai", text: "เซยัล", lang: "th", reviewed: false },
  { code: "lo", language: "Lao", script: "Lao", text: "ເຊຢາລ", lang: "lo", reviewed: false },
  { code: "km", language: "Khmer", script: "Khmer", text: "សេយ៉ាល", lang: "km", reviewed: false },
  { code: "my", language: "Burmese", script: "Myanmar", text: "ဆေယာလ်", lang: "my", reviewed: false },
  { code: "bo", language: "Tibetan", script: "Tibetan", text: "སེ་ཡལ་", lang: "bo", reviewed: false },
  { code: "zh-Hans", language: "Chinese (Simplified)", script: "Han", text: "塞亚尔", lang: "zh-Hans", reviewed: false },
  { code: "zh-Hant", language: "Chinese (Traditional)", script: "Han", text: "塞亞爾", lang: "zh-Hant", reviewed: false },
  { code: "ja", language: "Japanese", script: "Katakana", text: "セヤル", lang: "ja", reviewed: false },
  { code: "ko", language: "Korean", script: "Hangul", text: "세얄", lang: "ko", reviewed: false },
  { code: "am", language: "Amharic", script: "Ethiopic", text: "ሴያል", lang: "am", reviewed: false },
  { code: "ti", language: "Tigrinya", script: "Ethiopic", text: "ሴያል", lang: "ti", reviewed: false },
  { code: "zgh", language: "Standard Moroccan Tamazight", script: "Tifinagh", text: "ⵙⴻⵢⴰⵍ", lang: "zgh", reviewed: false },
  { code: "dv", language: "Divehi", script: "Thaana", text: "ސޭޔަލް", lang: "dv", reviewed: false },
  { code: "nqo", language: "N’Ko", script: "N’Ko", text: "ߛߋߦߊߟ", lang: "nqo", reviewed: false },
  { code: "syr", language: "Syriac", script: "Syriac", text: "ܣܝܐܠ", lang: "syr", reviewed: false },
  { code: "sat", language: "Santali", script: "Ol Chiki", text: "ᱥᱮᱭᱟᱞ", lang: "sat", reviewed: false },
  { code: "jv", language: "Javanese", script: "Javanese", text: "ꦱꦺꦪꦭ꧀", lang: "jv-Java", reviewed: false },
];
