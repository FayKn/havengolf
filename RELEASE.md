Keep browsing Portflow after closing the sign-in tab.

- HavenGolf verifies the Portflow session with a direct HTTPS request, then uses it to load evidence independently of the browser.
- The Portflow credential stays in memory. Closing HavenGolf clears it.
- Rendered file previews and uploads continue to use a paired Portflow tab.

The managed browser uses a new profile. For an existing browser, load the updated companion from this release.
