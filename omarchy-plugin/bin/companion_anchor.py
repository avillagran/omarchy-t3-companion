"""Place the existing native viewer beside its Omarchy bar button."""
import json
import math
import re
import subprocess
import time


def read_anchor(text):
    value = json.loads(text)
    if not isinstance(value, dict) or not isinstance(value.get("screen"), str) or not value["screen"]:
        raise ValueError("Missing anchor screen")
    if value.get("position") not in ("top", "bottom", "left", "right"):
        raise ValueError("Invalid bar edge")
    for key in ("x", "y", "width", "height", "barSize"):
        number = value.get(key)
        if type(number) not in (int, float) or not math.isfinite(number) or abs(number) > 100000:
            raise ValueError("Invalid anchor geometry")
        if key in ("width", "height", "barSize") and number <= 0:
            raise ValueError("Invalid anchor size")
    return value


def placement(anchor, monitor, size):
    scale = monitor["scale"]
    width, height = monitor["width"] / scale, monitor["height"] / scale
    if monitor.get("transform", 0) in (1, 3, 5, 7):
        width, height = height, width
    left, top, right, bottom = monitor.get("reserved", [0, 0, 0, 0])
    edge = anchor["position"]
    if edge == "top":
        top = max(top, anchor["barSize"])
    elif edge == "bottom":
        bottom = max(bottom, anchor["barSize"])
    elif edge == "left":
        left = max(left, anchor["barSize"])
    else:
        right = max(right, anchor["barSize"])
    gap = 6
    pw = max(1, min(size[0], width - left - right - gap * 2))
    ph = max(1, min(size[1], height - top - bottom - gap * 2))
    x = anchor["x"] + anchor["width"] / 2 - pw / 2
    y = anchor["y"] + anchor["height"] / 2 - ph / 2
    if edge == "top":
        y = top + gap
    elif edge == "bottom":
        y = height - bottom - ph - gap
    elif edge == "left":
        x = left + gap
    else:
        x = width - right - pw - gap
    x = max(left + gap, min(x, width - right - pw - gap))
    y = max(top + gap, min(y, height - bottom - ph - gap))
    return tuple(round(v) for v in (monitor["x"] + x, monitor["y"] + y, pw, ph))


def popup_client(clients, pid):
    return next((c for c in clients if c.get("pid") == pid
                 and c.get("class") == "dev.t3.bench.omarchy.fltk"
                 and c.get("mapped") and c.get("floating")
                 and re.fullmatch(r"0x[0-9a-fA-F]+", c.get("address", ""))), None)


def hypr_json(command):
    return json.loads(subprocess.check_output(["hyprctl", "-j", command], timeout=3))


def dispatch(expression, legacy, argument):
    result = subprocess.run(["hyprctl", "dispatch", expression], capture_output=True, timeout=3)
    if result.returncode != 0 or result.stdout.strip() != b"ok":
        subprocess.run(["hyprctl", "dispatch", legacy, argument], check=True, capture_output=True, timeout=3)


def position_popup(anchor, pid):
    if type(pid) is not int or pid <= 0:
        return
    monitor = next((m for m in hypr_json("monitors") if m["name"] == anchor["screen"]), None)
    if monitor is None:
        return
    # The manager returns its child PID before the compositor maps the new window.
    for _ in range(60):
        client = popup_client(hypr_json("clients"), pid)
        if client:
            break
        time.sleep(0.05)
    else:
        raise RuntimeError("Native viewer did not map")
    x, y, width, height = placement(anchor, monitor, client["size"])
    window = "address:" + client["address"]
    workspace = monitor["activeWorkspace"]["id"]
    if client["workspace"]["id"] != workspace:
        dispatch(f'hl.dsp.window.move({{window="{window}",workspace="{int(workspace)}",follow=false}})',
                 "movetoworkspacesilent", f"{int(workspace)},{window}")
    if [width, height] != client["size"]:
        dispatch(f'hl.dsp.window.resize({{window="{window}",x={width},y={height}}})',
                 "resizewindowpixel", f"exact {width} {height},{window}")
    dispatch(f'hl.dsp.window.move({{window="{window}",x={x},y={y}}})',
             "movewindowpixel", f"exact {x} {y},{window}")
