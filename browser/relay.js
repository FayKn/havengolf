chrome.runtime.onMessage.addListener((message, sender) => {
  if (sender.id !== chrome.runtime.id || message.type !== "portflow_command" || message.command?.kind !== "read") return;
  window.postMessage({
    source: "havengolf-load-portflow-evidence",
    command: message.command,
  }, location.origin);
});

window.addEventListener("message", event => {
  if (event.source !== window || event.origin !== location.origin ||
      event.data?.source !== "havengolf-portflow-read" || !event.data.payload) return;
  chrome.runtime.sendMessage({ type: "sync", payload: event.data.payload }).catch(() => {});
});
