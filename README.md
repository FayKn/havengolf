# HavenGolf

A Rust desktop workspace for Hogeschool Utrecht Open-ICT. Browse your Portflow collections and evidence in HavenGolf.

## Sign in with HU

1. Download and extract the archive for your system from [GitHub Releases](https://github.com/FayKn/havengolf/releases).
2. Open HavenGolf and select **Sign in with HU**. HavenGolf finds Brave or Chromium and opens a dedicated browser window with the companion already loaded.
3. Complete the institution’s normal sign-in. HavenGolf opens **Portfolio**, then quits the dedicated sign-in browser after about five seconds. Pairing an existing browser leaves that browser open.

Uploads, collections, and evidence previews work directly in HavenGolf once the desktop session is ready. **Disconnect** clears the session from memory. If Portflow expires the credential, sign in again.

**Copy connection diagnostics** in Portflow connection copies the app version, platform, and connection stages. The report is shared only when you paste it.

### Connect through an existing browser

Use this option if Brave or Chromium is unavailable or you prefer to reuse your normal browser profile.

1. In Brave, Chrome or Edge, open **Extensions**, turn on **Developer mode**, and choose **Load unpacked**. Select the bundled **HavenGolf Browser Companion** folder.
2. In HavenGolf open **Settings → Portflow connection → Use an existing browser → Start pairing**. Switch to your signed-in [HU Portflow](https://canvas.hu.nl/accounts/1/external_tools/1134) tab.
3. Open the updated HavenGolf companion on that tab, paste the address from the app and choose **Pair this tab**. Choose **Refresh Portflow** in the companion if the desktop has yet to confirm you can close the tab.

### Live access

Canvas launches Portflow. Once Portflow accepts a direct HTTPS request, HavenGolf can keep loading evidence with the Portflow credential held in memory. Requests are limited to Portflow’s two production hosts. Browser cookies and HU credentials stay in the browser. Closing HavenGolf or selecting **Disconnect** clears the session. If Portflow expires the credential, sign in again.

Select a collection from the top bar. Choose **Upload evidence**, add one or more files, then confirm the title, destination, and any goals. Each file can be up to 10 MiB, with up to 50 MiB total per upload. Use **Edit evidence** on the evidence page to attach files to a new Portflow version or change its linked goals. Earlier versions stay in Portflow.

Click an evidence card to open its preview and feedback. Use the preview to switch between attachments and Portflow versions. Scroll through a PDF or use the arrow keys to move between pages. Pinch to zoom images and PDFs. Swipe right at fit size or use the mouse Back button to return to the collection. Read formatted free-text documents, zoom into images and PDF pages, browse Excel worksheets, and preview Word documents and the first slide of a PowerPoint. Word and PowerPoint use Portflow’s converted preview when available. HavenGolf can also show DOCX text and basic first-slide layout for PPTX files.

Evidence rows show their latest version date and linked goals. Use the sort menu to order by newest or oldest version. Thumbnails are cached locally. Press **/** to search evidence titles and linked goals. Evidence lists and viewed attachments are cached for up to seven days. If Portflow has a newer version than the one on screen, select **Use latest version**.

Drag the divider on an evidence page to resize its feedback panel. Use **Collection feedback** for feedback on the collection. Replies open automatically in both views. **Ask for feedback** lets you choose people who already have access. HavenGolf remembers whether the collection feedback panel was open.

Choose your preferred landing collection in **Settings → General → Primary collection**.

If you use an existing browser, replace the previous companion with the one included with this build before pairing.

## In-app updates

Open **Settings → Updates**. **Nightly** follows the latest publication, including GitHub prereleases. **Stable** follows published full releases. Channel changes take effect immediately and persist across restarts. If the selected channel is older than the installed build, the app offers an explicit downgrade.

HavenGolf’s GitHub repository is private. Install [GitHub CLI](https://cli.github.com/) and run `gh auth login --hostname github.com` once with an account that can access the repository. The app uses that existing login to check and download. Choose **Download**, then **Restart to install**. Use an extracted GitHub build in a writable folder for in-place installation.

To publish a nightly build, use matching Cargo version and Git tag with a SemVer prerelease suffix such as `0.0.5-nightly.1` and `v0.0.5-nightly.1`. GitHub Actions marks these prereleases. A plain version such as `0.0.5` publishes as a full release. To promote a published prerelease, edit the GitHub release and clear its prerelease flag.

## Desktop packages

- **Linux** · Run the executable named havengolf. The package targets Ubuntu 22.04 or compatible systems, needs a graphical desktop with OpenGL and uses the desktop portal for file dialogs. Minimal X11 installations also need the libxkbcommon-x11-0 runtime package.
- **Apple silicon with macOS 12 or later** · Open HavenGolf.app. macOS may require approval in System Settings → Privacy & Security because the testing bundle is ad hoc signed.
- **Windows** · Open HavenGolf.exe. This testing executable has no Authenticode signature.

Build from source with stable Rust and `cargo run --locked`. The browser companion source is in the `browser` folder. Fira Sans and Instrument Serif are distributed under their included SIL Open Font Licenses.

## Artwork

[Portfolio cover](assets/portfolio-cover.png), generated with built-in ImageGen.

> Use case: stylized-concept. A single artwork panel for the original HavenGolf university learning workspace. Landscape 3:2 composition, no lettering. Abstract still life of three stacked, slightly tilted rectangular portfolio dividers, one electric citron paper sheet and two luminous soft lavender translucent acetate sheets, on a very dark solid blackberry studio backdrop (#241426). Architectural composition, art-directed lighting, subtle tactile grain and soft directional shadows. The full composition sits on the right half and center of the image with a dark margin. Feel like a commissioned contemporary editorial photograph of physical materials, sophisticated, geometric, tightly controlled color. No people, logo, icon, UI, typography, marks, framing, or watermark.
