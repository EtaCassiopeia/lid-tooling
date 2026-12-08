# LID plugin for Orca

Offers the [`lid-mcp`](https://etacassiopeia.github.io/lid-tooling/mcp) server to every agent
[Orca](https://github.com/stablyai/orca) launches. The plugin is a manifest only: it runs no code
of its own and asks for no capabilities.

`lid-mcp` must be on `PATH` (`brew install lid-tooling`, or `install.sh --mcp`). Orca does not
check that the command exists, so install it first.

```sh
git clone https://github.com/EtaCassiopeia/lid-tooling
orca plugin install "$PWD/lid-tooling/extensions/orca"
```

Orca answers with what the plugin adds and an approval fingerprint; re-run the command with
`--approve <fingerprint>`. See the [documentation](https://etacassiopeia.github.io/lid-tooling/orca)
for what works in Orca and what does not.

Validate the manifest with `orca plugin validate extensions/orca`.
