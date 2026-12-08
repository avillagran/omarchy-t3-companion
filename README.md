# T3 Companion

A small native companion for [T3 Code](https://github.com/pingdotgg/t3code) on Linux and macOS. It lists your recent threads, lets you read the latest messages and send a quick reply, and opens the full T3 app when you need it. On [Omarchy](https://omarchy.org) it sits in the bar; on macOS it sits in the menu bar with the same live badges; on other Linux desktops it uses the system tray.

<p>
  <img src="docs/threads.png" width="380" alt="Recent threads with their project, status and provider">
  <img src="docs/reply.png" width="380" alt="A thread's latest messages with a reply being written">
</p>

## Install

Start T3 Code as a server first. The companion connects to it and authorizes itself with the `t3` CLI:

```sh
t3 service install
```

That keeps the server running in the background. `t3 serve` runs it in a terminal instead, and a running T3 desktop app counts too. Without the desktop app, **Open T3** opens the server's web UI in your browser.

The desktop app's server lives as long as the app does. On macOS, closing its window (red button or Cmd+W) keeps it running; Cmd+Q quits the app and stops the server.

To quit the app completely and still keep the server and its agents running, let the `t3` service own the server and use the app only as a client:

1. `t3 service install`
2. In the app, turn off **Settings → Environments → Local environment**. The app refuses to start its own server while the service holds the same T3 home.
3. Run `t3 pair` and add the printed link in the app as an environment.

Without a local environment the app cannot pick folders with the system dialog; see [T3 Code's remote access guide](https://github.com/pingdotgg/t3code/blob/main/docs/user/remote-access.md).

Then install the companion. Pick the T3 desktop builds it should keep you on; they only apply when T3 runs from its AppImage.

Patched nightlies from [avillagran/t3code](https://github.com/avillagran/t3code) (default):

```sh
curl -fsSL https://github.com/avillagran/t3-companion/releases/latest/download/install.sh | bash
```

Official T3 Code Nightly:

```sh
curl -fsSL https://github.com/avillagran/t3-companion/releases/latest/download/install.sh | T3_COMPANION_UPDATES=nightly bash
```

Run the same command again to update the companion. It downloads the latest release for your OS and CPU (Linux x86_64/aarch64, macOS arm64), checks its SHA-256, installs it under `~/.local/share/t3-companion-live`, and restarts the companion (via systemd on Linux or LaunchAgent + `~/Applications/T3 Companion.app` on macOS). To install a specific release, set `T3_COMPANION_TAG=v0.1.2`.

On the first install it authorizes the companion on this machine's T3 server with `t3 auth session issue`. That session can read threads and send replies, and it lasts a year. Your configuration in `~/.local/state/t3-companion-live/config.json` is kept on updates. To follow other T3 servers too, see [docs/configuration.md](docs/configuration.md).

## T3 updates

When T3 runs from `~/.local/share/t3code/T3-Code.AppImage`, the companion keeps that AppImage on the newest build of the channel you chose. It checks every 30 minutes, verifies the download, and restarts T3 for you between 03:00 and 07:00 when no thread is working, or right away from the notification. The previous build is kept, so you can roll back from the bar menu.

To change channels later, run the installer again with `T3_COMPANION_UPDATES=fork`, `nightly` or `off`. `off` leaves updates to T3 itself.

## Use

On Omarchy the installer adds the widget to the bar. Click the T3 mark to open T3, and click the badges to open the thread viewer. Right-click for more actions. The [plugin README](omarchy-plugin/README.md) covers the rest. On macOS it lives in the menu bar with the same live working/done/waiting badges: left-click toggles the thread viewer anchored under the icon, and right-click opens the menu. On other Linux desktops, open **T3 Companion** from your app launcher.

Drafts are kept while the companion runs, and cleared when it restarts. Approvals, questions and attachments stay in the full T3 app.

```sh
t3-companion-live check                              # test the connection without opening a window
# Linux:
systemctl --user stop t3-companion-live.service      # stop it
journalctl --user -u t3-companion-live               # logs
# macOS:
launchctl bootout gui/$(id -u)/io.github.avillagran.t3-companion   # stop it
t3-companion-live logs                                             # logs
```

## Uninstall

Linux:

```sh
systemctl --user disable --now t3-companion-live.service
rm -rf ~/.local/share/t3-companion-live ~/.local/state/t3-companion-live \
  ~/.config/omarchy/plugins/omarchy-t3-companion ~/.local/bin/t3-companion-live \
  ~/.config/systemd/user/t3-companion-live.service ~/.local/share/applications/t3-companion-live.desktop
```

macOS:

```sh
launchctl bootout gui/$(id -u)/io.github.avillagran.t3-companion 2>/dev/null || true
rm -rf ~/.local/share/t3-companion-live ~/.local/state/t3-companion-live \
  ~/Library/LaunchAgents/io.github.avillagran.t3-companion.plist \
  ~/Applications/"T3 Companion.app" ~/.local/bin/t3-companion-live
```

## Build

The viewer is built with [lib-fltk-omarchy-rust](https://github.com/avillagran/lib-fltk-omarchy-rust), checked out next to this repository as `lib-fltk-omarchy`.

```sh
cargo build --release --locked --manifest-path native/panel/Cargo.toml
cargo build --release --locked --manifest-path native/manager/Cargo.toml
```

Pushing a `v*` tag runs [the release workflow](.github/workflows/companion-release.yml), which builds both binaries on Linux (x86_64, arm64) and macOS (arm64) and publishes them with the Omarchy plugin and the installer.

## License

[MIT](LICENSE)
