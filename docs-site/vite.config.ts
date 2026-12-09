import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import vike from 'vike/plugin';
import { defineConfig } from 'vite';

export default defineConfig({
  // GitHub serves a project's Pages under /<repo>/, so a deploy sets BASE_URL
  // and every absolute asset and link carries the prefix.
  base: process.env.BASE_URL || '/',
  plugins: [vike(), react(), tailwindcss()],
  build: {
    rollupOptions: {
      // Written by pagefind after the build, so the bundler never sees it.
      external: ['/pagefind/pagefind.js'],
    },
  },
  ssr: {
    external: ['shiki'],
  },
});
