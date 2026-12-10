<h1 align="center">
  <img src="docs/assets/logo-mark.svg" width="96" alt=""><br>
  LID Tooling
</h1>

[![CI](https://github.com/EtaCassiopeia/lid-tooling/actions/workflows/ci.yml/badge.svg)](https://github.com/EtaCassiopeia/lid-tooling/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/EtaCassiopeia/lid-tooling)](https://github.com/EtaCassiopeia/lid-tooling/releases/latest)
[![VS Code Marketplace](https://img.shields.io/visual-studio-marketplace/v/lid-tools.lid?label=VS%20Code)](https://marketplace.visualstudio.com/items?itemName=lid-tools.lid)
[![JetBrains Marketplace](https://img.shields.io/jetbrains/plugin/v/32047?label=JetBrains)](https://plugins.jetbrains.com/plugin/32047-lid--linked-intent-development)
[![Docs](https://img.shields.io/badge/docs-etacassiopeia.github.io%2Flid--tooling-blue)](https://etacassiopeia.github.io/lid-tooling/)

Editor, CI and agent tooling for [Linked-Intent Development](https://github.com/jszmajda/lid) (LID): keep a project's
design intent linked to the code that implements it, and find out when a link breaks.

<p align="center">
  <img src="docs/assets/arrow-of-intent.svg" width="100%" alt="The arrow of intent: high-level design, segments, low-level design, EARS specs, then the tests and code that cite them. lid-core reads the links back and checks them.">
</p>

Requirements are spec lines with IDs, next to the design they came from. Tests and code cite the IDs they implement:

```markdown
- [x] **AUTH-002**: When a session has been idle for 30 minutes, the system shall expire it.
```

```rust
// @spec AUTH-002
#[test]
fn idle_session_expires_after_thirty_minutes() { /* ... */ }
```

LID Tooling checks every link: an implemented spec with no test, a citation of a spec that does not exist, a design
doc nothing refers to, a cycle in the segment graph. It reports the same findings everywhere:

- **In your editor**: the [VS Code extension](https://etacassiopeia.github.io/lid-tooling/vscode/) and the
  [IntelliJ plugin](https://etacassiopeia.github.io/lid-tooling/intellij/) add diagnostics, hover, go-to-definition,
  references, rename, completion and quick fixes on spec IDs, and the
  [Intent Navigator](https://etacassiopeia.github.io/lid-tooling/navigator/), a graph of the project you can edit.
- **In CI**: [`lidc check`](https://etacassiopeia.github.io/lid-tooling/cli/) fails the build when a link breaks.
- **For AI coding agents**: the [`lid-mcp` server](https://etacassiopeia.github.io/lid-tooling/mcp/) lets agents read
  the project, edit segments and specs, and run the checks. The [Orca plugin](https://etacassiopeia.github.io/lid-tooling/orca/)
  offers it to every agent Orca launches.

## Quick start

```sh
brew tap EtaCassiopeia/lid && brew install lid-tooling   # or see Installation for other platforms
lidc init      # create docs/arrows/index.yaml, a first segment and its spec file
lidc check     # check every link; exits 1 on errors
lidc status    # segments by status, and how many specs are implemented
```

Install the editor extension from the [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=lid-tools.lid)
or the [JetBrains Marketplace](https://plugins.jetbrains.com/plugin/32047-lid--linked-intent-development).

**[Documentation](https://etacassiopeia.github.io/lid-tooling/)**:
[getting started](https://etacassiopeia.github.io/lid-tooling/getting-started/) ·
[installation](https://etacassiopeia.github.io/lid-tooling/installation/) ·
[concepts](https://etacassiopeia.github.io/lid-tooling/concepts/) ·
[project layout](https://etacassiopeia.github.io/lid-tooling/project-layout/) ·
[checks](https://etacassiopeia.github.io/lid-tooling/checks/) ·
[architecture](https://etacassiopeia.github.io/lid-tooling/architecture/) ·
[development](https://etacassiopeia.github.io/lid-tooling/contributing/)

## License

MIT OR Apache-2.0, at your option. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).
