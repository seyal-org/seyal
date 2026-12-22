// Splits a Markdown file into YAML frontmatter and body. Dependency: `yaml` (ISC). Strict by design:
// a file without frontmatter fails, and callers validate the data with a strict zod schema.
import { parse } from 'yaml';

export type Split = { readonly data: unknown; readonly body: string };

export function splitFrontmatter(source: string, name: string): Split {
  const m = /^---\r?\n([\s\S]*?)\r?\n---[ \t]*\r?\n?/.exec(source);
  if (!m) throw new Error(`${name}: no frontmatter block (the file must start with --- and end the block with ---)`);
  let data: unknown;
  try {
    data = parse(m[1] ?? '');
  } catch (e) {
    throw new Error(`${name}: frontmatter is not valid YAML: ${(e as Error).message}`);
  }
  return { data, body: source.slice(m[0].length) };
}
