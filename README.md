# HavenGolf

A Rust desktop workspace for Hogeschool Utrecht Open-ICT. Browse your Portflow collections and evidence in HavenGolf.

## Sign in with HU

1. Download and extract the archive for your system from [GitHub Releases](https://github.com/FayKn/havengolf/releases).
2. Open HavenGolf and select **Sign in with HU**. HavenGolf finds Brave or Chromium and opens a dedicated browser window with the companion already loaded.
3. Complete the institution’s normal sign-in. HavenGolf opens **Portfolio** and moves the managed sign-in tab into a minimized browser window. Use **Settings → Portflow connection → Show Portflow browser** to reopen it. The background tab maintains your HU session, so closing it ends the live connection.

The Portflow-focused build uses a new dedicated profile. Sign in once after switching to this build, and the profile can reuse your HU session on subsequent launches. Use Canvas or HU sign-out in that window to end the browser session. **Disconnect** in HavenGolf clears the desktop connection and its data.

### Connect through an existing browser

Use this option if Brave or Chromium is unavailable or you prefer to reuse your normal browser profile.

1. In Brave, Chrome or Edge, open **Extensions**, turn on **Developer mode**, and choose **Load unpacked**. Select the bundled **HavenGolf Browser Companion** folder.
2. In HavenGolf open **Settings → Portflow connection → Use an existing browser → Start pairing**. Open [HU Portflow](https://canvas.hu.nl/accounts/1/external_tools/1134) in that browser and finish signing in.
3. Open the HavenGolf companion on the Portflow tab, paste the address from the app and choose **Pair this tab**.

### Live access

Canvas launches the HU Portflow session. HavenGolf loads collections and evidence from Portflow, including multiple evidence pages. Selecting a collection loads its evidence. If Portflow’s API response can’t be read, HavenGolf can show the evidence visible in the connected browser and labels that list partial. School credentials and request headers stay in the browser. If collections don’t appear, open Portfolio in the connected window or reload its tab. To add file evidence, select a collection, choose **Upload file evidence**, pick a file up to 10 MiB, and confirm the title and destination. HavenGolf uses the selected collection’s file form in Portflow. Choose **Preview** on an item to see rendered text or an image of the available page. For the full document or unsupported formats, use **Show Portflow browser** in the preview.

Choose your preferred landing collection in **Settings → General → Primary collection**.

If you use an existing browser, replace the previous companion with the one included with this build before pairing.

**Local drafts** preserves your drafts, attachments, HTML snapshots, and JSON backups from earlier releases.

## In-app updates

Open **Settings → Updates**. **Nightly** follows the latest publication, including GitHub prereleases. **Stable** follows published full releases. Channel changes take effect immediately and persist across restarts. If the selected channel is older than the installed build, the app offers an explicit downgrade.

HavenGolf’s GitHub repository is private. Install [GitHub CLI](https://cli.github.com/) and run `gh auth login --hostname github.com` once with an account that can access the repository. The app uses that existing login to check and download. Choose **Download**, then **Restart to install**. Use an extracted GitHub build in a writable folder for in-place installation.

To publish a nightly build, use matching Cargo version and Git tag with a SemVer prerelease suffix such as `0.0.5-nightly.1` and `v0.0.5-nightly.1`. GitHub Actions marks these prereleases. A plain version such as `0.0.5` publishes as a full release. To promote a published prerelease, edit the GitHub release and clear its prerelease flag.

## Desktop packages

- **Linux** · Run the executable named havengolf. The package targets Ubuntu 22.04 or compatible systems, needs a graphical desktop with OpenGL and uses the desktop portal for file dialogs. Minimal X11 installations also need the libxkbcommon-x11-0 runtime package.
- **macOS 12 or later** · Open HavenGolf.app. macOS may require approval in System Settings → Privacy & Security because the testing bundle is ad hoc signed.
- **Windows** · Open HavenGolf.exe. This testing executable has no Authenticode signature.

Build from source with stable Rust and `cargo run --locked`. The browser companion source is in the `browser` folder. Fira Sans and Instrument Serif are distributed under their included SIL Open Font Licenses.

## Artwork

[Portfolio cover](assets/portfolio-cover.png), generated with built-in ImageGen.

> Use case: stylized-concept. A single artwork panel for the original HavenGolf university learning workspace. Landscape 3:2 composition, no lettering. Abstract still life of three stacked, slightly tilted rectangular portfolio dividers, one electric citron paper sheet and two luminous soft lavender translucent acetate sheets, on a very dark solid blackberry studio backdrop (#241426). Architectural composition, art-directed lighting, subtle tactile grain and soft directional shadows. The full composition sits on the right half and center of the image with a dark margin. Feel like a commissioned contemporary editorial photograph of physical materials, sophisticated, geometric, tightly controlled color. No people, logo, icon, UI, typography, marks, framing, or watermark.
