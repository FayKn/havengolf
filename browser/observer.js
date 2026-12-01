(() => {
  if (!location.ancestorOrigins?.contains("https://canvas.hu.nl")) return;

  let authorizedProfile = false;
  let catalog;
  const emit = payload => window.postMessage({ source: "havengolf-portflow-read", payload }, location.origin);
  const text = (value, limit = 200) =>
    typeof value === "string" ? value.trim().slice(0, limit) : "";

  function item(record) {
    const title = text(record?.title || record?.name || record?.displayName || record?.display_name);
    const id = String(record?.id ?? record?.uuid ?? record?.collectionId ?? record?.evidenceId ?? "");
    return title && /^[a-z0-9-]{1,80}$/i.test(id) ? { id, title } : null;
  }

  function records(body, property) {
    const value = body?.data ?? body;
    const values = Array.isArray(value) ? value : value?.[property] ?? value?.items ?? value?.results;
    return Array.isArray(values) ? values.slice(0, 500).map(item).filter(Boolean) : null;
  }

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

  function report(target, status, body, readHeaders) {
    if (status === 401) {
      authorizedProfile = false;
      catalog = undefined;
      return emit({ kind: "portflow_unavailable" });
    }
    if (status !== 200 || !body) return;
    if (target.kind === "portflow_profile") {
      const profile = body.user ?? body.data ?? body;
      const name = text(profile.name || profile.fullName || profile.full_name ||
        [profile.firstName, profile.lastName].filter(Boolean).join(" "));
      // A successful current-user response may leave display names in the Canvas profile.
      authorizedProfile = true;
      emit({ ...target, name });
    } else if (target.kind === "portflow_collection") {
      const collection = item(body.collection ?? body.data ?? body);
      if (collection) emit({ ...target, collection });
    } else {
      const entries = records(body, target.kind === "portflow_evidence" ? "evidence" : "collections");
      if (entries) {
        if (target.kind === "portflow_collections") {
          catalog = { portfolio: target.portfolio_id, ids: new Set(entries.map(entry => entry.id)), headers: readHeaders };
        }
        emit({ ...target, entries });
      }
    }
  }

  function browserReadHeaders(source) {
    const headers = new Headers(source);
    const allowed = new Headers({ Accept: "application/json" });
    for (const name of ["authorization", "x-csrf-token"]) {
      if (headers.has(name)) allowed.set(name, headers.get(name));
    }
    return allowed;
  }

  const fetchRequest = window.fetch;
  window.addEventListener("message", async event => {
    if (event.source !== window || event.origin !== location.origin ||
        event.data?.source !== "havengolf-load-portflow-evidence") return;
    const { portfolio_id, collection_id } = event.data.command ?? {};
    if (!authorizedProfile || !catalog ||
        portfolio_id !== catalog.portfolio || !catalog.ids.has(collection_id)) return;

    const target = { kind: "portflow_evidence", portfolio_id, collection_id };
    const path = `/api/v1/portfolios/${portfolio_id}/collections/${collection_id}/evidence`;
    try {
      const response = await Reflect.apply(fetchRequest, window, [path, {
        method: "GET",
        credentials: "same-origin",
        redirect: "error",
        headers: catalog.headers,
        signal: AbortSignal.timeout(10000),
      }]);
      const body = response.ok ? await response.json() : null;
      if (response.status === 401) return report(target, response.status, null);
      if (response.status !== 200 || !records(body, "evidence")) throw new Error("Evidence read failed");
      report(target, response.status, body);
    } catch {
      emit({ ...target, kind: "portflow_evidence_error" });
    }
  });
  window.fetch = function(input, init) {
    const result = Reflect.apply(fetchRequest, this, arguments);
    const method = init?.method ?? input?.method ?? "GET";
    if (String(method).toUpperCase() === "GET") {
      result.then(async response => {
        const target = route(response.url);
        if (!target) return;
        const body = response.ok ? await response.clone().json() : null;
        const headers = target.kind === "portflow_collections"
          ? browserReadHeaders(init?.headers ?? input?.headers) : undefined;
        report(target, response.status, body, headers);
      }).catch(() => {});
    }
    return result;
  };

  const xhrOpen = XMLHttpRequest.prototype.open;
  const methods = new WeakMap();
  XMLHttpRequest.prototype.open = function(method, url) {
    const result = Reflect.apply(xhrOpen, this, arguments);
    let target;
    try { target = route(url); } catch { /* Leave unsupported requests untouched. */ }
    if (String(method).toUpperCase() === "GET" && target) {
      methods.set(this, target.kind === "portflow_collections" ? { headers: browserReadHeaders() } : {});
    } else {
      methods.delete(this);
    }
    return result;
  };
  const xhrSetHeader = XMLHttpRequest.prototype.setRequestHeader;
  XMLHttpRequest.prototype.setRequestHeader = function(name, value) {
    const result = Reflect.apply(xhrSetHeader, this, arguments);
    const request = methods.get(this);
    if (request?.headers && ["authorization", "x-csrf-token"].includes(name.toLowerCase())) {
      request.headers.append(name, value);
    }
    return result;
  };
  const xhrSend = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.send = function() {
    const request = methods.get(this);
    if (request) {
      this.addEventListener("loadend", () => {
        try {
          const target = route(this.responseURL);
          if (!target) return;
          const body = this.status !== 200 ? null :
            this.responseType === "json" ? this.response : JSON.parse(this.responseText);
          report(target, this.status, body, request.headers);
        } catch { /* An unsupported response must not affect Portflow. */ }
      }, { once: true });
    }
    return Reflect.apply(xhrSend, this, arguments);
  };
})();
