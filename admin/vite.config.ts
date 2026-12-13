import { execSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

const pkg = JSON.parse(
  readFileSync(new URL('./package.json', import.meta.url), 'utf8'),
) as { version: string }

/** 打包时尽量带上源码标记；无 git 环境（源码包 / CI 浅克隆）时留空。 */
function gitTag(): string {
  try {
    return execSync('git describe --tags --always', {
      stdio: ['ignore', 'pipe', 'ignore'],
    })
      .toString()
      .trim()
  } catch {
    return ''
  }
}

export default defineConfig({
  plugins: [react()],
  define: {
    __APP_VERSION__: JSON.stringify(pkg.version),
    __BUILD_TAG__: JSON.stringify(gitTag()),
  },
  server: {
    port: 5173,
    proxy: {
      '/api': {
        target: 'http://127.0.0.1:11011',
        changeOrigin: true,
        ws: true,

        timeout: 600_000,
        proxyTimeout: 600_000,
      },
    },
  },
})
