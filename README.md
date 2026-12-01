# HavenGolf

A Rust desktop dashboard for Hogeschool Utrecht Open-ICT. Read your Canvas courses and upcoming assignments, then browse the Portflow collections and evidence from the same signed-in browser session.

## Connect HU Canvas and Portflow

1. Download the archive for your operating system and architecture from [GitHub Releases](https://github.com/FayKn/havengolf/releases) and extract it.
2. In Chrome, Brave, or Edge, open **Extensions**, turn on **Developer mode**, and choose **Load unpacked**. Select the bundled **HavenGolf Browser Companion** folder. You can also save a copy of the folder from the app’s **Connection** page.
3. Open HavenGolf and select **Connect HU Canvas → Start pairing**. This copies a temporary pairing address. Open [HU Portflow](https://canvas.hu.nl/accounts/1/external_tools/1134) in the browser where you installed the companion and finish your HU sign-in.
4. On that tab, open the HavenGolf companion from the browser’s Extensions menu. Paste the address and select **Pair this tab**. HavenGolf verifies the Canvas and Portflow profiles independently as each service responds.
5. In HavenGolf, open **Canvas courses** or **Portflow portfolio**. Select a collection to read its evidence. If the catalog is empty, open Portfolio in the paired browser tab. Use **Refresh paired tab** in the companion to reload both services.

The connection is read-only. Canvas uses its documented GET endpoints. Portflow uses the signed-in LTI frame and currently observed collection endpoints. School credentials and request headers stay in the browser, and live results are kept in desktop memory for the session. Closing the paired tab or disconnecting clears the desktop connection. Uploads and portfolio edits still happen in Portflow.

**Local drafts** preserves the workspace from 0.0.1. You can write reflections, attach files, and export HTML snapshots and JSON backups there.

## Desktop packages

- **Linux** · Run the executable named havengolf. The package targets Ubuntu 22.04 or compatible systems, needs a graphical desktop with OpenGL and uses the desktop portal for file dialogs. Minimal X11 installations also need the libxkbcommon-x11-0 runtime package.
- **macOS 12 or later** · Open HavenGolf.app. macOS may require approval in System Settings → Privacy & Security because the testing bundle is ad hoc signed.
- **Windows** · Open HavenGolf.exe. This testing executable has no Authenticode signature.

Build from source with stable Rust and `cargo run --locked`. The browser companion source is in the `browser` folder. Fira Sans is distributed under the SIL Open Font License included with the app.
