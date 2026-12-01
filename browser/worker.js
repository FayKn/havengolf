importScripts("managed.js");

const launch = "https://canvas.hu.nl/accounts/1/external_tools/1134";
const portflowOrigins = new Set(["https://portfolio.drieam.app", "https://app.portflow.app"]);
const launchPath = url => typeof url === "string" && url.split(/[?#]/)[0] === launch;
let previous = Promise.resolve();
let channel;

function closeChannel() {
  const prior = channel;
  channel = undefined;
  if (prior) {
    clearInterval(prior.ping);
    prior.socket.close();
  }
}

function openChannel(pairing, frame, attempt = 0) {
  if (channel?.address === pairing.address && channel.documentId === frame.documentId &&
      channel.frameId === frame.frameId) return;
  closeChannel();
  const socket = new WebSocket(pairing.address.replace(/^http:/, "ws:") + "/events");
  const connection = { address: pairing.address, documentId: frame.documentId, frameId: frame.frameId, socket };
  channel = connection;
  socket.onopen = () => {
    connection.ping = setInterval(() => {
      if (socket.readyState === WebSocket.OPEN) socket.send("ping");
    }, 19000);
  };
  socket.onmessage = async event => {
    if (channel !== connection || typeof event.data !== "string") return;
    let command;
    try { command = JSON.parse(event.data); } catch { return; }
    try {
      if (command.kind === "show_browser") {
        const tab = await chrome.tabs.get(pairing.tabId);
        await chrome.windows.update(tab.windowId, { state: "normal", focused: true });
        await chrome.tabs.update(tab.id, { active: true });
        return;
      }
      if (command.kind === "upload") {
        const response = await fetch(pairing.address + "/upload/" + command.request_id, {
          credentials: "omit", redirect: "error", signal: AbortSignal.timeout(6000),
        });
        if (!response.ok) throw new Error("Missing file");
        const bytes = new Uint8Array(await response.arrayBuffer());
        if (bytes.length > 10 * 1024 * 1024) throw new Error("File too large");
        const chunks = [];
        for (let i = 0; i < bytes.length; i += 0x8000) {
          chunks.push(String.fromCharCode(...bytes.subarray(i, i + 0x8000)));
        }
        command.file = btoa(chunks.join(""));
      }
      await chrome.tabs.sendMessage(pairing.tabId, { type: "portflow_command", command },
        frame.documentId ? { documentId: frame.documentId } : { frameId: frame.frameId });
    } catch {
      const kind = command.kind === "read" ? "portflow_evidence_error" : "portflow_media_error";
      const { request_id, portfolio_id, collection_id } = command;
      if (request_id) {
        await post(pairing, { kind, request_id, portfolio_id, collection_id, reason: "session" }).catch(() => {});
      }
    }
  };
  socket.onclose = () => {
    if (channel !== connection) return;
    closeChannel();
    if (attempt < 2) {
      setTimeout(async () => {
        const { pairing: current } = await chrome.storage.session.get("pairing");
        if (!channel && current?.address === pairing.address &&
            current.documentId === frame.documentId && current.frameId === frame.frameId) {
          openChannel(pairing, frame, attempt + 1);
        }
      }, 1200);
    }
  };
}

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
  const pairing = { address, tabId: sender.tab.id, managed: true };
  const response = await post(pairing, { kind: "hello", protocol: 3 });
  if (response.status !== 204) return { message: "This sign-in attempt expired. Start a new one in HavenGolf." };
  closeChannel();
  await chrome.storage.session.set({ pairing });
  return { proceed: true };
}

async function putBrowserInBackground(pairing) {
  if (!pairing.managed || pairing.backgrounded) return;
  pairing.backgrounded = true;
  await chrome.storage.session.set({ pairing });
  try {
    // Moving the live tab out closes the original sign-in window when it was
    // its only tab. The authenticated Portflow document keeps running.
    await chrome.windows.create({ tabId: pairing.tabId, state: "minimized" });
  } catch {
    const tab = await chrome.tabs.get(pairing.tabId).catch(() => null);
    if (tab) await chrome.windows.update(tab.windowId, { state: "minimized" }).catch(() => {});
  }
}

async function handle(message, sender) {
  if (message.type === "managed_launch") return managedPair(sender);
  const { pairing } = await chrome.storage.session.get("pairing");
  if (sender.url === chrome.runtime.getURL("popup.html")) {
    if (message.type === "disconnect") {
      if (pairing) {
        try { await post(pairing, { kind: "disconnect" }); } catch { /* desktop closed */ }
      }
      closeChannel();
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
      const response = await post(next, { kind: "hello", protocol: 3 });
      if (!response.ok) return { message: "Pairing expired. Start a new connection in HavenGolf." };
      closeChannel();
      await chrome.storage.session.set({ pairing: next });
      await chrome.tabs.reload(tab.id);
      return { message: "Paired. Sign in if Canvas prompts you." };
    }
    if (message.type === "refresh" && pairing?.tabId === tab.id) {
      try {
        const response = await post(pairing, { kind: "hello", protocol: 3 });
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
  if (message.type !== "sync" || !portflowOrigins.has(frameOrigin)) return {};
  const data = message.payload;
  const allowed = ["portflow_profile", "portflow_collections", "portflow_collection",
    "portflow_evidence", "portflow_evidence_error", "portflow_unavailable",
    "portflow_uploaded", "portflow_preview", "portflow_media_error"];
  if (!allowed.includes(data?.kind)) return {};
  const isResult = ["portflow_evidence", "portflow_evidence_error", "portflow_uploaded",
    "portflow_preview", "portflow_media_error"].includes(data.kind);
  if (isResult && (pairing.frameId !== sender.frameId || pairing.documentId !== sender.documentId)) return {};
  if (!isResult && data.kind !== "portflow_unavailable") {
    if (pairing.frameId !== sender.frameId || pairing.documentId !== sender.documentId) {
      pairing.frameId = sender.frameId;
      pairing.documentId = sender.documentId;
      await chrome.storage.session.set({ pairing });
    }
    openChannel(pairing, sender);
  }
  const response = await post(pairing, data);
  if (response.status === 401) {
    closeChannel();
    await chrome.storage.session.remove("pairing");
  }
  if (response.ok && data.kind === "portflow_profile") await putBrowserInBackground(pairing);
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
  closeChannel();
  await chrome.storage.session.remove("pairing");
  try { await post(pairing, { kind: "disconnect" }); } catch { /* desktop closed */ }
});

chrome.tabs.onUpdated.addListener(async (tabId, change) => {
  if (!change.url || launchPath(change.url)) return;
  const { pairing } = await chrome.storage.session.get("pairing");
  if (pairing?.tabId !== tabId) return;
  closeChannel();
  try { await post(pairing, { kind: "portflow_unavailable" }); } catch { /* desktop closed */ }
});
