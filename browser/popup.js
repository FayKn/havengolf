const form = document.querySelector("form");
const address = document.querySelector("#address");
const refresh = document.querySelector("#refresh");
const disconnect = document.querySelector("#disconnect");
const status = document.querySelector("#status");

async function showPairing() {
  const { pairing } = await chrome.storage.session.get("pairing");
  form.hidden = Boolean(pairing);
  refresh.hidden = !pairing;
  disconnect.hidden = !pairing;
}
showPairing();

async function send(message) {
  try {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    const result = await chrome.runtime.sendMessage({ ...message, tabId: tab?.id });
    status.textContent = result?.message || "HavenGolf did not respond.";
    await showPairing();
  } catch {
    status.textContent = "The browser companion could not complete the request.";
  }
}

form.addEventListener("submit", async event => {
  event.preventDefault();
  const value = address.value.trim();
  address.value = "";
  await send({ type: "pair", address: value });
});
refresh.addEventListener("click", () => send({ type: "refresh" }));
disconnect.addEventListener("click", () => send({ type: "disconnect" }));
