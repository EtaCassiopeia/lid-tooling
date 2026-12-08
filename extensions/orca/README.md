# LID plugin for Orca

Adds [Linked-Intent Development](https://etacassiopeia.github.io/lid-tooling) to
[Orca](https://github.com/stablyai/orca):

- the [`lid-mcp`](https://etacassiopeia.github.io/lid-tooling/mcp) server, offered to every agent Orca launches;
- an **Intent Navigator** panel with the arrow graph of the focused workspace (read-only);
- a status bar item with the `lidc check` result.

`lid-mcp` and `lidc` must be on `PATH` (`brew install lid-tooling`, or `install.sh --mcp`).

```sh
git clone https://github.com/EtaCassiopeia/lid-tooling
orca plugin install "$PWD/lid-tooling/extensions/orca"
```

Orca answers with what the plugin adds and asks for, and an approval fingerprint; re-run the
command with `--approve <fingerprint>`. The plugin runs a worker (to read the project and run
`lidc`) and asks for `workspace:read`, `workspace:write` (to open files in the editor) and
`terminal:send` (to open a terminal running `lidc check`, replacing the one it opened before). See the
[documentation](https://etacassiopeia.github.io/lid-tooling/orca) for details and for what does
not work in Orca.

## Develop

The Navigator is shared with the VS Code extension; `src/` here is only the worker. It builds
with the VS Code extension's toolchain, so run `npm ci` in `../vscode` first.

```sh
npm run build       # writes dist/, which is committed — rebuild after any source change
npm test            # orca plugin test
npm run typecheck
npm run validate    # orca plugin validate
```
