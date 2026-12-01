importScripts("managed.js");

const launch = "https://canvas.hu.nl/accounts/1/external_tools/1134";
const portflowOrigins = new Set(["https://portfolio.drieam.app", "https://app.portflow.app"]);
const launchPath = url => typeof url === "string" && url.split(/[?#]/)[0] === launch;
let previous = Promise.resolve();

async function post(pairing, data) {
  return fetch(pairing.address, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    credentials: "omit",
    redirect: "error",
    body: JSON.stringify(data),
    signal: AbortSignal.timeout(5000),
  });
}

async function managedPair(sender) {
  const localKey = globalThis.havengolfManagedKey;
  if (!localKey || sender.frameId !== 0 || typeof sender.tab?.id !== "number") return {};
  const page = new URL(sender.url);
  const match = page.pathname.match(/^\/launch\/([0-9a-f]{32})\/([0-9a-f]{64})$/);
  if (page.protocol !== "http:" || page.hostname !== "127.0.0.1" || !page.port || !match) return {};
  const [, session, proof] = match;
  const address = page.origin + "/sync/" + session;
  const text = new TextEncoder();
  const key = await crypto.subtle.importKey("raw", text.encode(localKey), { name: "HMAC", hash: "SHA-256" }, false, ["verify"]);
  const signature = Uint8Array.from(proof.match(/../g), byte => parseInt(byte, 16));
  if (!await crypto.subtle.verify("HMAC", key, signature, text.encode(address))) return {};
  const pairing = { address, tabId: sender.tab.id };
  const response = await post(pairing, { kind: "hello" });
  if (response.status !== 204) return { message: "This sign-in attempt expired. Start a new one in HavenGolf." };
  await chrome.storage.session.set({ pairing });
  return { proceed: true };
}

async function handle(message, sender) {
  if (message.type === "managed_launch") return managedPair(sender);
  const { pairing } = await chrome.storage.session.get("pairing");
  if (sender.url === chrome.runtime.getURL("popup.html")) {
    if (message.type === "disconnect") {
      if (pairing) {
        try { await post(pairing, { kind: "disconnect" }); } catch { /* desktop closed */ }
      }
      await chrome.storage.session.remove("pairing");
      return { message: "Disconnected." };
    }
    const tab = await chrome.tabs.get(message.tabId);
    if (!launchPath(tab.url)) return { message: "Open the HU Portflow launch tab first." };
    if (message.type === "pair") {
      const address = message.address;
      if (!/^http:\/\/127\.0\.0\.1:[1-9]\d{0,4}\/sync\/[0-9a-f]{32}$/.test(address)) {
        return { message: "Enter the pairing address from HavenGolf." };
      }
      const next = { address, tabId: tab.id };
      const response = await post(next, { kind: "hello" });
      if (!response.ok) return { message: "Pairing expired. Start a new connection in HavenGolf." };
      await chrome.storage.session.set({ pairing: next });
      await chrome.tabs.reload(tab.id);
      return { message: "Paired. Sign in if Canvas prompts you." };
    }
    if (message.type === "refresh" && pairing?.tabId === tab.id) {
      try {
        const response = await post(pairing, { kind: "hello" });
        if (!response.ok) throw new Error("Pairing expired");
      } catch {
        await chrome.storage.session.remove("pairing");
        return { message: "Pairing expired. Start a new connection in HavenGolf." };
      }
      await chrome.tabs.reload(tab.id);
      return { message: "Refreshing Canvas and Portflow." };
    }
    return { message: "Switch to the paired HU Portflow tab." };
  }

  if (!pairing || pairing.tabId !== sender.tab?.id || !launchPath(sender.tab.url)) return {};
  const frameOrigin = new URL(sender.url).origin;
  if (message.type === "canvas_ready") return { paired: launchPath(sender.url) };
  if (message.type === "command" && portflowOrigins.has(frameOrigin)
      && pairing.frameId === sender.frameId) {
    const response = await fetch(pairing.address + "/command", {
      method: "POST",
      credentials: "omit",
      redirect: "error",
      signal: AbortSignal.timeout(3000),
    });
    if (response.status === 401) await chrome.storage.session.remove("pairing");
    return { command: response.status === 200 ? await response.json() : undefined };
  }
  if (message.type !== "sync") return {};
  const data = message.payload;
  const fromCanvas = launchPath(sender.url) && ["canvas", "canvas_unavailable"].includes(data?.kind);
  const fromPortflow = portflowOrigins.has(frameOrigin)
    && ["portflow_profile", "portflow_collections", "portflow_collection", "portflow_evidence", "portflow_evidence_error", "portflow_unavailable"].includes(data?.kind);
  if (!fromCanvas && !fromPortflow) return {};
  if (fromPortflow && data.kind === "portflow_collections") {
    pairing.frameId = sender.frameId;
    await chrome.storage.session.set({ pairing });
  }
  const response = await post(pairing, data);
  if (response.status === 401) await chrome.storage.session.remove("pairing");
  return { ok: response.ok };
}

chrome.runtime.onMessage.addListener((message, sender, reply) => {
  // Preserve response order when Canvas and the embedded frame finish simultaneously.
  const next = previous.then(() => handle(message, sender));
  previous = next.then(() => {}, () => {});
  next.then(reply, () => reply({ message: "Could not reach HavenGolf. Check that the desktop app is pairing." }));
  return true;
});
chrome.tabs.onRemoved.addListener(async tabId => {
  const { pairing } = await chrome.storage.session.get("pairing");
  if (pairing?.tabId !== tabId) return;
  await chrome.storage.session.remove("pairing");
  try { await post(pairing, { kind: "disconnect" }); } catch { /* desktop closed */ }
});

chrome.tabs.onUpdated.addListener(async (tabId, change) => {
  if (!change.url || launchPath(change.url)) return;
  const { pairing } = await chrome.storage.session.get("pairing");
  if (pairing?.tabId !== tabId) return;
  try { await post(pairing, { kind: "canvas_unavailable" }); } catch { /* desktop closed */ }
});
