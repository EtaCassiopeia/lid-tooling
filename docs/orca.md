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

[Orca](https://github.com/stablyai/orca) runs coding agents side by side in git worktrees. The LID plugin adds three things to it:

- the [`lid-mcp` server]({{ site.baseurl }}/mcp), offered to every agent Orca launches, so Claude Code, Codex and the others get the LID tools without per-agent configuration;
- an **Intent Navigator** panel: the arrow graph of the focused workspace, with the same editing as in the IDEs;
- a **status bar item** with the result of `lidc check`.

The panel and the status item come from `lid-lsp`, which the plugin runs for the focused workspace.

---

## Install

Requires Orca 1.4.276 or later.

1. Install `lid-mcp`, `lid-lsp` and `lidc` and make sure all three are on `PATH` — see [Installation]({{ site.baseurl }}/installation#cli--mcp-server) (`brew install lid-tooling` installs them all, as does `install.sh --mcp --lsp`). Orca does not check that `lid-mcp` exists: with it missing, the server is still listed and agents simply fail to start it. A missing `lid-lsp` shows as **LID: lid-lsp not found** in the status bar, and the panel says how to install it. `lidc` is only used by the terminal the status item opens.

2. Install the plugin from a checkout:

   ```sh
   git clone https://github.com/EtaCassiopeia/lid-tooling
   orca plugin install "$PWD/lid-tooling/extensions/orca"
   ```

   Orca prints what the plugin adds and asks for, with an approval fingerprint. Re-run with `--approve <fingerprint>` to enable it. No build step is needed: the built plugin is committed under `extensions/orca/dist/`.

3. Check it: `orca mcp list` shows `lid`, **Settings → MCP servers** lists it under **From plugins**, and the **Intent Navigator** panel and the **LID** status item appear in a LID workspace.

`orca plugin install EtaCassiopeia/lid-tooling` does not work: Orca expects `orca-plugin.json` at the root of the repository it clones, and a tree URL is read as a branch name. Installing by id needs a catalog entry, which can point at a subdirectory.

### What the plugin is allowed to do

The Navigator and the status item need code, so the plugin runs a worker: a Node process with your user account's access, like any `trusted-worker` plugin. It asks for four capabilities:

| Capability | Used for |
|------------|----------|
| `workspace:read` | Finding the focused workspace and its folder, and whether the `lidc check` terminal is still open |
| `workspace:write` | Opening a spec or arrow file in Orca's editor, and focusing the `lidc check` terminal |
| `terminal:send` | Opening a terminal that runs `lidc check` when you press the status item, and closing the one it opened before |
| `agent:read` | Re-running the check when an agent finishes a turn or stops to ask for input |

The worker runs `lid-lsp` in the workspace folder and watches `docs/arrows/` and `docs/intent/`. Edits made in the Navigator are carried out by `lid-lsp`, which writes `index.yaml` and spec files directly, as it does for VS Code and IntelliJ. The capabilities above do not cover those writes: a `trusted-worker` plugin already has your user account's file access.

---

## Intent Navigator

Open the **Intent Navigator** panel in a workspace that has `docs/arrows/index.yaml`. It is the same page as in [VS Code]({{ site.baseurl }}/vscode) and IntelliJ, and gets its graph and every edit from `lid-lsp`: segments coloured by status, `blocks` and child edges, spec counts, filters by status and cluster, search, a side panel with a segment's specs and documents, and its edit mode (add a segment or a spec, update a segment's status and fields, cycle a spec's status, remove a connection). Clicking a document or a spec opens the file in Orca's editor.

The graph follows the focused workspace and redraws when `index.yaml` or anything under `docs/intent/` changes.

If `lid-lsp` is missing, is too old to serve the Navigator, or exits, the panel says so instead of drawing a graph. Reopening the panel starts it again.

Differences from VS Code:

- **Specs open at the top of their file.** Orca's `editor.open` takes no line number.
- **Local workspaces only.** For a workspace on an SSH host the panel says so instead of drawing a graph, because the worker reads files on the computer Orca runs on.

---

## Check status

The status item shows the result of the full check `lid-lsp` runs each time it loads the focused workspace, the same check as `lidc check`:

| Item | Meaning |
|------|---------|
| **LID** (green) | No findings |
| **LID: 2 errors, 1 warning** | Finding counts by severity |
| **LID: lid-lsp not found** | `lid-lsp` is not on the `PATH` Orca was started with |
| **LID: lid-lsp too old** | The `lid-lsp` on `PATH` does not serve the Navigator; update lid-tooling |
| **LID: check failed** | The project does not load, or `lid-lsp` could not start or exited; the tooltip says why |

The check re-runs (the plugin tells `lid-lsp` to reload) when a file is saved in Orca's editor, when an agent in a terminal finishes a tool call, when any agent (terminal or chat) finishes a turn or stops to ask for input, when a watched LID file changes, and when you switch workspace. Changes made outside Orca, in another editor or by `git checkout`, show up at the next of these, or when you press the item. Saves are never held up or altered by it. Pressing the item opens a terminal running `lidc check`, which lists the findings, and focuses it. Pressing it again in the same workspace closes the `lidc check` terminal the plugin opened there before, so there is one such tab per workspace. A terminal you opened yourself is never closed. After Orca restarts the plugin, the next press opens a new tab without closing the old one. The item is hidden in workspaces that are not LID projects.

---

## What works

| Feature | In Orca |
|---------|---------|
| `lid-mcp` tools for agents | Yes — every tool, for every agent Orca launches |
| Intent Navigator | Yes, with editing |
| `lidc check` result | Status bar item; details in a terminal |
| Diagnostics, hover, go-to-definition, references, rename, completion | No |
| Highlighting of `@spec` citations and EARS spec lines | No |

Why the gaps:

- **Language features.** Orca's plugin manifest has no language-server contribution point, so `lid-lsp` cannot be attached to its editor: the plugin runs it only for the Navigator and the status item. Findings therefore appear as a count, not as squiggles in the file.
- **Highlighting.** The VS Code grammars are injections into Markdown and source files. Orca registers a whole language per grammar, chosen by file suffix, and files it opens as Markdown, TypeScript, JavaScript, JSON, CSS or HTML keep Orca's own language whatever a plugin claims.

In Orca most edits are made by agents, and they get the full checker through MCP: an agent can run `lid_check` after a change and fix what it reports.

---

## Develop

The panel is the shared Navigator page in `extensions/navigator-ui`, the one VS Code and IntelliJ host. `extensions/orca/src/` holds the worker (`core.ts`; `server.ts` and `rpc.ts`, a small LSP client for `lid-lsp`) and the panel's bridge script (`panel/`), which hands the page's messages to the worker. The plugin has its own build toolchain.

```sh
cd extensions/orca
npm ci                                   # once: esbuild, TypeScript
npm run build                            # builds ../navigator-ui, then writes dist/ — commit the result
npm test                                 # orca plugin test: the worker against Orca's mock host
npm run typecheck
orca plugin validate .                   # manifest check
orca plugin dev load .                   # load the folder into a running Orca
orca plugin shot local.lid --panel navigator --out /tmp/navigator.png
```

`dist/` is committed so that installing needs no build. Any change under `extensions/orca/src/` or under `extensions/navigator-ui/src/` needs `npm run build`; CI rebuilds and fails when `dist/` differs.

CI also runs the tests, the type check and `orca plugin validate` with the CLI from a pinned Orca release (`ORCA_VERSION` in `.github/workflows/ci.yml`). Bump the version and its checksum together when the manifest starts using a newer field.
