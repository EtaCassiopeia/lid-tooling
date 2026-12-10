# LID plugin for Orca

Adds [Linked-Intent Development](https://etacassiopeia.github.io/lid-tooling/) to
[Orca](https://github.com/stablyai/orca):

- the [`lid-mcp`](https://etacassiopeia.github.io/lid-tooling/mcp/) server, offered to every agent Orca launches;
- an **Intent Navigator** panel with the arrow graph of the focused workspace, and its edit mode;
- a status bar item with the `lidc check` result.

The panel and the status item come from `lid-lsp`, which the plugin runs for the focused workspace.
`lid-mcp`, `lid-lsp` and `lidc` must be on `PATH` (`brew install lid-tooling`, or
`install.sh --mcp --lsp`).

```sh
git clone https://github.com/EtaCassiopeia/lid-tooling
orca plugin install "$PWD/lid-tooling/extensions/orca"
```

Orca answers with what the plugin adds and asks for, and an approval fingerprint; re-run the
command with `--approve <fingerprint>`. The plugin runs a worker (to run `lid-lsp`) and asks for `workspace:read`, `workspace:write` (to open files in the editor),
`terminal:send` (to open a terminal running `lidc check`, replacing the one it opened before) and `agent:read`
(to re-check when an agent finishes a turn). See the
[documentation](https://etacassiopeia.github.io/lid-tooling/orca/) for details and for what does
not work in Orca.

## Develop

The Navigator is the shared page in `../navigator-ui`; `src/` here is the worker and the panel's
bridge script.

```sh
npm ci              # once
npm run build       # builds ../navigator-ui, then writes dist/, which is committed — rebuild after any source change
npm test            # orca plugin test
npm run typecheck
npm run validate    # orca plugin validate
```
