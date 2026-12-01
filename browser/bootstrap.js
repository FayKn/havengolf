(() => {
  const match = location.pathname.match(/^\/launch\/([0-9a-f]{32})\/([0-9a-f]{64})$/);
  if (!match || location.hostname !== "127.0.0.1" || !document.querySelector("#havengolf-launch")) return;
  chrome.runtime.sendMessage({ type: "managed_launch" }).then(result => {
    if (result?.proceed) {
      location.replace("https://canvas.hu.nl/accounts/1/external_tools/1134");
      return;
    }
    if (result?.message) document.querySelector("#status").textContent = result.message;
  }).catch(() => {
    document.querySelector("#status").textContent = "The sign-in window could not connect. Retry in HavenGolf.";
  });
})();
