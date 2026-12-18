import { defineConfig } from 'vite'

export default defineConfig({
  base: './',
  // In development the Mailrr backend (cargo loco start) serves the API on port 5150.
  server: { host: '127.0.0.1', port: 5173, strictPort: true, proxy: { '/api': 'http://127.0.0.1:5150' } },
  build: {
    rolldownOptions: {
      onwarn(warning, warn) {
        // React client directives have no effect in this entirely client-side SPA.
        if (warning.code === 'MODULE_LEVEL_DIRECTIVE' && warning.message.includes('use client')) return
        warn(warning)
      },
    },
  },
})
