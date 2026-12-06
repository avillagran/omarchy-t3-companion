#!/usr/bin/env bash
# Installs or updates the T3 Companion from this repository's latest GitHub release.
# Usage: curl -fsSL https://github.com/avillagran/omarchy-t3-companion/releases/latest/download/install.sh | bash
# T3_COMPANION_UPDATES picks which T3 desktop builds the companion installs:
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
root=$HOME/.local/share/t3-companion-live
state=$HOME/.local/state/t3-companion-live
config=$state/config.json
unit=$HOME/.config/systemd/user/t3-companion-live.service
omarchy_shell=$HOME/.config/omarchy/shell.json
plugin_dir=$HOME/.config/omarchy/plugins/omarchy-t3-companion

die() { echo "t3-companion: $*" >&2; exit 1; }
say() { echo "t3-companion: $*"; }

[ "$(uname -s)" = Linux ] || die "only Linux builds are published"
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) die "no build for $(uname -m)" ;;
esac
for tool in curl python3 systemctl tar sha256sum; do
  command -v "$tool" >/dev/null || die "$tool is required"
done

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
asset=t3-companion-linux-$arch.tar.gz
if [ -n "$tag" ]; then
  base=https://github.com/$repo/releases/download/$tag
else
  base=https://github.com/$repo/releases/latest/download
fi
for file in "$asset" "$asset.sha256"; do
  curl -fsSL --retry 3 -o "$work/$file" "$base/$file" </dev/null || die "could not download $base/$file"
done
(cd "$work" && sha256sum --quiet -c "$asset.sha256") || die "checksum mismatch for $asset"
tar -xzf "$work/$asset" -C "$work"
pkg=$work/t3-companion-linux-$arch

umask 077
mkdir -p "$root/bin" "$state" "$(dirname "$unit")" "$HOME/.local/bin" "$HOME/.local/share/applications"
chmod 700 "$state"

for name in t3-companion-manager t3-companion-panel; do
  [ -f "$root/bin/$name" ] && cp -p "$root/bin/$name" "$root/bin/$name.prev"
  install -m 0755 "$pkg/bin/$name" "$root/bin/$name.next"
  mv -f "$root/bin/$name.next" "$root/bin/$name"
done

# The plugin's helper is also the launcher's entry point, so it is kept outside Omarchy too.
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
replace_dir "$pkg/omarchy-plugin" "$root/omarchy-plugin" "$root/omarchy-plugin.prev"
has_omarchy=false
if [ -d "$HOME/.config/omarchy" ] && command -v omarchy >/dev/null; then
  has_omarchy=true
  mkdir -p "$(dirname "$plugin_dir")"
  replace_dir "$pkg/omarchy-plugin" "$plugin_dir" "$state/omarchy-plugin.prev"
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
cat >"$root/bin/t3-open" <<EOF
#!/bin/sh
app="$HOME/.local/share/t3code/T3-Code.AppImage"
if [ -x "\$app" ]; then exec "\$app" "\$@"; fi
origin=\$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["origin"])' "$runtime_file") || exit 1
exec xdg-open "\$origin/\${1#t3code://threads/}"
EOF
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
  python3 - "$config" "$root" "$state" "$omarchy_shell" "$(hostname)" "$updates_repo" <<'EOF'
import json, sys
from pathlib import Path
config, root, state, shell, host, updates_repo = sys.argv[1:]
home = Path.home()
app = home / ".local/share/t3code/T3-Code.AppImage"
value = {
    "live": True,
    "variant": "rs-fused-fltkrust",
    "root": root,
    "binaries": {"fltkrust": f"{root}/bin/t3-companion-panel"},
    "appExecutable": str(app) if app.exists() else f"{root}/bin/t3-open",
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
if app.exists() and updates_repo:
    value["updates"] = {"repository": updates_repo, "stateFile": f"{state}/updates.json", "checkMinutes": 30, "restartWindow": [3, 7]}
Path(config).write_text(json.dumps(value, indent=1) + "\n")
EOF
  say "wrote $config"
elif [ -n "$updates" ]; then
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

launcher=$HOME/.local/bin/t3-companion-live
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

installed=${tag:-$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$repo/releases/latest" </dev/null | sed 's|.*/||')}
say "installed $installed for $arch"
timeout 30 "$root/bin/t3-companion-manager" --check "$config" || say "the connection check failed; see: journalctl --user -u t3-companion-live"
