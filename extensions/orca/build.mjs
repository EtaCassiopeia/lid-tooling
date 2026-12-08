// Builds dist/: the bundled worker, the navigator script and its page.
// Uses the VS Code extension's toolchain and sources (run `npm ci` in ../vscode first),
// so both hosts ship the same navigator from one lockfile.
import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const vscode = join(here, '..', 'vscode')
const esbuild = createRequire(join(vscode, 'package.json'))('esbuild')
const dist = join(here, 'dist')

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
  target: 'node20',
  // js-yaml is CommonJS; this gives its `require` calls something to resolve against in ESM.
  banner: { js: "import { createRequire as __lidCreateRequire } from 'node:module'; const require = __lidCreateRequire(import.meta.url);" }
})

await esbuild.build({
  ...common,
  entryPoints: [join(vscode, 'src', 'webview', 'navigator.ts')],
  outfile: join(dist, 'navigator.js'),
  platform: 'browser',
  format: 'iife',
  minify: true
})

// The page is the same template VS Code serves, rendered once: read-only, no nonce
// (Orca's frame already closes the network and serves only the plugin folder).
const page = await esbuild.build({
  ...common,
  entryPoints: [join(vscode, 'src', 'lib', 'navigator-html.ts')],
  platform: 'node',
  format: 'esm',
  write: false
})
const moduleFile = join(dist, '.navigator-html.mjs')
writeFileSync(moduleFile, page.outputFiles[0].text)
const { navigatorHtml } = await import(pathToFileURL(moduleFile).href)
rmSync(moduleFile)
writeFileSync(join(dist, 'panel.html'), navigatorHtml({ scriptSrc: 'navigator.js', readOnly: true }) + '\n')
