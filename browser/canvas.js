(() => {
  const paths = {
    profile: "/api/v1/users/self/profile",
    courses: "/api/v1/courses",
    upcoming: "/api/v1/users/self/upcoming_events",
  };

  function nextPage(response, path) {
    const next = response.headers.get("Link")?.match(/<([^>]+)>;\s*rel="next"/);
    if (!next) return null;
    const url = new URL(next[1], location.origin);
    return url.origin === location.origin && url.pathname === path ? url.href : null;
  }

  async function get(url) {
    const response = await fetch(url, {
      method: "GET",
      credentials: "same-origin",
      redirect: "error",
      headers: { Accept: "application/json" },
      signal: AbortSignal.timeout(15000),
    });
    if (!response.ok) throw new Error(String(response.status));
    return response;
  }

  async function list(path, query, maxPages) {
    const records = [];
    let url = path + query;
    for (let page = 0; url && page < maxPages; page++) {
      const response = await get(url);
      const data = await response.json();
      if (!Array.isArray(data)) throw new Error("Unexpected response");
      records.push(...data);
      url = nextPage(response, path);
    }
    return { records, truncated: Boolean(url) };
  }

  const text = (value, limit = 200) =>
    typeof value === "string" ? value.trim().slice(0, limit) : "";

  function canvasPath(value) {
    if (typeof value !== "string" || !value) return "";
    try {
      const url = new URL(value, location.origin);
      return url.origin === location.origin ? url.pathname.slice(0, 400) : "";
    } catch {
      return "";
    }
  }

  async function read() {
    let name;
    let account;
    try {
      const profile = await (await get(paths.profile)).json();
      name = text(profile.name);
      account = String(profile.id ?? "");
      if (!name || !/^\d+$/.test(account)) throw new Error("Missing profile");
    } catch {
      return { kind: "canvas_unavailable" };
    }
    const [courseResult, upcomingResult] = await Promise.allSettled([
      list(paths.courses, "?enrollment_state=active&per_page=100", 5),
      list(paths.upcoming, "?per_page=25", 1),
    ]);
    const courses = courseResult.status === "fulfilled" ? courseResult.value.records
      .filter(course => /^\d+$/.test(String(course.id)) && text(course.name))
      .map(course => ({
        title: text(course.name),
        detail: text(course.course_code),
        path: "/courses/" + course.id,
      })) : [];
    const upcoming = upcomingResult.status === "fulfilled" ? upcomingResult.value.records
      .map(event => ({
        title: text(event.assignment?.name || event.title),
        detail: text(event.assignment?.due_at || event.start_at),
        path: canvasPath(event.assignment?.html_url || event.html_url),
      }))
      .filter(event => event.title) : [];
    return {
      kind: "canvas",
      account,
      name,
      courses,
      upcoming,
      courses_partial: courseResult.status !== "fulfilled" || courseResult.value.truncated,
      upcoming_partial: upcomingResult.status !== "fulfilled" || upcomingResult.value.truncated,
    };
  }

  chrome.runtime.sendMessage({ type: "canvas_ready" }).then(async response => {
    if (response?.paired) {
      await chrome.runtime.sendMessage({ type: "sync", payload: await read() });
    }
  }).catch(() => {});
})();
