# Publish the Seyal documentation

From the repository root, run:

```sh
uvx --from mkdocs==1.6.1 mkdocs build --strict --config-file website/mkdocs.yml
cp website/docs/agent-guide.md website/site/agent-guide.md
```

Publish the contents of `website/site/` to a static host. The second command provides a raw Markdown copy at `agent-guide.md` alongside the rendered guide at `agent-guide/`.

Preview locally with `uvx --from mkdocs==1.6.1 mkdocs serve --config-file website/mkdocs.yml`. Only `website/docs/` is included in the customer site.
