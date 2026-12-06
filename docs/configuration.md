# Configuration

The installer writes `~/.local/state/t3-companion-live/config.json` once and keeps it on updates. Paths in it must be absolute. Restart the companion after editing it:

```sh
systemctl --user restart t3-companion-live.service
```

## Servers

`servers` lists the T3 servers the companion follows. The viewer merges their threads, newest activity first.

```json
"servers": [
  {
    "label": "laptop",
    "runtimeFile": "/home/you/.t3/userdata/server-runtime.json",
    "tokenFile": "/home/you/.local/state/t3-companion-live/session.json",
    "canSend": true
  },
  {
    "label": "desktop",
    "origin": "https://desktop.example:3773",
    "tokenFile": "/home/you/.local/state/t3-companion-live/desktop-session.json",
    "canSend": true
  }
]
```

- `label`: name shown for the server.
- `runtimeFile` or `origin`: a local server is found through its runtime file; any other server needs its origin. Use HTTPS for remote origins.
- `tokenFile`: the JSON output of `t3 auth session issue --json`, run on that server. Give it `orchestration:read`, plus `orchestration:operate` to send replies. Keep the file private (`chmod 600`).
- `canSend`: allows quick replies to that server.
- `assetTokenFile` (optional): a regular T3 client credential in the same format. It loads project images, and sends replies through the same command API as the T3 client. Without it, projects show monograms.
- `clientTokenFile` (optional): a separate user session for replies. It needs `orchestration:operate`.

The companion reads tokens from these files on each request and never opens the T3 database. A rejected reply is never retried with another credential, and the draft stays until the server accepts it.

## T3 updates

`updates` keeps the T3 AppImage on the newest build of a GitHub repository's nightly releases. Leave it out to let T3 update itself.

```json
"updates": {
  "repository": "avillagran/t3code",
  "stateFile": "/home/you/.local/state/t3-companion-live/updates.json",
  "checkMinutes": 30,
  "restartWindow": [3, 7]
}
```

- `repository`: `avillagran/t3code` for patched nightlies, or `pingdotgg/t3code` for the official T3 Code Nightly. The installer sets it from `T3_COMPANION_UPDATES`.
- `appImage` (optional): the AppImage to manage, if not `appExecutable`.
- `checkMinutes`: how often to look for a new build (at least 5).
- `restartWindow`: local hours when T3 may restart by itself, only while no thread is working.

The companion picks the newest `vX.Y.Z-nightly.DATE.RUN` release that ships an AppImage for your CPU, checks the SHA-256 digest GitHub publishes for it, and keeps the old image as `T3-Code.AppImage.prev`. On the first check, an image that matches no release of the channel is replaced, so switching channels moves you to the newest build of the new one. Rolling back swaps the two images and skips the rejected build until a newer one appears.

T3 is started with `T3CODE_DISABLE_AUTO_UPDATE=1`, so its own updater does not fetch the same build again. With the patched channel, the bar also shows which patches a build includes or left out.

## Other fields

- `presentation`: `auto` uses the Omarchy bar widget when it is on the bar, and the system tray otherwise. The choice is made when the service starts.
- `appExecutable`: the T3 app that **Open T3** launches.
- `binaries.fltkrust`: the viewer binary.
- `managerRuntimeFile`, `preferencesFile`, `barStatusFile`: private state files. The bar status file holds counts only, never thread text, credentials or thread IDs.
- `omarchyConfigFile`: the Omarchy shell configuration, read to detect the bar widget.
