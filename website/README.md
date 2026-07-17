# Katu docs website

The documentation site (https://simaojunior.github.io/katu/), built with
[Astro](https://astro.build) + [Starlight](https://starlight.astro.build) and
themed to the Katu palette (`src/styles/katu.css`).

## Develop

The toolchain (Node 24 + bun) comes from the repo's Nix devshell:

```sh
nix develop        # enters the devshell (node + bun on PATH)
bun install        # once
bun run dev        # http://localhost:4321/katu/
bun run build      # static site into ./dist
```

Content lives in `src/content/docs/` (markdown/MDX). The sidebar is generated
from the `guides/` and `reference/` folders; order comes from each page's
`sidebar.order` frontmatter.

## Deploy

`.github/workflows/docs.yml` builds with bun and publishes to GitHub Pages on
pushes that touch `website/`. It needs **Settings → Pages → Source = GitHub
Actions** enabled once.
