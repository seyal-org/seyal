# Publish the Seyal documentation

From the repository root, run:

```sh
uvx --from mkdocs==1.6.1 mkdocs build --strict --config-file website/mkdocs.yml
mkdir -p website/site/raw
cp website/docs/*.md website/site/raw/
sed 's|href="raw/agent-guide.md"|href="agent-guide.md"|' \
  website/docs/index.md > website/site/raw/index.md
```

Publish the contents of `website/site/` to a static host. The `raw/` directory provides Markdown versions with working relative links between the pages. The rendered agent guide is at `agent-guide/`, and its Markdown version is at `raw/agent-guide.md`.

Preview locally with `uvx --from mkdocs==1.6.1 mkdocs serve --config-file website/mkdocs.yml`. To preview the raw links too, serve the built `website/site/` directory after copying the Markdown files.
