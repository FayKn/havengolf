# HavenGolf

HavenGolf is a Rust desktop workspace for organizing Open-ICT portfolio work. It starts with a local **Test collectie**. The **Open HU Portflow** button opens the official Canvas entry in your default browser.

## Use the workspace

- Create collections, group them into sections and write collection reflections.
- Add evidence as text, a web link or an attachment. Link evidence to goals and update goal progress.
- Record feedback you have received and link it to evidence. Search the workspace with Ctrl+K or Cmd+K.
- Create a snapshot and export it as a standalone HTML assessment with evidence attachments. Use **Workspace settings** to export or restore a HavenGolf JSON backup.

The desktop workspace saves locally. Portflow sign-in, synchronization, feedback requests, sharing permissions and assessment submissions are outside this release. The Canvas browser action handles access to the live portfolio. Drieam’s browser session stays in the browser.

## Run a release

Download the archive for your OS and architecture under GitHub Releases. Extract it first.

- **Linux** · Run the executable named havengolf. The package targets Ubuntu 22.04 or compatible systems, needs a graphical desktop with OpenGL and uses the desktop portal for file dialogs. Minimal X11 installations also need the libxkbcommon-x11-0 runtime package.
- **macOS 12 or later** · Open HavenGolf.app. The bundle is ad hoc signed for testing. macOS may require approval in System Settings → Privacy & Security because the app has no developer notarization.
- **Windows** · Open HavenGolf.exe. This testing executable has no Authenticode signature.

## Build from source

Install stable Rust, then use `cargo run --locked` from the repository root. See the release workflow for Linux build dependencies.
