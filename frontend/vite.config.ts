import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { brotliCompressSync, constants, gzipSync } from 'node:zlib'
import { defineConfig, type Plugin } from 'vite'

function precompress(): Plugin {
	let dir = 'dist'
	return {
		name: 'mailrr-precompress',
		apply: 'build',
		configResolved(config) {
			dir = config.build.outDir
		},
		closeBundle() {
			for (const name of readdirSync(dir, { recursive: true, encoding: 'utf8' })) {
				if (!/\.(js|css|html|svg|json|txt)$/.test(name)) continue
				const file = join(dir, name)
				const data = readFileSync(file)
				if (data.length < 1024) continue
				const br = brotliCompressSync(data, {
					params: { [constants.BROTLI_PARAM_QUALITY]: 11, [constants.BROTLI_PARAM_SIZE_HINT]: data.length },
				})
				const gz = gzipSync(data, { level: 9 })
				if (br.length < data.length) writeFileSync(file + '.br', br)
				if (gz.length < data.length) writeFileSync(file + '.gz', gz)
			}
		},
	}
}

export default defineConfig({
	plugins: [precompress()],
	server: {
		// in development the Mailrr backend serves the API on port 5150
		proxy: {
			'/api': {
				// the Host header is kept, since the backend compares it with the page's origin
				target: 'http://127.0.0.1:5150', changeOrigin: false,
			},
		},
	},
	// React's "use client" directives have no effect in this entirely client-side app
	build: {
		rolldownOptions: {
			checks: {
				moduleLevelDirective: false,
			},
		},
	},
})
