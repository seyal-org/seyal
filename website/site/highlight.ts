// Build-time syntax highlighting with Shiki. The output carries CSS classes only (no style attributes: the
// site's CSP forbids them), so colours live in the stylesheet as variables per theme. The two themes below
// give each role one colour; the role of a token is read back from its colour and turned into a class.
import { createJavaScriptRegexEngine } from 'shiki/engine/javascript';
import { createHighlighter, type HighlighterGeneric, type ThemeRegistrationRaw } from 'shiki';
import type { Element, ElementContent, Root } from 'hast';

export const ROLES = ['keyword', 'string', 'comment', 'number', 'function', 'type'] as const;
export type Role = (typeof ROLES)[number];

// Colours checked against the code background in both themes (WCAG AA 4.5:1); see prose.module.css.
const DARK: Record<Role | 'fg', string> = { fg: '#ececf0', keyword: '#9db7ff', string: '#7fd89a', comment: '#a0a1ab', number: '#ffb246', function: '#c9a9ff', type: '#78d3e8' };
const LIGHT: Record<Role | 'fg', string> = { fg: '#1c1c1f', keyword: '#0a50fb', string: '#1a6e32', comment: '#5e5e66', number: '#8a4b00', function: '#6636bd', type: '#07627a' };

const SCOPES: Record<Role, string[]> = {
  keyword: ['keyword', 'storage', 'keyword.operator'],
  string: ['string', 'markup.inline.raw'],
  comment: ['comment', 'punctuation.definition.comment'],
  number: ['constant.numeric', 'constant.language', 'constant.character'],
  function: ['entity.name.function', 'support.function', 'entity.name.command', 'meta.function-call'],
  type: ['support.type.property-name', 'entity.name.section', 'entity.name.tag', 'variable.other.key', 'entity.name.type', 'support.type'],
};

function theme(name: string, type: 'dark' | 'light', c: Record<Role | 'fg', string>): ThemeRegistrationRaw {
  return {
    name,
    type,
    colors: { 'editor.foreground': c.fg, 'editor.background': type === 'dark' ? '#101114' : '#f6f6f8' },
    settings: [
      { settings: { foreground: c.fg } },
      ...ROLES.map((r) => ({ scope: SCOPES[r], settings: { foreground: c[r] } })),
    ],
  };
}

const LANGS = ['sh', 'json', 'toml', 'text', 'rust', 'yaml', 'markdown', 'diff'] as const;
type Highlighter = HighlighterGeneric<string, string>;
let highlighter: Promise<Highlighter> | undefined;
const get = (): Promise<Highlighter> =>
  (highlighter ??= createHighlighter({
    themes: [theme('seyal-dark', 'dark', DARK), theme('seyal-light', 'light', LIGHT)],
    langs: [...LANGS],
    // The JavaScript regex engine needs no WebAssembly, so it runs the same in Node, tests and the build.
    engine: createJavaScriptRegexEngine(),
  }) as Promise<Highlighter>);

const roleOfDark = new Map<string, Role>(ROLES.map((r) => [DARK[r].toLowerCase(), r]));

/** Turn `style="--shiki-dark:#abc;--shiki-light:#def"` into a role class; drops every style attribute. */
function classify(node: Element): void {
  const style = typeof node.properties.style === 'string' ? node.properties.style : '';
  delete node.properties.style;
  const dark = /--shiki-dark:\s*(#[0-9a-fA-F]{6})/.exec(style)?.[1]?.toLowerCase();
  const role = dark ? roleOfDark.get(dark) : undefined;
  if (role) node.properties.className = [`tk-${role}`];
}

function walk(nodes: ElementContent[]): void {
  for (const n of nodes) {
    if (n.type !== 'element') continue;
    classify(n);
    walk(n.children);
  }
}

export function knownLang(lang: string | undefined): string {
  return lang && (LANGS as readonly string[]).includes(lang) ? lang : 'text';
}

/** Highlight one code block into a `<pre>` element: keyboard-focusable, classes only. */
export async function highlight(code: string, lang: string | undefined): Promise<Element> {
  const h = await get();
  const root: Root = h.codeToHast(code, { lang: knownLang(lang), themes: { dark: 'seyal-dark', light: 'seyal-light' }, defaultColor: false,
    // The default limit (500 ms per line) silently drops highlighting on a loaded machine and makes the output differ between runs.
    tokenizeTimeLimit: 60_000,
  });
  const pre = root.children.find((n): n is Element => n.type === 'element' && n.tagName === 'pre');
  if (!pre) throw new Error('shiki returned no <pre>');
  walk(pre.children);
  delete pre.properties.style;
  pre.properties = { className: ['code'], tabIndex: 0, 'data-lang': knownLang(lang) };
  return pre;
}
