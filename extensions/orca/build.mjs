// Builds dist/: the bundled worker, the panel's bridge script, the shared Navigator page
// (built by `npm run build` in ../navigator-ui) and the panel that loads them.
import { copyFileSync, existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import * as esbuild from 'esbuild'

const here = dirname(fileURLToPath(import.meta.url))
const dist = join(here, 'dist')
const page = join(here, '..', 'navigator-ui', 'dist', 'navigator.js')

if (!existsSync(page)) {
  console.error(`${page} is missing: run \`npm run build\` (it builds ../navigator-ui first).`)
  process.exit(1)
}

rmSync(dist, { recursive: true, force: true })
mkdirSync(dist)

// tsconfig.json is for type-checking only (it needs Orca's generated typings); the build ignores it.
const common = { bundle: true, logLevel: 'warning', legalComments: 'none', charset: 'utf8', tsconfigRaw: {} }

await esbuild.build({
  ...common,
  entryPoints: [join(here, 'src', 'main.ts')],
  outfile: join(dist, 'worker.mjs'),
  platform: 'node',
  format: 'esm',
  target: 'node20'
})

await esbuild.build({
  ...common,
  entryPoints: [join(here, 'src', 'panel', 'entry.ts')],
  outfile: join(dist, 'bridge.js'),
  platform: 'browser',
  format: 'iife',
  target: 'es2022'
})

copyFileSync(page, join(dist, 'navigator.js'))

// The bridge defines window.__lidPostMessage, which the page looks for when it loads.
writeFileSync(
  join(dist, 'panel.html'),
  `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
</head>
<body>
  <script src="bridge.js"></script>
  <script src="navigator.js"></script>
</body>
</html>
`
)
