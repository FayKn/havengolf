let polling = false;

async function poll() {
  try {
    const result = await chrome.runtime.sendMessage({ type: "command" });
    if (result?.command) {
      window.postMessage({
        source: "havengolf-load-portflow-evidence",
        command: result.command,
      }, location.origin);
    }
  } catch { /* The desktop session may have ended. */ }
}

window.addEventListener("message", event => {
  if (event.source !== window || event.origin !== location.origin ||
      event.data?.source !== "havengolf-portflow-read" || !event.data.payload) return;

  chrome.runtime.sendMessage({ type: "sync", payload: event.data.payload }).then(result => {
    if (result?.ok && event.data.payload.kind === "portflow_collections" && !polling) {
      polling = true;
      setInterval(poll, 1200);
    }
  }).catch(() => {});
});
