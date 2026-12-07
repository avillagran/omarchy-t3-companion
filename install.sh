#!/usr/bin/env bash
# Installs or updates the T3 Companion from this repository's latest GitHub release.
# Supports Linux (Omarchy bar or system tray) and macOS (menu bar).
# Usage: curl -fsSL https://github.com/avillagran/omarchy-t3-companion/releases/latest/download/install.sh | bash
# T3_COMPANION_UPDATES picks which T3 desktop builds the companion installs (Linux AppImage):
#   fork (default)  patched nightlies from avillagran/t3code
#   nightly         official T3 Code Nightly from pingdotgg/t3code
#   off             leave T3 updates to T3 itself
set -euo pipefail

repo=avillagran/omarchy-t3-companion
tag=${T3_COMPANION_TAG:-}
updates=${T3_COMPANION_UPDATES:-}
case "$updates" in
  '' | fork) updates_repo=avillagran/t3code ;;
  nightly) updates_repo=pingdotgg/t3code ;;
  off) updates_repo= ;;
  *) echo "t3-companion: T3_COMPANION_UPDATES must be fork, nightly or off" >&2; exit 1 ;;
esac
plugin_id=io.github.avillagran.omarchy-t3-companion
launchd_label=io.github.avillagran.t3-companion
root=$HOME/.local/share/t3-companion-live
state=$HOME/.local/state/t3-companion-live
config=$state/config.json
unit=$HOME/.config/systemd/user/t3-companion-live.service
plist=$HOME/Library/LaunchAgents/$launchd_label.plist
app_bundle=$HOME/Applications/T3\ Companion.app
omarchy_shell=$HOME/.config/omarchy/shell.json
plugin_dir=$HOME/.config/omarchy/plugins/omarchy-t3-companion

die() { echo "t3-companion: $*" >&2; exit 1; }
say() { echo "t3-companion: $*"; }

case "$(uname -s)" in
  Linux) platform=linux ;;
  Darwin) platform=macos ;;
  *) die "only Linux and macOS builds are published" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) die "no build for $(uname -m)" ;;
esac

for tool in curl python3 tar; do
  command -v "$tool" >/dev/null || die "$tool is required"
done
if [ "$platform" = linux ]; then
  command -v systemctl >/dev/null || die "systemctl is required"
  command -v sha256sum >/dev/null || die "sha256sum is required"
else
  command -v launchctl >/dev/null || die "launchctl is required"
  command -v shasum >/dev/null || command -v sha256sum >/dev/null || die "shasum is required"
fi

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
asset=t3-companion-$platform-$arch.tar.gz
if [ -n "$tag" ]; then
  base=https://github.com/$repo/releases/download/$tag
else
  base=https://github.com/$repo/releases/latest/download
fi
for file in "$asset" "$asset.sha256"; do
  curl -fsSL --retry 3 -o "$work/$file" "$base/$file" </dev/null || die "could not download $base/$file"
done
if command -v sha256sum >/dev/null; then
  (cd "$work" && sha256sum --quiet -c "$asset.sha256") || die "checksum mismatch for $asset"
else
  (cd "$work" && shasum -a 256 -c "$asset.sha256" >/dev/null) || die "checksum mismatch for $asset"
fi
tar -xzf "$work/$asset" -C "$work"
pkg=$work/t3-companion-$platform-$arch

umask 077
mkdir -p "$root/bin" "$state" "$HOME/.local/bin"
chmod 700 "$state"

if [ "$platform" = macos ]; then
  uid=$(id -u)
  launchctl bootout "gui/$uid/$launchd_label" 2>/dev/null || true
  mkdir -p "$HOME/Library/LaunchAgents" "$HOME/Applications"
else
  mkdir -p "$(dirname "$unit")" "$HOME/.local/share/applications"
fi

for name in t3-companion-manager t3-companion-panel; do
  [ -f "$root/bin/$name" ] && cp -p "$root/bin/$name" "$root/bin/$name.prev"
  install -m 0755 "$pkg/bin/$name" "$root/bin/$name.next"
  mv -f "$root/bin/$name.next" "$root/bin/$name"
done

replace_dir() {
  rm -rf -- "$2.next"
  cp -R "$1" "$2.next"
  chmod -R u+rwX,go+rX "$2.next"
  if [ -d "$2" ]; then
    rm -rf -- "$3"
    mv "$2" "$3"
  fi
  mv "$2.next" "$2"
}

has_omarchy=false
if [ "$platform" = linux ]; then
  # The plugin's helper is also the launcher's entry point, so it is kept outside Omarchy too.
  replace_dir "$pkg/omarchy-plugin" "$root/omarchy-plugin" "$root/omarchy-plugin.prev"
  if [ -d "$HOME/.config/omarchy" ] && command -v omarchy >/dev/null; then
    has_omarchy=true
    mkdir -p "$(dirname "$plugin_dir")"
    replace_dir "$pkg/omarchy-plugin" "$plugin_dir" "$state/omarchy-plugin.prev"
  fi
else
  # Package a lightweight LSUIElement .app bundle so macOS treats it as a native menu bar app.
  bundle_next="$HOME/Applications/T3 Companion.app.next"
  rm -rf -- "$bundle_next"
  mkdir -p "$bundle_next/Contents/MacOS"
  cat >"$bundle_next/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>T3 Companion</string>
  <key>CFBundleDisplayName</key>
  <string>T3 Companion</string>
  <key>CFBundleIdentifier</key>
  <string>$launchd_label</string>
  <key>CFBundleVersion</key>
  <string>${tag:-0.1.0}</string>
  <key>CFBundleShortVersionString</key>
  <string>${tag:-0.1.0}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleExecutable</key>
  <string>t3-companion-launcher</string>
  <key>LSUIElement</key>
  <true/>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF
  cat >"$bundle_next/Contents/MacOS/t3-companion-launcher" <<EOF
#!/bin/sh
export T3_COMPANION_LIVE=1
exec "$root/bin/t3-companion-manager" "$config"
EOF
  chmod 755 "$bundle_next/Contents/MacOS/t3-companion-launcher"
  sign_id=${T3_COMPANION_CODESIGN_IDENTITY:--}
  if command -v codesign >/dev/null; then
    codesign --force --sign "$sign_id" "$root/bin/t3-companion-manager" "$root/bin/t3-companion-panel" >/dev/null 2>&1 || true
    codesign --force --deep --sign "$sign_id" "$bundle_next" >/dev/null 2>&1 || true
  fi
  rm -rf -- "$app_bundle"
  mv "$bundle_next" "$app_bundle"
fi

runtime_file=$HOME/.t3/userdata/server-runtime.json
server_running() {
  python3 - "$runtime_file" <<'EOF'
import json, os, sys
try:
    os.kill(int(json.load(open(sys.argv[1]))["pid"]), 0)
except (OSError, ValueError, KeyError, TypeError):
    sys.exit(1)
EOF
}

# Opens the desktop app when there is one, otherwise the running server's web UI.
if [ "$platform" = macos ]; then
  cat >"$root/bin/t3-open" <<EOF
#!/bin/sh
if [ -n "\${1:-}" ]; then
  open -b com.t3tools.t3code "\$@" 2>/dev/null && exit 0
  open -b com.t3tools.t3code.nightly "\$@" 2>/dev/null && exit 0
else
  open -b com.t3tools.t3code 2>/dev/null && exit 0
  open -b com.t3tools.t3code.nightly 2>/dev/null && exit 0
fi
for app in "/Applications"/T3\\ Code*.app "$HOME/Applications"/T3\\ Code*.app; do
  if [ -d "\$app" ]; then
    if [ -n "\${1:-}" ]; then exec open -a "\$app" "\$@"; fi
    exec open -a "\$app"
  fi
done
origin=\$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["origin"])' "$runtime_file") || exit 1
if [ -n "\${1:-}" ]; then
  exec open "\$origin/\${1#t3code://threads/}"
fi
exec open "\$origin"
EOF
else
  cat >"$root/bin/t3-open" <<EOF
#!/bin/sh
app="$HOME/.local/share/t3code/T3-Code.AppImage"
if [ -x "\$app" ]; then exec "\$app" "\$@"; fi
origin=\$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["origin"])' "$runtime_file") || exit 1
exec xdg-open "\$origin/\${1#t3code://threads/}"
EOF
fi
chmod 755 "$root/bin/t3-open"

if [ ! -f "$config" ]; then
  server_running || die "start T3 Code as a server first: 't3 service install' keeps it running in the background ('t3 serve' runs it in a terminal; the desktop app works too), then rerun this installer"
  session=$state/session.json
  if [ ! -s "$session" ]; then
    command -v t3 >/dev/null || die "the t3 CLI is needed to authorize the companion on this machine's T3 server"
    t3 auth session issue --scope orchestration:read --scope orchestration:operate --subject mcp-client \
      --label "T3 Companion on $(hostname)" --ttl 365d --json </dev/null >"$session.next" \
      || die "t3 auth session issue failed; run it with the t3 that matches your running server, saving its --json output to $session, then rerun this installer"
    python3 -c 'import json,sys; assert json.load(open(sys.argv[1]))["token"]' "$session.next" \
      || die "t3 auth session issue did not return a token"
    mv "$session.next" "$session"
  fi
  python3 - "$config" "$root" "$state" "$omarchy_shell" "$(hostname)" "$updates_repo" "$platform" <<'EOF'
import json, sys
from pathlib import Path
config, root, state, shell, host, updates_repo, platform = sys.argv[1:]
home = Path.home()
app = home / ".local/share/t3code/T3-Code.AppImage"
use_appimage = platform == "linux" and app.exists()
value = {
    "live": True,
    "variant": "rs-fused-fltkrust",
    "root": root,
    "binaries": {"fltkrust": f"{root}/bin/t3-companion-panel"},
    "appExecutable": str(app) if use_appimage else f"{root}/bin/t3-open",
    "managerRuntimeFile": f"{state}/runtime.json",
    "preferencesFile": f"{state}/preferences.json",
    "servers": [{
        "label": host,
        "runtimeFile": str(home / ".t3/userdata/server-runtime.json"),
        "tokenFile": f"{state}/session.json",
        "canSend": True,
    }],
    "presentation": "auto",
    "omarchyConfigFile": shell,
    "barStatusFile": f"{state}/bar-status.json",
}
if use_appimage and updates_repo:
    value["updates"] = {"repository": updates_repo, "stateFile": f"{state}/updates.json", "checkMinutes": 30, "restartWindow": [3, 7]}
Path(config).write_text(json.dumps(value, indent=1) + "\n")
EOF
  say "wrote $config"
elif [ -n "$updates" ] && [ "$platform" = linux ]; then
  # An explicit T3_COMPANION_UPDATES switches the channel of an existing install.
  python3 - "$config" "$state" "$updates_repo" <<'EOF'
import json, sys
from pathlib import Path
config, state, updates_repo = sys.argv[1:]
value = json.loads(Path(config).read_text())
if updates_repo:
    current = value.get("updates") or {"stateFile": f"{state}/updates.json", "checkMinutes": 30, "restartWindow": [3, 7]}
    value["updates"] = {**current, "repository": updates_repo}
else:
    value.pop("updates", None)
Path(config).write_text(json.dumps(value, indent=1) + "\n")
EOF
  say "kept existing $config, T3 updates: ${updates_repo:-off}"
else
  say "kept existing $config"
fi

launcher=$HOME/.local/bin/t3-companion-live
if [ "$platform" = macos ]; then
  cat >"$plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>$launchd_label</string>
  <key>ProgramArguments</key>
  <array>
    <string>$app_bundle/Contents/MacOS/t3-companion-launcher</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>T3_COMPANION_LIVE</key>
    <string>1</string>
    <key>PATH</key>
    <string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>StandardOutPath</key>
  <string>$state/manager.log</string>
  <key>StandardErrorPath</key>
  <string>$state/manager.log</string>
</dict>
</plist>
EOF
  chmod 644 "$plist"

  cat >"$launcher" <<EOF
#!/bin/sh
cmd="\${1:-open}"
if [ "\$cmd" = check ]; then exec "$root/bin/t3-companion-manager" --check "$config"; fi
if [ "\$cmd" = logs ]; then exec tail -f "$state/manager.log"; fi
uid=\$(id -u)
launchctl print "gui/\$uid/$launchd_label" >/dev/null 2>&1 || launchctl bootstrap "gui/\$uid" "$plist" 2>/dev/null || true
exec python3 - "\$cmd" "$state/runtime.json" <<'PY'
import json, sys, time, urllib.parse, urllib.request
from pathlib import Path
cmd, runtime_path = sys.argv[1], Path(sys.argv[2])
if cmd not in ("open", "close", "toggle", "app", "refresh", "quit"):
    raise SystemExit("Usage: t3-companion-live [open|close|toggle|app|refresh|check|logs|quit]")
for _ in range(40):
    try:
        origin = json.loads(runtime_path.read_text())["origin"]
        parsed = urllib.parse.urlsplit(origin)
        if parsed.scheme != "http" or parsed.hostname != "127.0.0.1" or not parsed.port:
            raise SystemExit("Invalid companion runtime origin")
        route = "/rpc" if cmd == "app" else "/control"
        req = urllib.request.Request(origin + route, json.dumps({"type": cmd}).encode(), {"Content-Type": "application/json"})
        with urllib.request.urlopen(req, timeout=10) as r:
            if r.status == 200:
                raise SystemExit(0)
    except (OSError, ValueError, KeyError):
        time.sleep(0.25)
raise SystemExit("T3 Companion is unavailable")
PY
EOF
  chmod 755 "$launcher"

  uid=$(id -u)
  launchctl bootstrap "gui/$uid" "$plist"
else
  if [ ! -f "$unit" ]; then
    cat >"$unit" <<EOF
[Unit]
Description=T3 Companion
After=graphical-session.target
PartOf=graphical-session.target

[Service]
Type=simple
KillMode=process
Environment=T3_COMPANION_LIVE=1
ExecStart=$root/bin/t3-companion-manager $config
Restart=on-failure
RestartSec=15
TimeoutStopSec=10

[Install]
WantedBy=graphical-session.target
EOF
    chmod 644 "$unit"
  fi

  cat >"$launcher" <<EOF
#!/bin/sh
if [ "\${1:-}" = check ]; then exec "$root/bin/t3-companion-manager" --check "$config"; fi
exec /usr/bin/python3 "$root/omarchy-plugin/bin/t3-companion-plugin" open
EOF
  chmod 755 "$launcher"
  cat >"$HOME/.local/share/applications/t3-companion-live.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=T3 Companion
Comment=Recent T3 threads and quick replies
Comment[es]=Hilos recientes de T3 y respuestas rápidas
Exec=$launcher
Icon=utilities-terminal
Terminal=false
Categories=Development;
StartupNotify=false
EOF
  chmod 644 "$HOME/.local/share/applications/t3-companion-live.desktop"

  systemctl --user daemon-reload
  grep -q '^\[Install\]' "$unit" && systemctl --user enable t3-companion-live.service >/dev/null 2>&1 || true
  # KillMode=process keeps a T3 window opened by the companion running across this restart.
  systemctl --user restart t3-companion-live.service

  if $has_omarchy && ! grep -q "\"$plugin_id\"" "$omarchy_shell" 2>/dev/null; then
    OMARCHY_PATH=${OMARCHY_PATH:-/usr/share/omarchy} omarchy bar put "$plugin_id" </dev/null || say "add it to the bar with: omarchy bar put $plugin_id"
  fi
fi

installed=${tag:-$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$repo/releases/latest" </dev/null | sed 's|.*/||')}
say "installed $installed for $platform-$arch"
if command -v timeout >/dev/null; then
  timeout 30 "$root/bin/t3-companion-manager" --check "$config" || say "the connection check failed"
else
  "$root/bin/t3-companion-manager" --check "$config" || say "the connection check failed"
fi
