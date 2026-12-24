import { defineConfig } from 'astro/config';
import tailwindcss from '@tailwindcss/vite';

// Supports both GitHub Pages project site (/seadive) and local preview (/)
// Override with SITE_BASE=/ when deploying to a custom domain or user site.
const base = process.env.SITE_BASE ?? '/seadive';

export default defineConfig({
  site: process.env.SITE_URL ?? 'https://biki-hacker.github.io',
  base,
  output: 'static',
  build: {
    assets: '_assets',
  },
  vite: {
    plugins: [tailwindcss()],
  },
});
