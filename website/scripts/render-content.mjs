// Renders docs and blog Markdown to .content/ before `next build` and `next dev` (npm prebuild / predev).
// Usage: node scripts/render-content.mjs   (build-time env: BASE_PATH)
import { renderAll } from '../site/render-all.ts';
import { parseEnv } from '../src/lib/env.ts';

const env = parseEnv(process.env, false);
const n = await renderAll(env.basePath);
console.log(`render-content: ${n.docs} docs pages and ${n.blog} posts rendered (base path "${env.basePath}")`);
