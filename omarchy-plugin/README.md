# T3 Companion for the Omarchy bar

This plugin replaces the companion's tray entry on Omarchy. The [installer](../README.md#install) adds it to the bar. It opens the exact same native Rust viewer used by the standalone tray. The plugin contains no thread list, preview, composer or board of its own.

- Click the T3 mark to open the full T3 client.
- Click the badges, or middle-click, to toggle the native viewer.
- Right-click for the native viewer, T3 client and count refresh actions.
- Right-click → **Open T3 as a panel** drops the T3 window from the bar instead of opening it as a normal window. While panel mode is on, clicking the T3 mark shows or hides it; a hidden panel waits on `special:t3panel`. **Use T3 as a normal window** leaves panel mode. The choice is kept in `~/.local/state/t3-companion-live/dock.json`, so a T3 closed and reopened by the companion comes back as a panel.

The widget's click zones have fixed actions. The native viewer's primary-click preference applies to the standard tray frontend.

Opening the viewer from the Omarchy widget places it beside that button on the same monitor, following the bar edge and keeping the window within the available screen area. The existing native viewer is positioned through Hyprland; no additional panel or background process is created.

The viewer lists the most recent message activity first, across servers, and uses T3's project identities and compact relative times. Project favicons use T3's authenticated asset API and a bounded cache; missing images fall back to the same monograms as T3. Done marks a completion newer than T3's server-side last visit; reviewed threads show relative activity time. Read markers are refreshed even when thread content has not changed. Adaptive scrolling is opt-in and stops with reduced motion; native momentum can use the toolkit's direct mode.

Each server's optional `assetTokenFile` contains a regular T3 client credential in the same private JSON format as `tokenFile`. It authorizes project images and, when `canSend` is enabled, user-authored quick replies through the same command API as T3's client. `clientTokenFile` can select a separate user session for replies; that session needs `orchestration:operate` access. MCP credentials remain restricted to `/mcp`; MCP-only connections retain their approved agent permission ceiling. Rejected replies are never retried through another credential, and drafts stay intact until the server acknowledges the command. Without an asset credential, deterministic monograms remain available.

The bar reads a small local status file published by the existing Rust manager. It does not receive conversation text, credentials or thread IDs, and has no separate poller daemon. Transient actions start the same user service and call its loopback control endpoint. The shared Omarchy shell paints the bar widget; the native viewer still exits when closed.

`presentation: "auto"` selects this frontend on Linux when the plugin is enabled in the Omarchy bar configuration. Otherwise the manager uses its normal tray implementation. Selection happens when the service starts; restart it after changing the selected frontend or disabling this plugin. A disabled or absent plugin does not select Omarchy mode.

Counts use unsettled, unsnoozed, top-level threads. Pending questions or approvals count as waiting. Done and failed totals come from the server rather than the recent list. At most 32 active thread details are inspected per server per refresh; failures or a larger active set mark the counts as partial in the tooltip. Polling is shared with the Rust manager every 15 seconds. The working indicator advances at eight steps per second instead of the display refresh rate. Motion stops when idle, disconnected, hidden, in a vertical bar, or when Omarchy animations are disabled.

The installed service uses `KillMode=process`: its Rust shutdown handler owns and closes its popup, while a full T3 client opened by the manager can continue independently. The T3 server remains under its existing service.

The server credentials are described in [docs/configuration.md](../docs/configuration.md#servers).
