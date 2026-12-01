(() => {
  const validId = /^[a-z0-9-]{1,80}$/i;
  const collectionPath = id => `/portfolio/collections/${id}`;
  const normalize = value => String(value ?? "").replace(/\s+/g, " ").trim();
  const pathname = () => location.pathname.replace(/\/$/, "");
  const atCollection = id => pathname() === collectionPath(id);
  const label = element => normalize(element.getAttribute("aria-label") || element.title || element.textContent);
  const visible = element => element.getClientRects().length > 0;
  const one = (scope, selector, test) => {
    const results = [...scope.querySelectorAll(selector)].filter(element => visible(element) && test(element));
    return results.length === 1 ? results[0] : null;
  };
  const button = (scope, labels) => one(scope, "button, [role=button], [role=menuitem]", element =>
    labels.includes(label(element)));
  const dialog = () => one(document, "[role=dialog], dialog[open]", () => true);

  function waitFor(probe, reason, timeout = 6500) {
    return new Promise((resolve, reject) => {
      const check = () => {
        let result;
        try { result = probe(); } catch { result = null; }
        if (result) {
          clearTimeout(timer);
          clearInterval(poll);
          observer.disconnect();
          resolve(result);
        }
      };
      const observer = new MutationObserver(check);
      observer.observe(document, { childList: true, subtree: true, attributes: true });
      const poll = setInterval(check, 250);
      const timer = setTimeout(() => {
        clearInterval(poll);
        observer.disconnect();
        reject(reason);
      }, timeout);
      check();
    });
  }

  async function activateCollection(command) {
    const { collection_id, collection_title } = command;
    if (atCollection(collection_id)) return;
    if (pathname() !== "/portfolio") {
      const home = one(document, 'main a[href="/portfolio"]', () => true) ??
        button(document, ["Portfolio"]);
      if (!home) throw "collection";
      home.click();
      await waitFor(() => pathname() === "/portfolio", "collection");
    }
    const card = await waitFor(() => one(document, "main button", element =>
      element.querySelector("strong") && normalize(element.textContent) === collection_title), "collection");
    card.click();
    await waitFor(() => atCollection(collection_id) &&
      one(document, "main h1", element => label(element) === collection_title), "collection");
  }

  async function upload(command) {
    await activateCollection(command);
    if (dialog()) throw "form";
    const menu = await waitFor(() => button(document, ["Bewijsopties toevoegen", "Add evidence options"]), "form");
    menu.click();
    const add = await waitFor(() => one(document, '[role=menu] [role=menuitem]', element =>
      ["Voeg bewijs toe", "Add evidence"].includes(label(element))), "form");
    add.click();
    const fileType = await waitFor(() => {
      const form = dialog();
      return form && one(form, "button", element => {
        const heading = element.querySelector("strong");
        return heading && ["Bestandsupload", "File upload"].includes(label(heading));
      });
    }, "form");
    fileType.click();
    const form = await waitFor(() => {
      const current = dialog();
      return current?.querySelector('input[type="file"]') && current;
    }, "form");
    const fileInput = form.querySelector('input[type="file"]');
    const title = one(form, 'input[type="text"], input:not([type])', element => !element.disabled);
    if (!title || !fileInput || fileInput.disabled || !atCollection(command.collection_id)) throw "form";

    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
    setter.call(title, command.title);
    title.dispatchEvent(new Event("input", { bubbles: true }));
    title.dispatchEvent(new Event("change", { bubbles: true }));
    const bytes = Uint8Array.from(atob(command.file), character => character.charCodeAt(0));
    const extension = command.filename.split(".").at(-1)?.toLowerCase();
    const mimeTypes = {
      pdf: "application/pdf", png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg",
      webp: "image/webp", gif: "image/gif", txt: "text/plain", md: "text/markdown",
      mp4: "video/mp4", mp3: "audio/mpeg", zip: "application/zip",
      docx: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    };
    const file = new File([bytes], command.filename, { type: mimeTypes[extension] ?? "application/octet-stream" });
    const transfer = new DataTransfer();
    transfer.items.add(file);
    fileInput.files = transfer.files;
    fileInput.dispatchEvent(new Event("change", { bubbles: true }));
    const submit = await waitFor(() => {
      const current = dialog();
      if (current !== form || !atCollection(command.collection_id) || title.value !== command.title ||
          !normalize(current.textContent).includes(normalize(command.filename)) &&
          ![...current.querySelectorAll("[title]")].some(node => node.title === command.filename)) return null;
      const buttonInForm = button(form, ["Voeg bewijs toe", "Add evidence"]);
      return buttonInForm && !buttonInForm.disabled && buttonInForm.getAttribute("aria-disabled") !== "true" && buttonInForm;
    }, "file");

    // This is the only write. The user's chosen collection still has to be the
    // browser's active collection immediately before submitting the form.
    if (!atCollection(command.collection_id) || dialog() !== form) throw "collection";
    submit.click();
    await waitFor(() => {
      const parts = pathname().split("/");
      return parts[1] === "portfolio" && parts[2] === "collections" &&
        parts[3] === command.collection_id && parts[4] === "evidence" && validId.test(parts[5] ?? "") &&
        one(document, "main h1", element => label(element) === command.title);
    }, "unconfirmed", 90000);
  }

  function previewContent() {
    const heading = one(document, "main h2, main [role=heading]", element =>
      ["Bewijs", "Evidence"].includes(label(element)));
    if (!heading) return null;
    const follows = (first, second) =>
      (first.compareDocumentPosition(second) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
    const main = heading.closest("main");
    const boundary = [...main.querySelectorAll('h2, [role="heading"]')].find(element =>
      follows(heading, element) && Number(element.getAttribute("aria-level") ?? 2) <= 2);
    const candidates = selector => [...main.querySelectorAll(selector)].filter(element =>
      follows(heading, element) && (!boundary || follows(element, boundary)) && visible(element));
    const viewer = candidates('[role="region"], [role="document"]')[0];
    const textLayer = candidates(".textLayer, pre")[0];
    const visual = candidates('canvas, img, iframe, embed, object, video').find(element => {
      const { width, height } = element.getBoundingClientRect();
      return width >= 40 && height >= 40;
    });
    if (visual instanceof HTMLImageElement && !visual.complete) return null;
    const textSource = textLayer ?? viewer;
    const text = (textSource?.innerText || textSource?.textContent || "").trim().slice(0, 20000);
    let image = null;
    if (visual) {
      try {
        const width = visual.naturalWidth || visual.videoWidth || visual.width;
        const height = visual.naturalHeight || visual.videoHeight || visual.height;
        if (width > 0 && height > 0) {
          const scale = Math.min(1, 960 / Math.max(width, height));
          const out = document.createElement("canvas");
          out.width = Math.max(1, Math.round(width * scale));
          out.height = Math.max(1, Math.round(height * scale));
          out.getContext("2d").drawImage(visual, 0, 0, out.width, out.height);
          const data = out.toDataURL("image/png").split(",")[1];
          if (data?.length <= 700000) image = data;
        }
      } catch { /* Browser-restricted image content remains in Portflow's viewer. */ }
    }
    const surface = visual ?? (textLayer || !text ? viewer : null);
    let clip = null;
    if (!image && surface) {
      surface.scrollIntoView({ block: "start", inline: "nearest", behavior: "instant" });
      const rect = surface.getBoundingClientRect();
      const x = Math.max(0, Math.ceil(rect.left));
      const y = Math.max(0, Math.ceil(rect.top));
      const width = Math.floor(Math.min(innerWidth, rect.right) - x);
      const height = Math.floor(Math.min(innerHeight, rect.bottom) - y);
      if (width >= 40 && height >= 40) clip = { x, y, width, height };
    }
    return image || text || clip ? { text, image, clip } : null;
  }

  async function preview(command) {
    const prefix = collectionPath(command.collection_id) + "/evidence/" + command.evidence_id + "/";
    if (!pathname().startsWith(prefix)) {
      await activateCollection(command);
      const link = await waitFor(() => one(document, "main a[href]", element => {
        const url = new URL(element.href);
        return url.origin === location.origin && url.pathname.startsWith(prefix);
      }), "preview", 2000).catch(() => null);
      if (link) {
        link.click();
      } else {
        // The native list includes evidence from every page of the collection.
        // Ask the SPA to open the authenticated evidence route by ID.
        history.pushState(history.state, "", prefix + "versions/latest");
        dispatchEvent(new PopStateEvent("popstate", { state: history.state }));
      }
    }
    await waitFor(() => pathname().startsWith(prefix) &&
      one(document, "main h1", element => label(element) === command.title), "preview");
    return await waitFor(previewContent, "preview", 12000);
  }

  function send(payload) {
    return chrome.runtime.sendMessage({ type: "sync", payload });
  }

  chrome.runtime.onMessage.addListener((message, sender) => {
    if (sender.id !== chrome.runtime.id || message.type !== "portflow_command") return;
    const command = message.command;
    if (!["upload", "preview"].includes(command?.kind) ||
        !validId.test(command.request_id ?? "") || !validId.test(command.collection_id ?? "")) return;
    (async () => {
      const request_id = command.request_id;
      try {
        if (command.kind === "upload") {
          await upload(command);
          await send({ kind: "portflow_uploaded", request_id });
        } else {
          if (!validId.test(command.evidence_id ?? "")) throw "preview";
          const capture = await preview(command);
          await send({ kind: "portflow_preview", request_id, capture });
        }
      } catch (reason) {
        const known = ["collection", "form", "file", "unconfirmed", "preview"];
        await send({ kind: "portflow_media_error", request_id,
          reason: known.includes(reason) ? reason : "session" }).catch(() => {});
      }
    })();
  });
})();
