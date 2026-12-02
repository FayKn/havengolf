importScripts("managed.js");

const launch = "https://canvas.hu.nl/accounts/1/external_tools/1134";
const portflowOrigins = new Set(["https://portfolio.drieam.app", "https://app.portflow.app"]);
const launchPath = url => typeof url === "string" && url.split(/[?#]/)[0].replace(/\/$/, "") === launch;
const previewLimit = 700000;
const sessionRequests = new Map();
const profileRequests = {
  urls: [...portflowOrigins].map(origin => origin + "/api/v1/users/current*"),
  types: ["xmlhttprequest"],
};
let previous = Promise.resolve();
let channel;

async function browserCommand(tabId, callback) {
  const target = { tabId };
  await chrome.debugger.attach(target, "1.3");
  try {
    return await callback((method, params) => chrome.debugger.sendCommand(target, method, params));
  } finally {
    await chrome.debugger.detach(target).catch(() => {});
  }
}

async function renderPreview(pairing, frameId, clip) {
  if (!clip || ![clip.x, clip.y, clip.width, clip.height].every(Number.isFinite) ||
      clip.x < 0 || clip.y < 0 || clip.width < 1 || clip.height < 1) return null;
  return browserCommand(pairing.tabId, async send => {
    const { result } = await send("Runtime.evaluate", {
      expression: `(() => {
        const frames = [...document.querySelectorAll("iframe")].filter(frame =>
          /portflow/i.test(frame.title + " " + frame.src) ||
          frame.name === document.querySelector("form[target][action*='drieam.app']")?.target);
        const frame = frames.length === 1 ? frames[0] :
          document.querySelectorAll("iframe").length === 1 ? document.querySelector("iframe") : null;
        const rect = frame?.getBoundingClientRect();
        return {
          viewportWidth: innerWidth, viewportHeight: innerHeight, scrollX, scrollY,
          frame: rect && { x: rect.x + frame.clientLeft, y: rect.y + frame.clientTop,
            width: frame.clientWidth, height: frame.clientHeight }
        };
      })()`,
      returnByValue: true,
    });
    const view = result.value;
    const frame = frameId === 0
      ? { x: 0, y: 0, width: view.viewportWidth, height: view.viewportHeight }
      : view.frame;
    if (!frame) return null;
    const left = Math.max(0, frame.x + clip.x);
    const top = Math.max(0, frame.y + clip.y);
    const width = Math.floor(Math.min(clip.width, frame.width - clip.x, view.viewportWidth - left, 1200));
    const height = Math.floor(Math.min(clip.height, frame.height - clip.y, view.viewportHeight - top, 960));
    if (width < 2 || height < 2) return null;
    const { data } = await send("Page.captureScreenshot", {
      format: "jpeg", quality: 85, fromSurface: true, captureBeyondViewport: false,
      clip: { x: left + view.scrollX, y: top + view.scrollY, width, height, scale: 1 },
    });
    return data?.length <= previewLimit ? data : null;
  });
}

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
      if (command.kind === "close_sign_in_tab") {
        if (pairing.managed && !pairing.background && launchPath((await chrome.tabs.get(pairing.tabId)).url)) {
          await chrome.tabs.remove(pairing.tabId);
        }
        return;
      }
      if (command.kind === "show_browser") {
        if (pairing.background) return;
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

// Read the Portflow credential at the extension boundary. The page never publishes it.
chrome.webRequest.onSendHeaders.addListener(event => {
  const { origin, pathname } = new URL(event.url);
  if (event.tabId < 0 || event.frameId === 0 || event.method !== "GET" || event.initiator !== origin ||
      pathname !== "/api/v1/users/current") return;
  const header = name => event.requestHeaders.find(header => header.name.toLowerCase() === name)?.value;
  const authorization = header("authorization");
  const csrf = header("x-csrf-token");
  if (!authorization || authorization.length > 8192 || !/^Bearer [!-~]+$/.test(authorization) ||
      (csrf?.length ?? 0) > 4096) return;
  const pairing = chrome.storage.session.get("pairing").then(({ pairing }) => {
    if (pairing?.tabId !== event.tabId) return null;
    return { address: pairing.address, origin, authorization, csrf };
  }).catch(() => null);
  sessionRequests.set(event.requestId, pairing);
}, profileRequests, ["requestHeaders", "extraHeaders"]);

chrome.webRequest.onCompleted.addListener(async event => {
  const started = sessionRequests.get(event.requestId);
  sessionRequests.delete(event.requestId);
  if (!started || event.statusCode !== 200) return;
  const session = await started;
  const { pairing } = await chrome.storage.session.get("pairing");
  if (!session || pairing?.address !== session.address || pairing.tabId !== event.tabId) return;
  const { origin, authorization, csrf } = session;
  await post(pairing, { kind: "portflow_session", origin, authorization, csrf }).catch(() => {});
}, profileRequests);

for (const listener of [chrome.webRequest.onErrorOccurred, chrome.webRequest.onBeforeRedirect]) {
  listener.addListener(({ requestId }) => sessionRequests.delete(requestId), profileRequests);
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
  const pairing = { address, tabId: sender.tab.id, managed: true, background: Boolean(globalThis.havengolfWindowless) };
  const response = await post(pairing, { kind: "hello", protocol: 5, managed_browser: true });
  if (response.status === 426) return { message: "This browser companion is out of date. Restart sign-in from the current HavenGolf app." };
  if (response.status !== 204) return { message: "HavenGolf could not pair. Check Portflow connection in the app." };
  closeChannel();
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
      const response = await post(next, { kind: "hello", protocol: 5 });
      if (!response.ok) return { message: "Pairing expired. Start a new connection in HavenGolf." };
      closeChannel();
      await chrome.storage.session.set({ pairing: next });
      const replayed = await chrome.tabs.sendMessage(tab.id, { type: "portflow_replay" }).catch(() => undefined);
      return { message: replayed?.ready ?
        "Portflow session shared with HavenGolf. Refresh Portflow to enable browsing after closing this tab." :
        "Paired. Choose Refresh Portflow if your portfolio doesn’t appear in HavenGolf." };
    }
    if (message.type === "refresh" && pairing?.tabId === tab.id) {
      try {
        const response = await post(pairing, { kind: "hello", protocol: 5 });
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
  if (data.kind === "portflow_preview") {
    const { text, image, clip } = data.capture;
    const rendered = !image && pairing.managed &&
      await renderPreview(pairing, sender.frameId, clip).catch(() => null);
    if (image || rendered || text) {
      data.capture = { text, image: image || rendered || null };
    } else {
      await post(pairing, { kind: "portflow_media_error", request_id: data.request_id, reason: "preview" });
      return {};
    }
  }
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
  try { await post(pairing, { kind: "browser_tab_closed" }); } catch { /* desktop closed */ }
});

chrome.tabs.onUpdated.addListener(async (tabId, change) => {
  if (!change.url || launchPath(change.url)) return;
  const { pairing } = await chrome.storage.session.get("pairing");
  if (pairing?.tabId !== tabId) return;
  closeChannel();
  try { await post(pairing, { kind: "portflow_unavailable" }); } catch { /* desktop closed */ }
});

if (globalThis.havengolfWindowless) {
  chrome.webNavigation.onErrorOccurred.addListener(async ({ tabId, frameId, error }) => {
    if (frameId !== 0 || !error.endsWith("ERR_BLOCKED_BY_CLIENT")) return;
    const { pairing } = await chrome.storage.session.get("pairing");
    if (pairing?.tabId !== tabId) return;
    await post(pairing, { kind: "browser_sign_in_required" }).catch(() => {});
    await chrome.tabs.remove(tabId).catch(() => {});
  });
}
