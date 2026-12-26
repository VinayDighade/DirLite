import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';

export default {
  preprocess: vitePreprocess(),
  compilerOptions: {
    // Force Svelte 5 runes mode everywhere (G2.6). All dependencies with .svelte files
    // (@lucide/svelte) are runes-compatible.
    runes: true,
  },
};
