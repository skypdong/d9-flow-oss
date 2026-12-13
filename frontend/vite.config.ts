import { defineConfig } from 'vitest/config'
import react from '@vitejs/plugin-react'
import { realpathSync } from 'node:fs'

const apiPort = process.env.D9_API_PORT || '5090'
const frontendPort = Number(process.env.D9_FRONTEND_PORT || '5174')

/**
 * Keeps browser requests on one origin and confines development to loopback.
 */
export default defineConfig({
  // Match Vite's resolved HTML entry when the working directory is a junction or mapped drive.
  root: realpathSync.native(process.cwd()),
  plugins: [react()],
  server: {
    host: '127.0.0.1',
    port: frontendPort,
    strictPort: true,
    proxy: {
      '/api': { target: 'http://127.0.0.1:' + apiPort, changeOrigin: true },
    },
  },
  test: { include: ['src/**/*.test.ts'] },
})
