let profile;
let catalog;

chrome.runtime.onMessage.addListener((message, sender, reply) => {
  if (sender.id === chrome.runtime.id && message.type === "portflow_replay") {
    if (profile) {
      chrome.runtime.sendMessage({ type: "sync", payload: profile }).catch(() => {});
      if (catalog) chrome.runtime.sendMessage({ type: "sync", payload: catalog }).catch(() => {});
    }
    reply({ ready: Boolean(profile) });
    return;
  }
  if (sender.id !== chrome.runtime.id || message.type !== "portflow_command" || message.command?.kind !== "read") return;
  window.postMessage({
    source: "havengolf-load-portflow-evidence",
    command: message.command,
  }, location.origin);
});

window.addEventListener("message", event => {
  if (event.source !== window || event.origin !== location.origin ||
      event.data?.source !== "havengolf-portflow-read" || !event.data.payload) return;
  const { payload } = event.data;
  if (payload.kind === "portflow_profile") profile = payload;
  if (payload.kind === "portflow_collections" &&
      (!payload.partial || !catalog || catalog.partial || payload.portfolio_id !== catalog.portfolio_id)) {
    catalog = payload;
  }
  if (payload.kind === "portflow_unavailable") {
    profile = undefined;
    catalog = undefined;
  }
  chrome.runtime.sendMessage({ type: "sync", payload }).catch(() => {});
});
