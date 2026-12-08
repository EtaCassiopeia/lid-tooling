---
title: Orca Plugin
nav_order: 4.5
---

# Orca Plugin

{: .no_toc }

## Table of contents
{: .no_toc .text-delta }

1. TOC
{:toc}

---

[Orca](https://github.com/stablyai/orca) runs coding agents side by side in git worktrees. The LID plugin offers the [`lid-mcp` server]({{ site.baseurl }}/mcp) to every agent Orca launches, so Claude Code, Codex and the others get the LID tools without per-agent configuration.

The plugin is a manifest only (`extensions/orca/orca-plugin.json`). It runs no code of its own and asks for no capabilities.

---

## Install

Requires Orca 1.4.276 or later.

1. Install `lid-mcp` and make sure it is on `PATH` — see [Installation]({{ site.baseurl }}/installation#cli--mcp-server). Orca does not check that the command exists: with `lid-mcp` missing, the server is still listed and agents simply fail to start it.

2. Install the plugin from a checkout:

   ```sh
   git clone https://github.com/EtaCassiopeia/lid-tooling
   orca plugin install "$PWD/lid-tooling/extensions/orca"
   ```

   Orca prints what the plugin adds (`mcpServers "lid"`) and an approval fingerprint. Re-run with `--approve <fingerprint>` to enable it.

3. Check it: `orca mcp list` shows `lid`, and **Settings → MCP servers** lists it under **From plugins**. New workspaces get it by default.

`orca plugin install EtaCassiopeia/lid-tooling` does not work: Orca expects `orca-plugin.json` at the root of the repository it clones, and a tree URL is read as a branch name. Installing by id needs a catalog entry, which can point at a subdirectory.

---

## What works

| Feature | In Orca |
|---------|---------|
| `lid-mcp` tools for agents | Yes — all 13 tools, for every agent Orca launches |
| `lidc check` | From a terminal pane, as anywhere else |
| Diagnostics, hover, go-to-definition, references, rename, completion | No |
| Highlighting of `@spec` citations and EARS spec lines | No |
| Intent Navigator | Not yet |

Why the gaps:

- **Language features.** Orca's plugin manifest has no language-server contribution point, so `lid-lsp` cannot be attached to its editor.
- **Highlighting.** The VS Code grammars are injections into Markdown and source files. Orca registers a whole language per grammar, chosen by file suffix, and files it opens as Markdown, TypeScript, JavaScript, JSON, CSS or HTML keep Orca's own language whatever a plugin claims.

In Orca most edits are made by agents, and they get the full checker through MCP: an agent can run `lid_check` after a change and fix what it reports.

---

## Develop

```sh
orca plugin validate extensions/orca     # the check CI runs
orca plugin inspect extensions/orca      # what it contributes, and its content hash
orca plugin dev load extensions/orca     # load the folder into a running Orca
```

CI runs `orca plugin validate` with the CLI from a pinned Orca release (`ORCA_VERSION` in `.github/workflows/ci.yml`). Bump the version and its checksum together when the manifest starts using a newer field.
