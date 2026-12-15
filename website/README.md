# Seyal customer documentation

The customer site uses Astro and Starlight. Its Markdown sources live in
`src/content/docs/`. The repository's separate `docs/` directory contains
development material.

## Preview and build

Use Node.js 22.23.4 or newer. From the repository root:

```sh
cd website
npm install
npm run dev -- --host 127.0.0.1 --port 8765
```

Open <http://127.0.0.1:8765/>. To build and preview the production output with
its search index:

```sh
npm run build
npm run preview -- --host 127.0.0.1 --port 8765
```

## Publish

Deploy the contents of `website/dist/` to the root of a static site. Astro
generates the HTML and Markdown routes from the same sources. The rendered
agent guide is at `/agents/agent-guide/` and the plain Markdown version is
at `/raw/agents/agent-guide.md`. Keep trailing-slash HTML routes and
`.md` assets available on your host.
