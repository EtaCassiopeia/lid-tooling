(() => {
  // src/panel/bridge.ts
  function reason(error) {
    return error instanceof Error ? error.message : String(error);
  }
  function install(globals, makeEvent = (data) => new MessageEvent("message", { data })) {
    const plugin = globals.orca?.plugin;
    const deliver = (data) => {
      globals.dispatchEvent(makeEvent(data));
    };
    if (plugin === void 0) {
      return;
    }
    globals.__lidPostMessage = (message) => {
      plugin.request("navigator.bridge", JSON.parse(JSON.stringify(message))).then(
        (reply) => {
          if (reply !== null && reply !== void 0) deliver(reply);
        },
        (error) => {
          if (message.type === "lsp") deliver({ type: "lspError", id: message.id, message: reason(error) });
          else if (message.type === "ready") deliver({ type: "serverUnavailable", message: reason(error) });
        }
      );
    };
    plugin.on("navigator.changed", deliver);
  }

  // src/panel/entry.ts
  install(globalThis);
})();
