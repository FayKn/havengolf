# Portflow desktop sign-in

## Browser walkthrough

Captured in Brave on 1 December 2026 for Hogeschool Utrecht (HU). The entry URL was supplied by the user. The remaining checkpoints were observed in the same Brave tab.

| Step | What happened |
| --- | --- |
| 1. Open Portflow | The user opened `https://canvas.hu.nl/accounts/1/external_tools/1134` directly. Canvas redirected to SURFconext. |
| 2. Choose the institution | `engine.surfconext.nl` displayed **Select an account to login to Canvas - Hogeschool Utrecht** and offered **Login with University of Applied Sciences Utrecht**. The redirect carried a signed SAML request. |
| 3. Sign in with the school account | `login.microsoftonline.com` displayed **Pick an account** with a work or school account. Brave then showed a Microsoft sign-in page. The specific credential and MFA steps are unverified. |
| 4. Land in Portflow | Brave returned to the original Canvas external-tool route. Canvas displayed Portflow as an embedded document from `https://portfolio.drieam.app` under `/portfolio/…`. The Canvas shell showed a **Portfolio** control. |

The Canvas external-tool URL is the entry point to prototype. A successful launch reaches the Portflow content inside Canvas. The behavior of the embedded URL when opened directly is unverified.

## Browser API evidence

With the HU session active, reloading the Canvas launch in Brave produced ten successful same-host fetches under `https://portfolio.drieam.app/api/v1/`. DevTools confirmed that `GET /api/v1/users/current` returned `200 OK` and sent both `Authorization: Bearer …` and `X-CSRF-Token`. It was a same-origin request from the embedded Portflow app.

Other requests that returned `200 OK` included the following paths. Their methods and headers still need individual verification.

| Data | Paths under `/api/v1` |
| --- | --- |
| Account and application | `/users/current/preferences`, `/capabilities`, `/status-message`, `/notification/notifications/unread-count` |
| Portfolio | `/portfolios/{id}/sections`, `/portfolios/{id}/collections`, `/portfolios/{id}/collection-options`, `/portfolios/{id}/backpack`, `/portfolios/{id}/shares` |

The bearer header confirms that the browser app has a credential for the Portflow API. The capture leaves token issuance, lifetime, refresh, and any Canvas launch or CSRF requirements for a desktop client open. Confirm whether Portflow can issue a credential scoped to this client and the signed-in user before building around the observed endpoints.

## Implementation handoff

Build an independent desktop frontend for the signed-in user's Portflow data. Start with read-only profile and portfolio views. Confirm the authentication and session model before choosing the desktop framework.

1. **Verify the launch.** Repeat the configured Canvas entry in a clean browser session and with an existing HU session. Record the method and redacted route for the Canvas-to-Portflow transition. Check whether Portflow requires Canvas framing or state from the active launch. Keep the Canvas entry in HU deployment configuration.
2. **Verify client authorization.** Check Portflow's documentation for a client registration, delegated user authorization or other supported API credential. Verify permitted endpoints, required scopes, lifetime, refresh, and any session or CSRF requirements. Use a provider-issued credential for the desktop client and check access to the current user and that user's portfolio collections. If desktop API access depends on vendor or institutional support, record what is needed and use synthetic fixtures for the independent UI. The Canvas URL can still provide an **Open Portflow in browser** action.
3. **Implement sign-in and reconnection.** Where supported, start **Sign in with HU** in the default browser so users can reuse their existing institutional session. Let the providers handle account selection and MFA. Validate the documented return and mark the app connected once the current-user request succeeds. Handle cancellation, expiry, missing permission and retry. Prevent a late result from an earlier attempt from changing the current sign-in state.
4. **Keep credentials in their intended context.** Leave browser-issued credentials in the browser. Store any provider-issued desktop refresh credential in OS credential storage and follow the provider's refresh and sign-out behavior. Keep the API adapter limited to the authorized Portflow host and sanitize diagnostics.

## Acceptance checks

- With a supported client credential, the desktop UI shows the signed-in user and their portfolio collections using the authorized API.
- From a signed-out browser, the supported sign-in flow presents HU sign-in. An active institutional session can carry through when the providers allow it.
- After a cancelled, expired or failed attempt, the user can try again. A successful Portflow current-user response is required for the connected state.
- The **Open Portflow in browser** action launches the configured Canvas entry. A desktop session depends on confirmation from Portflow's API.

Use the Brave walkthrough as the manual reference. Keep test fixtures and logs free of live account details, URL query strings, and authentication material.

## Test collection walkthrough

The HU Canvas page contains a form targeting the Portflow frame. It submits `POST https://portfolio.drieam.app/lti/open_id`. The resulting frame is cross-origin to Canvas. The public Portflow API advertises an OAuth token endpoint and resources for assessment snapshots, progress reviews, repository goals, statistics, and users. Its published surface does not document delegated desktop sign-in for a student or access to student collections. [Portflow Public API docs](https://developer.portflow.app/)

The signed-in browser returned `200` for these GET requests under `/api/v1/portfolios/{portfolio}/collections/{collection}`:

- Collection details at the base path.
- Evidence at `/evidence`.
- Goals at `/collection-goals`.
- Comments at `/comments`.
- Sharing information at `/shares`.

In **Test collectie**, **Bewijsopties toevoegen → Voeg bewijs toe → Bestandsupload** opened a form asking for a name and a file. **Voeg bewijs toe** created the synthetic item **HavenGolf upload check**, opened its evidence page, and displayed the attachment content. Both the breadcrumb and the collection link identified Test collectie. The attachment contains only synthetic text. No write request payload or upload credential was captured. The collection read routes were observed in the first-party browser session.

An app integration needs to retain Canvas sign-in and verify the target collection before a write. The browser test validates the attachment workflow and does not establish a supported API contract for file upload.

## Desktop browser pairing

The updated desktop starts the supported HU Canvas launch in the user’s browser. A Chromium companion pairs one launch tab with a temporary loopback address. It uses the Canvas tab’s session for GET requests to `/api/v1/users/self/profile`, `/api/v1/courses`, and `/api/v1/users/self/upcoming_events`. In the signed-in HU browser, all three returned `200` with the expected profile or list shape.

In the same tab, the companion observes allowlisted Portflow GET responses inside the LTI frame. A desktop evidence read is served by that frame. It accepts a collection ID from the last successful catalog response and uses the same browser session and headers, which remain inside the frame. The desktop receives only selected display fields. The loopback pairing is per desktop session, and live results are held in memory.

## Desktop requests after closing the tab

The updated companion observes the Portflow authorization header on a successful current-user request from the paired Portflow frame. HavenGolf verifies that credential against the same production host before enabling desktop requests and closing its dedicated sign-in tab. The credential stays in memory and requests carry it only to that host.

The Portflow web client reserves a blob at `/api/v1/direct-uploads`, puts the file at the signed storage URL, and creates the evidence at `/api/v1/portfolios/{portfolio}/evidence` with the selected collection ID. HavenGolf follows that sequence and keeps the Portflow credential off storage requests. The preview adapter reads the latest evidence version and its file preview URL, then renders the file locally.
