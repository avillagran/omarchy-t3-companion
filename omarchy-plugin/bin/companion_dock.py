"""Show the T3 Code window as a drop-down panel under its Omarchy bar button."""
import json
import os
from pathlib import Path
import subprocess
import time

from companion_anchor import hypr_json, placement

APP_CLASS = "com.t3tools.T3Code"
HIDDEN = "special:t3panel"
TAG = "t3-companion-panel"
WIDTH = 1100
HEIGHT_SHARE = 0.8
STATE = Path.home() / ".local/state/t3-companion-live/dock.json"
ANCHOR = Path.home() / ".local/state/t3-companion-live/dock-anchor.json"


def read_state():
    try:
        value = json.loads(STATE.read_text())
        return value if isinstance(value, dict) else {}
    except (OSError, ValueError):
        return {}


def write_state(**changes):
    value = {**read_state(), **changes}
    tmp = STATE.with_suffix(".tmp")
    tmp.write_text(json.dumps(value))
    os.replace(tmp, STATE)


def panel_mode():
    return read_state().get("mode") == "panel"


def remember_anchor(anchor):
    if anchor:
        ANCHOR.write_text(json.dumps(anchor))
        return anchor
    try:
        return json.loads(ANCHOR.read_text())
    except (OSError, ValueError):
        return None


def find_window():
    clients = [c for c in hypr_json("clients")
               if APP_CLASS in (c.get("class"), c.get("initialClass")) and c.get("mapped", True)]
    return min(clients, key=lambda c: c.get("focusHistoryID", 1 << 30), default=None)


def lua(expression):
    subprocess.run(["hyprctl", "eval", expression], check=True, capture_output=True, timeout=3)


def visible(window):
    if window["workspace"]["name"].startswith("special:"):
        return False
    return any(m["activeWorkspace"]["name"] == window["workspace"]["name"] for m in hypr_json("monitors"))


def sync():
    window = find_window()
    write_state(opened=bool(window and panel_mode() and visible(window)))


def chrome(address, on):
    target = f'window = "address:{address}"'
    if on:
        # A config reload forgets the rule, so it is registered on every show. Omarchy 4.6
        # loads hyprbars only once a workspace floats, and the field is unknown until then.
        lua(f'if hl.plugin and hl.plugin.hyprbars then hl.window_rule({{ name = "{TAG}", '
            f'match = {{ tag = "{TAG}" }}, ["hyprbars:no_bar"] = true }}) end')
    lua(f'hl.dispatch(hl.dsp.window.tag({{ tag = "{"+" if on else "-"}{TAG}", {target} }}))')


def wait_window(launch):
    launch()
    for _ in range(100):
        window = find_window()
        if window:
            return window
        time.sleep(0.3)
    raise SystemExit("T3 Code did not open a window")


def show(anchor, launch):
    write_state(mode="panel")
    window = find_window() or wait_window(launch)
    address = window["address"]
    anchor = remember_anchor(anchor)
    monitors = hypr_json("monitors")
    monitor = next((m for m in monitors if anchor and m["name"] == anchor["screen"]), None) \
        or next((m for m in monitors if m.get("focused")), monitors[0])
    if not anchor:
        anchor = {"position": "top", "barSize": 0, "x": monitor["width"] / monitor["scale"] / 2, "y": 0,
                  "width": 0, "height": 0}
    height = monitor["height"] / monitor["scale"] - sum(monitor.get("reserved", [0, 0, 0, 0])[1::2])
    x, y, width, height = placement(anchor, monitor, (WIDTH, int(height * HEIGHT_SHARE)))
    target = f'window = "address:{address}"'
    workspace = monitor["activeWorkspace"]["id"]
    steps = []
    if window["workspace"]["name"] != monitor["activeWorkspace"]["name"]:
        steps.append(f'hl.dispatch(hl.dsp.window.move({{ workspace = "{int(workspace)}", follow = false, {target} }}))')
    if not window.get("floating"):
        steps.append(f'hl.dispatch(hl.dsp.window.float({{ action = "on", {target} }}))')
    steps += [
        f"hl.dispatch(hl.dsp.window.resize({{ x = {width}, y = {height}, relative = false, {target} }}))",
        f"hl.dispatch(hl.dsp.window.move({{ x = {x}, y = {y}, relative = false, {target} }}))",
        f"hl.dispatch(hl.dsp.focus({{ {target} }}))",
        f'hl.dispatch(hl.dsp.window.alter_zorder({{ mode = "top", {target} }}))',
    ]
    chrome(address, True)
    lua(";".join(steps))
    sync()


def hide():
    window = find_window()
    if window:
        target = f'window = "address:{window["address"]}"'
        steps = [f'hl.dispatch(hl.dsp.window.move({{ workspace = "{HIDDEN}", follow = false, {target} }}))']
        # Focus would stay on the hidden window and the next window would open beside it.
        # Hyprland 0.57 leaves the id out of special workspaces.
        current = window["workspace"].get("id")
        if type(current) is int and current > 0:
            steps.append(f'hl.dispatch(hl.dsp.focus({{ workspace = "{current}" }}))')
        lua(";".join(steps))
    sync()


def toggle(anchor, launch):
    window = find_window()
    if window and panel_mode() and visible(window) and hypr_json("activewindow").get("address") == window["address"]:
        hide()
    else:
        show(anchor, launch)


def focus():
    """Raise the open T3 window. Hyprland ignores Electron's own activation request."""
    window = find_window()
    if not window:
        return False
    target = f'window = "address:{window["address"]}"'
    steps = []
    if window["workspace"]["name"].startswith("special:"):
        workspace = next(m for m in hypr_json("monitors") if m.get("focused"))["activeWorkspace"]["id"]
        steps.append(f'hl.dispatch(hl.dsp.window.move({{ workspace = "{int(workspace)}", follow = false, {target} }}))')
    steps.append(f"hl.dispatch(hl.dsp.focus({{ {target} }}))")
    if window.get("floating"):
        steps.append(f'hl.dispatch(hl.dsp.window.alter_zorder({{ mode = "top", {target} }}))')
    lua(";".join(steps))
    return True


def release():
    """Leave panel mode: the window goes back to the focused workspace, tiled."""
    write_state(mode="window")
    window = find_window()
    if window:
        address = window["address"]
        workspace = next(m for m in hypr_json("monitors") if m.get("focused"))["activeWorkspace"]["id"]
        target = f'window = "address:{address}"'
        chrome(address, False)
        lua(f'hl.dispatch(hl.dsp.window.move({{ workspace = "{int(workspace)}", follow = false, {target} }}));'
            f'hl.dispatch(hl.dsp.window.float({{ action = "off", {target} }}));'
            f"hl.dispatch(hl.dsp.focus({{ {target} }}))")
    sync()
