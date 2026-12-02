(() => {
  if (!location.ancestorOrigins?.contains("https://canvas.hu.nl")) return;

  const identifier = /^[a-z0-9-]{1,80}$/i;
  const emit = payload => window.postMessage({ source: "havengolf-portflow-read", payload }, location.origin);
  const text = (value, limit = 200) =>
    typeof value === "string" ? value.trim().slice(0, limit) : "";

  const sessions = new Map();
  let activePortfolio;
  // A reload starts with a new session. Responses from an old browser document are
  // handled by the worker's document check.
  let signedIn = false;
  let latestRequest;
  const fetchRequest = window.fetch;

  function route(value) {
    if (!value) return null;
    const url = new URL(value, location.origin);
    if (url.origin !== location.origin) return null;
    if (url.pathname === "/api/v1/users/current") return { kind: "portflow_profile" };
    const match = url.pathname.match(/^\/api\/v1\/portfolios\/([a-z0-9-]{1,80})\/collections(?:\/([a-z0-9-]{1,80})(\/evidence)?)?\/?$/i);
    if (!match) return null;
    const [, portfolio_id, collection_id, evidence] = match;
    if (evidence) return { kind: "portflow_evidence", portfolio_id, collection_id };
    if (collection_id) return { kind: "portflow_collection", portfolio_id, collection_id };
    return { kind: "portflow_collections", portfolio_id };
  }

  function item(record, isEvidence) {
    if (!record || typeof record !== "object") return null;
    const wrapped = isEvidence
      ? record.evidence ?? record.evidenceItem ?? record.evidence_item
      : record.collection;
    const source = wrapped ?? record;
    const attributes = source.attributes ?? source;
    const version = attributes.latestVersion ?? attributes.latest_version ??
      attributes.currentVersion ?? attributes.current_version ??
      attributes.evidenceVersion ?? attributes.evidence_version ??
      record.evidenceVersion ?? record.evidence_version ?? attributes.versions?.[0];
    const id = String(isEvidence
      ? (source.evidenceId ?? source.evidence_id ?? attributes.evidenceId ?? attributes.evidence_id ??
         source.id ?? source.uuid ?? record.evidenceId ?? record.evidence_id ?? "")
      : (source.collectionId ?? source.collection_id ?? source.id ?? source.uuid ?? ""));
    if (!identifier.test(id)) return null;
    const title = text(attributes.title || attributes.name || attributes.displayName ||
      attributes.display_name || version?.title || version?.name || record.title || record.name);
    if (!title) return null;
    const format = text(attributes.evidenceType || attributes.evidence_type || attributes.type || version?.type, 55);
    const timestamp = Date.parse(attributes.latestVersionCreatedAt ?? attributes.latest_version_created_at ??
      record.latestVersionCreatedAt ?? record.latest_version_created_at ?? version?.createdAt ?? version?.created_at);
    return { id, title, format, ...(isEvidence && Number.isFinite(timestamp)
      ? { latest_version_at: Math.floor(timestamp / 1000) } : {}) };
  }

  function records(body, isEvidence) {
    const keys = isEvidence
      ? ["evidence", "evidences", "collectionEvidence", "collection_evidence", "evidenceItems", "evidence_items"]
      : ["collections", "collectionItems", "collection_items"];
    // Lists and metadata may be wrapped independently. Only accept named list
    // containers so pagination, goal links and related records cannot become evidence.
    const allKeys = [...keys, "data", "items", "results", "records", "entries", "nodes", "content", "edges"];
    const queue = [body];
    let best;
    let unparsed = false;
    for (let index = 0; index < queue.length && index < 36; index++) {
      const current = queue[index];
      if (!current) continue;
      if (Array.isArray(current)) {
        const entries = current.map(row => item(row?.node ?? row, isEvidence)).filter(Boolean);
        if (entries.length || current.length === 0) {
          const candidate = { entries, partial: entries.length !== current.length };
          if (!best || candidate.entries.length > best.entries.length) best = candidate;
        } else {
          unparsed = true;
        }
      } else if (typeof current === "object") {
        for (const key of allKeys) if (current[key]) queue.push(current[key]);
      }
    }
    return unparsed && !best?.entries.length ? undefined : best;
  }

  function readHeaders(source) {
    const headers = new Headers(source);
    const allowed = new Headers({ Accept: "application/json" });
    for (const name of ["authorization", "x-csrf-token"]) {
      if (headers.has(name)) allowed.set(name, headers.get(name));
    }
    return allowed;
  }

  function remember(target, headers) {
    if (!target.portfolio_id) return;
    if (!sessions.has(target.portfolio_id)) sessions.set(target.portfolio_id, { ids: new Set(), titles: new Map() });
    const data = sessions.get(target.portfolio_id);
    if (target.collection_id) data.ids.add(target.collection_id);
    if (headers && (!data.headers || headers.has("authorization") || headers.has("x-csrf-token"))) {
      data.headers = headers;
    }
    return data;
  }

  function report(target, status, body, headers) {
    if (status === 401 && target.kind === "portflow_profile") {
      signedIn = false;
      activePortfolio = undefined;
      sessions.clear();
      emit({ kind: "portflow_unavailable" });
      return;
    }
    if (status !== 200 || !body) return;
    if (target.kind === "portflow_profile") {
      const profile = body.user ?? body.data?.user ?? body.data?.attributes ?? body.data ?? body;
      const name = text(profile.name || profile.fullName || profile.full_name ||
        [profile.firstName || profile.first_name, profile.lastName || profile.last_name].filter(Boolean).join(" "));
      signedIn = true;
      emit({ ...target, name });
      return;
    }
    const session = remember(target, headers);
    activePortfolio = target.portfolio_id;
    if (target.kind === "portflow_collection") {
      const source = body.collection ?? body.data?.collection ?? body.data ?? body;
      const collection = item(source, false) ??
        item({ id: target.collection_id, attributes: source?.attributes ?? source }, false);
      if (collection) {
        session.titles.set(target.collection_id, collection.title);
        emit({ ...target, collection: { ...collection, id: target.collection_id } });
      }
    } else if (target.kind === "portflow_collections") {
      const snapshot = records(body, false);
      if (snapshot) {
        for (const entry of snapshot.entries) {
          session.ids.add(entry.id);
          session.titles.set(entry.id, entry.title);
        }
        emit({ ...target, entries: snapshot.entries.slice(0, 1000), partial: snapshot.partial });
      }
    }
    // Portflow shows filtered evidence on the web page. The desktop actively reads
    // the whole collection instead of treating a filtered response as complete.
  }

  function nextPage(response, body, current, page) {
    const next = response.headers.get("Link")?.match(/<([^>]+)>;\s*rel="?next"?/i)?.[1];
    const pagination = body?.meta?.pagination ?? body?.pagination ?? body?.data?.pagination ??
      body?.meta ?? body?.data?.meta ?? body;
    const link = next ?? body?.links?.next ?? body?.data?.links?.next ??
      pagination?.next_page_url ?? pagination?.nextPageUrl;
    if (typeof link === "string" && link && !/^\d+$/.test(link)) {
      const url = new URL(link, current);
      return url.origin === current.origin && url.pathname === current.pathname ? url : null;
    }
    const nextNumber = Number(pagination?.next_page ?? pagination?.nextPage ?? link ?? 0);
    const total = Number(pagination?.total_pages ?? pagination?.totalPages ??
      pagination?.last_page ?? pagination?.lastPage ?? pagination?.page_count ?? pagination?.pageCount ?? 0);
    if (nextNumber > page || total > page || pagination?.has_more === true || pagination?.hasNextPage === true) {
      const url = new URL(current);
      url.searchParams.set("page", String(nextNumber > page ? nextNumber : page + 1));
      return url;
    }
    return null;
  }

  async function request(url, session) {
    return Reflect.apply(fetchRequest, window, [url.href, {
      method: "GET",
      credentials: "same-origin",
      redirect: "error",
      headers: session.headers,
      signal: AbortSignal.timeout(8500),
    }]);
  }

  async function readEvidence(portfolio, collection, session) {
    const path = `/api/v1/portfolios/${portfolio}/collections/${collection}/evidence`;
    const url = new URL(path, location.origin);
    url.searchParams.set("page", "1");
    let next = url;
    let partial = false;
    const visited = new Set();
    const entries = new Map();
    for (let page = 1; next && page <= 24; page++) {
      if (visited.has(next.href)) return { entries: [...entries.values()], partial: true };
      visited.add(next.href);
      try {
        const response = await request(next, session);
        if (!response.ok) throw new Error(response.status === 401 ? "session" : "request");
        const body = await response.json();
        const parsed = records(body, true);
        if (!parsed) throw new Error("format");
        partial ||= parsed.partial;
        for (const entry of parsed.entries) {
          entries.set(entry.id, entry);
          if (entries.size >= 1000) return { entries: [...entries.values()], partial: true };
        }
        next = nextPage(response, body, next, page);
      } catch (error) {
        if (entries.size) return { entries: [...entries.values()], partial: true };
        throw error;
      }
    }
    return { entries: [...entries.values()], partial: partial || Boolean(next) };
  }

  function visibleEvidence(collection) {
    const path = `/portfolio/collections/${collection}`;
    if (location.pathname.replace(/\/$/, "") !== path) return [];
    return [...document.querySelectorAll("main a[href]")].flatMap(element => {
      const url = new URL(element.href, location.origin);
      const parts = url.pathname.split("/");
      const title = text(element.textContent);
      const id = parts[5];
      return url.origin === location.origin && url.pathname.startsWith(path + "/evidence/") &&
        parts[6] === "versions" && identifier.test(id ?? "") && title ? [{id, title, format: ""}] : [];
    }).slice(0, 1000);
  }

  async function fallbackEvidence(collection, title) {
    const current = visibleEvidence(collection);
    if (current.length) return current;

    // The Portflow collection overview uses a button with the exact collection
    // title. Verify the destination before trusting any evidence links.
    if (location.pathname.replace(/\/$/, "") !== "/portfolio" || !title) return [];
    const buttons = [...document.querySelectorAll("main button")]
      .filter(button => button.querySelector("strong") && text(button.textContent) === title);
    if (buttons.length !== 1) return [];
    return await new Promise(resolve => {
      const finish = entries => {
        observer.disconnect();
        clearTimeout(timeout);
        resolve(entries);
      };
      const observer = new MutationObserver(() => {
        const entries = visibleEvidence(collection);
        if (entries.length) finish(entries);
      });
      const timeout = setTimeout(() => finish(visibleEvidence(collection)), 3500);
      observer.observe(document, { childList: true, subtree: true });
      buttons[0].click();
    });
  }

  window.addEventListener("message", async event => {
    if (event.source !== window || event.origin !== location.origin ||
        event.data?.source !== "havengolf-load-portflow-evidence") return;
    const { portfolio_id, collection_id, request_id } = event.data.command ?? {};
    if (!identifier.test(portfolio_id ?? "") || !identifier.test(collection_id ?? "") ||
        !identifier.test(request_id ?? "")) return;
    const target = { portfolio_id, collection_id, request_id };
    latestRequest = request_id;
    const session = sessions.get(portfolio_id);
    if (!signedIn || !session?.ids.has(collection_id)) {
      emit({ ...target, kind: "portflow_evidence_error", reason: "session" });
      return;
    }

    try {
      const evidence = await readEvidence(portfolio_id, collection_id, session);
      if (latestRequest !== request_id) return;
      const visible = evidence.entries.length ? [] :
        await fallbackEvidence(collection_id, session.titles.get(collection_id));
      emit({ ...target, kind: "portflow_evidence", ...evidence,
        ...(visible.length ? { entries: visible, partial: true } : {}) });
    } catch (error) {
      if (latestRequest !== request_id) return;
      const entries = await fallbackEvidence(collection_id, session.titles.get(collection_id));
      if (entries.length) {
        emit({ ...target, kind: "portflow_evidence", entries, partial: true });
      } else {
        const reason = ["format", "request", "session"].includes(error.message) ? error.message : "request";
        emit({ ...target, kind: "portflow_evidence_error", reason });
      }
    }
  });

  // Preserve the first-party launch session. These request headers exist only in
  // the Portflow frame and are used for that frame's allowlisted, same-origin GETs.
  window.fetch = function(input, init) {
    const result = Reflect.apply(fetchRequest, this, arguments);
    const method = init?.method ?? input?.method ?? "GET";
    if (String(method).toUpperCase() === "GET") {
      result.then(async response => {
        const target = route(response.url);
        if (!target) return;
        const body = response.ok ? await response.clone().json() : null;
        const headers = target.portfolio_id ? readHeaders(init?.headers ?? input?.headers) : undefined;
        report(target, response.status, body, headers);
      }).catch(() => {});
    }
    return result;
  };

  const requests = new WeakMap();
  const xhrOpen = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function(method, url) {
    const result = Reflect.apply(xhrOpen, this, arguments);
    let target;
    try { target = route(url); } catch { /* Leave unsupported requests untouched. */ }
    if (String(method).toUpperCase() === "GET" && target) requests.set(this, readHeaders());
    else requests.delete(this);
    return result;
  };
  const xhrSetHeader = XMLHttpRequest.prototype.setRequestHeader;
  XMLHttpRequest.prototype.setRequestHeader = function(name, value) {
    const result = Reflect.apply(xhrSetHeader, this, arguments);
    const headers = requests.get(this);
    if (headers && ["authorization", "x-csrf-token"].includes(name.toLowerCase())) headers.append(name, value);
    return result;
  };
  const xhrSend = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.send = function() {
    const headers = requests.get(this);
    if (headers) {
      this.addEventListener("loadend", () => {
        try {
          const target = route(this.responseURL);
          if (!target) return;
          const body = this.status !== 200 ? null :
            this.responseType === "json" ? this.response : JSON.parse(this.responseText);
          report(target, this.status, body, target.portfolio_id ? headers : undefined);
        } catch { /* Leave unsupported responses to Portflow. */ }
      }, { once: true });
    }
    return Reflect.apply(xhrSend, this, arguments);
  };

  // Portflow's browser links also identify collections when its API uses a response
  // shape which a newer backend has not taught us yet.
  let lastCatalog = "";
  let scheduled = false;
  function observeLinks() {
    scheduled = false;
    if (!signedIn || !activePortfolio) return;
    const session = sessions.get(activePortfolio);
    if (!session) return;
    const entries = new Map();
    for (const anchor of document.querySelectorAll("main a[href]")) {
      const url = new URL(anchor.href, location.origin);
      const match = url.pathname.match(/^\/portfolio\/collections\/([a-z0-9-]{1,80})\/?$/i);
      const title = text(anchor.textContent);
      if (url.origin === location.origin && match && title) {
        session.ids.add(match[1]);
        session.titles.set(match[1], title);
        entries.set(match[1], { id: match[1], title, format: "" });
      }
    }
    if (!entries.size) return;
    const signature = JSON.stringify([activePortfolio, [...entries.values()]]);
    if (signature !== lastCatalog) {
      lastCatalog = signature;
      emit({ kind: "portflow_collections", portfolio_id: activePortfolio, entries: [...entries.values()], partial: true });
    }
  }
  new MutationObserver(() => {
    if (!scheduled) {
      scheduled = true;
      setTimeout(observeLinks, 120);
    }
  }).observe(document, { childList: true, subtree: true });
})();
