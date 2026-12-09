---
title: IntelliJ IDEA Plugin
nav_order: 4
---

# IntelliJ IDEA Plugin

{: .no_toc }

## Table of contents
{: .no_toc .text-delta }

1. TOC
{:toc}

---

The plugin auto-activates in any project containing `docs/arrows/index.yaml`. It works in all JetBrains IDEs: IntelliJ IDEA, GoLand, PyCharm, RustRover, WebStorm, and more.

Install from the [JetBrains Marketplace](https://plugins.jetbrains.com/plugin/32047-lid--linked-intent-development) — see [Installation]({{ site.baseurl }}/installation#intellij-idea--jetbrains-ides) for all methods.

<script src="https://plugins.jetbrains.com/assets/scripts/mp-widget.js"></script>
<div id="jb-install-btn"></div>
<script>
  MarketplaceWidget.setupMarketplaceWidget('card', 32047, "#jb-install-btn");
</script>

---

## Language server features

| Feature | Trigger |
|---------|---------|
| **Hover** | Point at `@spec ID` — shows spec text and status |
| **Go to Definition** | `F12` on `@spec ID` — jumps to the spec line in the spec file |
| **Find References** | `Alt+F7` on a spec definition — lists every source citation |
| **Rename** | `Shift+F6` on a spec ID — renames across the spec file and all `@spec` citations |
| **Completion** | Type `@spec ` — autocompletes from all known spec IDs. In a `*-specs.md` file, type `- [ ] **` — offers the next free spec ID for the file's prefix |
| **Diagnostics** | Every `lidc check` finding, on its file whether open or not, so the problem list matches `lidc check`: index typos and cycles, broken arrow-doc references, orphans, ID and prefix problems, decision-doc problems. Open files are checked as you type for unknown `@spec` references, uncovered specs and status drift. A file that stops the repo loading (say, `index.yaml` no longer parses) shows one `load` error |
| **Citation counts** | A Code Vision entry above each spec line, e.g. `3 citations · 1 test` or `no citations`, counting code and test citations; click it to list them |
| **Quick fixes** | From the intention menu (Alt+Enter): add an unknown `@spec` ID to the spec file whose prefix owns it; mark a cited open spec implemented, or an uncited implemented one open |
| **Index navigation** | In `docs/arrows/index.yaml`: Ctrl+click or Go to Declaration on a `detail:` path opens the arrow doc, and on a segment ID goes to its key; Find Usages lists its mentions, and Quick Documentation shows the segment's status and spec counts. In arrow docs, the paths under `## References` are links |
| **Structure view** | Spec files (`*-specs.md`) list their specs instead of headings; other Markdown files keep their heading outline |
| **Syntax highlighting** | `@spec` keyword and spec IDs highlighted in all supported languages; status markers highlighted in `*-specs.md` files. Comes from the language server (semantic tokens), so it matches what `lidc check` counts; colours stay under Settings › Editor › Color Scheme › LID |

Supported languages: every file extension `lidc check` treats as code (Java, Kotlin, Groovy, Rust, Python, Go, TypeScript, JavaScript, Scala, Swift, C#, Ruby, C++, C, shell and PowerShell, SQL, Terraform/HCL, Protocol Buffers, PHP, Elixir, Haskell, Dart, Lua, Zig and Clojure), whichever IDE plugin opens it, plus Markdown and YAML.

---

## Status bar

The **LID Check Summary** widget on the right of the status bar shows the result of the server's last full check, the same findings `lidc check` reports: `LID: 2 errors, 2 warnings`, or `LID ✓` when there are none. It changes when you save, not while you type, so it says whether the files on disk pass. A project that fails to load shows `LID: load error`, with the error in the tooltip. Click it to list the files with findings; choosing one opens it with its diagnostics. The language server starts when the project opens, so the count is there before you open a file. Hide the widget from the status bar's context menu.

---

## Intent Navigator

The **LID Navigator** panel appears automatically on the right side of the IDE for any LID project. It is the same page as the VS Code Intent Navigator.

The Navigator gets the graph from the language server and sends every edit to it, so it needs `lid-lsp` running; opening the panel starts the server if it is not running. With a `lid.serverPath` that points at an older `lid-lsp`, the panel says "This lid-lsp does not support the Navigator; update it or clear lid.serverPath" instead of the graph. A project that fails to load shows the load error in place of the graph.

- **Single-click** a segment node → read-only detail panel (status, specs, dependencies, next/drift prose)
- **Double-click** a segment node → edit mode: update status, cycle spec status, edit next/drift, remove connections
- **Right-click** a segment node → open its arrow doc, spec file, LLD or decision doc (each entry only when the file exists), or copy the segment ID
- **`+ Segment`** button → add a new segment via overlay form; scaffolds the `index.yaml` entry, the arrow doc stub and the intent files (`*-specs.md` with `prefix:` frontmatter, `*-design.md`), without overwriting files that exist; the Spec Prefix field is pre-filled with the uppercased segment ID and updates live as you type it (clear it to let the server derive the prefix from the segment's path)
- **`+ Add spec`** → append a spec line to the segment's spec file directly from the panel
- Edits follow `lidc`'s rules: the server checks IDs, statuses and the spec prefix, and a rejected edit shows its reason in the banner above the panel. `index.yaml` keeps its comments and formatting; removing a `blocks` connection also removes the matching `blockedBy` entry.
- Live-reloads whenever the server reloads the project — after a Navigator edit, a save, or a change on disk by another tool such as an MCP agent (IntelliJ picks up an external change when it refreshes the file, for example when the IDE regains focus)

---

## Actions

| Action | Location |
|--------|----------|
| **Initialize LID Project** | **Tools → Initialize LID Project** — scaffolds `docs/arrows/index.yaml`, a first arrow doc stub, and `docs/intent/` files for the first segment |

---

## Settings

| Setting | Default | Description |
|---------|---------|-------------|
| `lid.serverPath` | *(bundled)* | Path to the `lid-lsp` binary, set in **Settings → Tools → LID**. Empty means the bundled binary, then `lid-lsp` on `PATH`. **Initialize LID Project** runs the `lidc` beside it, else `lidc` on `PATH`. Changing it restarts the server. |

---

## Plugin signing (for maintainers)

Releasing to the JetBrains Marketplace requires a signed plugin. Generate the key pair once and store the output as GitHub repository secrets.

### Generate the key pair

```sh
# 1. Generate an RSA private key (encrypted)
openssl genpkey -aes-256-cbc -algorithm RSA \
  -out private_encrypted.pem -pkeyopt rsa_keygen_bits:4096

# 2. Strip the passphrase (or keep it and set PRIVATE_KEY_PASSWORD)
openssl rsa -in private_encrypted.pem -out private.pem

# 3. Generate a self-signed certificate (10-year validity)
openssl req -key private.pem -new -x509 -days 3650 -out chain.crt
```

### Set GitHub repository secrets

Go to **Settings → Secrets and variables → Actions** and add:

| Secret | Value |
|--------|-------|
| `JETBRAINS_MARKETPLACE_TOKEN` | Token from [plugins.jetbrains.com](https://plugins.jetbrains.com) → your account → Tokens |
| `CERTIFICATE_CHAIN` | Contents of `chain.crt` |
| `PRIVATE_KEY` | Contents of `private.pem` |
| `PRIVATE_KEY_PASSWORD` | Passphrase (empty string if stripped in step 2) |

Pushing a `v*` tag triggers the release pipeline, which builds a fat-bundle plugin (all four platform `lid-lsp` binaries in one zip), signs it, and publishes it to the Marketplace automatically.
