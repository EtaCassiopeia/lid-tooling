// Bundled to dist/bridge.js.
import { install, type PanelGlobals } from './bridge'

install(globalThis as unknown as PanelGlobals)
