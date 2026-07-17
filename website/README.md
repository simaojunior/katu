# Katu docs website

The documentation site (https://simaojunior.github.io/katu/), built with
[Astro](https://astro.build) + [Starlight](https://starlight.astro.build) and
themed to the Katu palette (`src/styles/katu.css`).

## Develop

No Node is required system-wide — use the nix-provided toolchain:

```sh
nix shell nixpkgs#nodejs_22 --command npm install   # once
nix shell nixpkgs#nodejs_22 --command npm run dev    # http://localhost:4321/katu/
nix shell nixpkgs#nodejs_22 --command npm run build  # static site into ./dist
```

Content lives in `src/content/docs/` (markdown/MDX). The sidebar is generated
from the `guides/` and `reference/` folders; order comes from each page's
`sidebar.order` frontmatter.

## Deploy

`.github/workflows/docs.yml` builds and publishes to GitHub Pages on pushes
that touch `website/`. It needs **Settings → Pages → Source = GitHub Actions**
enabled once. (Until repo Actions are running, you can deploy manually: run
`npm run build` and publish `website/dist/` to a `gh-pages` branch.)
