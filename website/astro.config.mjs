// @ts-check
import { defineConfig } from "astro/config";
import starlight from "@astrojs/starlight";

// GitHub project page: https://simaojunior.github.io/katu/
export default defineConfig({
  site: "https://simaojunior.github.io",
  base: "/katu",
  integrations: [
    starlight({
      title: "Katu",
      description:
        "A minimalist terminal multiplexer with first-class AI context.",
      logo: {
        src: "./src/assets/logo.svg",
        alt: "Katu",
        replacesTitle: true,
      },
      favicon: "/favicon.svg",
      customCss: ["./src/styles/katu.css"],
      head: [
        {
          tag: "link",
          attrs: {
            rel: "stylesheet",
            href: "https://fonts.googleapis.com/css2?family=Inter:wght@400;500;600;700&family=JetBrains+Mono:wght@400;500;700&display=swap",
          },
        },
      ],
      social: [
        {
          icon: "github",
          label: "GitHub",
          href: "https://github.com/simaojunior/katu",
        },
      ],
      sidebar: [
        { label: "Guide", items: [{ autogenerate: { directory: "guides" } }] },
        {
          label: "Reference",
          items: [{ autogenerate: { directory: "reference" } }],
        },
      ],
    }),
  ],
});
