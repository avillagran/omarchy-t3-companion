use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub working: u64,
    pub waiting: u64,
    pub done: u64,
    pub failed: u64,
    pub partial: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateInfo {
    pub installed: Option<String>,
    pub pending_restart: bool,
    pub has_previous: bool,
    pub patches_ok: u64,
    pub patches_total: u64,
    pub problems: Vec<String>,
    pub busy: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayState {
    pub connected: bool,
    pub panel_open: bool,
    pub default_action: String,
    pub summary: String,
    pub counts: Counts,
    pub update: UpdateInfo,
}

impl TrayState {
    pub fn apply(&mut self, v: &Value) {
        if let Some(s) = v["summary"].as_str() {
            self.summary = s.to_owned();
        }
        if let Some(a) = v["defaultAction"].as_str() {
            self.default_action = a.to_owned();
        }
        if let Some(c) = v["connected"].as_bool() {
            self.connected = c;
        }
        if let Some(open) = v["panelOpen"].as_bool() {
            self.panel_open = open;
        }
        if let Some(counts) = v["counts"].as_object() {
            self.counts.working = counts.get("working").and_then(Value::as_u64).unwrap_or(0);
            self.counts.waiting = counts.get("waiting").and_then(Value::as_u64).unwrap_or(0);
            self.counts.done = counts.get("done").and_then(Value::as_u64).unwrap_or(0);
            self.counts.failed = counts.get("failed").and_then(Value::as_u64).unwrap_or(0);
            self.counts.partial = counts
                .get("partial")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        }
        if let Some(u) = v["update"].as_object() {
            self.update.installed = u
                .get("installed")
                .and_then(Value::as_str)
                .map(str::to_owned);
            self.update.pending_restart = u
                .get("pendingRestart")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            self.update.has_previous = u
                .get("hasPrevious")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            self.update.patches_ok = u.get("patchesOk").and_then(Value::as_u64).unwrap_or(0);
            self.update.patches_total = u.get("patchesTotal").and_then(Value::as_u64).unwrap_or(0);
            self.update.problems = u
                .get("problems")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|p| p["name"].as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            self.update.busy = u.get("busy").and_then(Value::as_str).map(str::to_owned);
            self.update.error = u.get("error").and_then(Value::as_str).map(str::to_owned);
        }
    }

    pub fn status_line(&self, spanish: bool) -> String {
        if !self.connected {
            return if spanish {
                "T3 · Sin conexión".into()
            } else {
                "T3 · Offline".into()
            };
        }
        let mut parts = vec!["T3".to_string()];
        if spanish {
            parts.push(format!("{} trabajando", self.counts.working));
            parts.push(format!("{} esperando", self.counts.waiting));
            parts.push(format!("{} listos", self.counts.done));
            if self.counts.failed > 0 {
                parts.push(format!("{} fallidos", self.counts.failed));
            }
            if self.counts.partial {
                parts.push("parcial".into());
            }
        } else {
            parts.push(format!("{} working", self.counts.working));
            parts.push(format!("{} waiting", self.counts.waiting));
            parts.push(format!("{} done", self.counts.done));
            if self.counts.failed > 0 {
                parts.push(format!("{} failed", self.counts.failed));
            }
            if self.counts.partial {
                parts.push("partial".into());
            }
        }
        parts.join(" · ")
    }

    pub fn tooltip(&self, spanish: bool) -> String {
        let mut lines = vec![self.status_line(spanish)];
        if let Some(installed) = &self.update.installed {
            let ver = installed.trim_start_matches('v');
            if self.update.patches_total > 0 {
                lines.push(if spanish {
                    format!(
                        "T3 {ver} · {}/{} parches",
                        self.update.patches_ok, self.update.patches_total
                    )
                } else {
                    format!(
                        "T3 {ver} · {}/{} patches",
                        self.update.patches_ok, self.update.patches_total
                    )
                });
            } else {
                lines.push(format!("T3 {ver}"));
            }
        }
        if !self.update.problems.is_empty() {
            lines.push(format!("⚠ {}", self.update.problems.join(", ")));
        }
        if self.update.pending_restart {
            lines.push(if spanish {
                "Actualización lista al reiniciar T3".into()
            } else {
                "Update ready on T3 restart".into()
            });
        }
        if let Some(error) = &self.update.error {
            lines.push(error.clone());
        }
        lines.join("\n")
    }
}

pub fn pill_text(n: u64) -> String {
    if n > 99 {
        "99+".into()
    } else {
        n.to_string()
    }
}

/// Renders the menu bar / tray icon as RGBA at 2x Retina height (44px).
/// When `wide` is true (macOS menu bar), draws the Omarchy-style T3 mark plus
/// stacked working (blue) / done (green) pills and optional waiting (yellow) / failed (red) pills.
pub fn render_icon(state: &TrayState, wide: bool) -> (Vec<u8>, u32, u32) {
    const H: u32 = 44;
    const BASE_W: u32 = 44;

    let work_str = pill_text(state.counts.working);
    let done_str = pill_text(state.counts.done);
    let wait_str = pill_text(state.counts.waiting);
    let fail_str = pill_text(state.counts.failed);

    let show_pills = wide && state.connected;
    let stack_w = pill_width(&work_str).max(pill_width(&done_str));
    let wait_w = if state.counts.waiting > 0 {
        pill_width(&wait_str)
    } else {
        0
    };
    let fail_w = if state.counts.failed > 0 {
        pill_width(&fail_str)
    } else {
        0
    };

    let mut total_w = BASE_W;
    if show_pills {
        total_w += 4 + stack_w;
        if wait_w > 0 {
            total_w += 4 + wait_w;
        }
        if fail_w > 0 {
            total_w += 4 + fail_w;
        }
        total_w += 2;
    }

    let mut buf = vec![0u8; (total_w * H * 4) as usize];

    // T3 dark rounded chip (legible on both light and dark macOS menu bars).
    fill_round_rect(&mut buf, total_w, H, 2, 4, 40, 36, 9, [27, 28, 34, 238]);
    stroke_round_rect(&mut buf, total_w, H, 2, 4, 40, 36, 9, [62, 65, 78, 220]);

    // "T3" monogram centered inside the chip (2x scaled 5x7 font -> 10x14 per glyph).
    let fg = if state.connected {
        [218, 152, 44, 255]
    } else {
        [130, 134, 148, 255]
    };
    draw_text(&mut buf, total_w, H, "T3", 10, 15, 2, 2, fg);

    // Status dot on top-right of the T3 chip.
    let dot_color = if !state.connected {
        None
    } else if state.counts.failed > 0
        || state.update.error.is_some()
        || !state.update.problems.is_empty()
    {
        Some([248, 113, 113, 255])
    } else if state.counts.waiting > 0 {
        Some([250, 204, 21, 255])
    } else if state.counts.working > 0 {
        Some([96, 165, 250, 255])
    } else if state.update.pending_restart {
        Some([74, 222, 128, 255])
    } else {
        None
    };
    if let Some(color) = dot_color {
        fill_circle(&mut buf, total_w, H, 36, 10, 4, color);
    }

    if show_pills {
        let mut x = BASE_W + 4;
        // Top pill: working (blue)
        draw_pill(
            &mut buf,
            total_w,
            H,
            x,
            2,
            stack_w,
            19,
            [96, 165, 250, 255],
            &work_str,
        );
        // Bottom pill: done (green)
        draw_pill(
            &mut buf,
            total_w,
            H,
            x,
            23,
            stack_w,
            19,
            [74, 222, 128, 255],
            &done_str,
        );
        x += stack_w;
        if wait_w > 0 {
            x += 4;
            draw_pill(
                &mut buf,
                total_w,
                H,
                x,
                12,
                wait_w,
                20,
                [250, 204, 21, 255],
                &wait_str,
            );
            x += wait_w;
        }
        if fail_w > 0 {
            x += 4;
            draw_pill(
                &mut buf,
                total_w,
                H,
                x,
                12,
                fail_w,
                20,
                [248, 113, 113, 255],
                &fail_str,
            );
        }
    }

    (buf, total_w, H)
}

fn pill_width(text: &str) -> u32 {
    let chars = text.chars().count() as u32;
    (chars * 10 + (chars.saturating_sub(1)) * 2 + 12).max(28)
}

#[allow(clippy::too_many_arguments)]
fn draw_pill(
    buf: &mut [u8],
    bw: u32,
    bh: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    bg: [u8; 4],
    text: &str,
) {
    fill_round_rect(buf, bw, bh, x, y, w, h, 5, bg);
    let chars = text.chars().count() as u32;
    let tw = chars * 10 + chars.saturating_sub(1) * 2;
    let tx = x + w.saturating_sub(tw) / 2;
    let ty = y + h.saturating_sub(14) / 2;
    draw_text(buf, bw, bh, text, tx, ty, 2, 2, [17, 18, 23, 255]);
}

fn put_px(buf: &mut [u8], bw: u32, bh: u32, x: u32, y: u32, color: [u8; 4]) {
    if x >= bw || y >= bh {
        return;
    }
    let idx = ((y * bw + x) * 4) as usize;
    let a = color[3] as u32;
    if a == 255 || buf[idx + 3] == 0 {
        buf[idx..idx + 4].copy_from_slice(&color);
        return;
    }
    let inv = 255 - a;
    for c in 0..3 {
        buf[idx + c] = ((color[c] as u32 * a + buf[idx + c] as u32 * inv) / 255) as u8;
    }
    buf[idx + 3] = (a + (buf[idx + 3] as u32 * inv) / 255).min(255) as u8;
}

fn inside_round_rect(lx: u32, ly: u32, w: u32, h: u32, r: u32) -> bool {
    let r = r.min(w / 2).min(h / 2);
    let dx = if lx < r {
        r - lx
    } else if lx >= w - r {
        lx - (w - r - 1)
    } else {
        0
    };
    let dy = if ly < r {
        r - ly
    } else if ly >= h - r {
        ly - (h - r - 1)
    } else {
        0
    };
    dx * dx + dy * dy <= r * r
}

#[allow(clippy::too_many_arguments)]
fn fill_round_rect(
    buf: &mut [u8],
    bw: u32,
    bh: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    r: u32,
    color: [u8; 4],
) {
    for ly in 0..h {
        for lx in 0..w {
            if inside_round_rect(lx, ly, w, h, r) {
                put_px(buf, bw, bh, x + lx, y + ly, color);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_round_rect(
    buf: &mut [u8],
    bw: u32,
    bh: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    r: u32,
    color: [u8; 4],
) {
    for ly in 0..h {
        for lx in 0..w {
            if inside_round_rect(lx, ly, w, h, r)
                && (lx == 0
                    || ly == 0
                    || lx + 1 == w
                    || ly + 1 == h
                    || !inside_round_rect(lx.saturating_sub(1), ly, w, h, r)
                    || !inside_round_rect(lx + 1, ly, w, h, r)
                    || !inside_round_rect(lx, ly.saturating_sub(1), w, h, r)
                    || !inside_round_rect(lx, ly + 1, w, h, r))
            {
                put_px(buf, bw, bh, x + lx, y + ly, color);
            }
        }
    }
}

fn fill_circle(buf: &mut [u8], bw: u32, bh: u32, cx: u32, cy: u32, r: u32, color: [u8; 4]) {
    let r2 = (r * r) as i32;
    let ri = r as i32;
    for dy in -ri..=ri {
        for dx in -ri..=ri {
            if dx * dx + dy * dy <= r2 {
                let px = cx as i32 + dx;
                let py = cy as i32 + dy;
                if px >= 0 && py >= 0 {
                    put_px(buf, bw, bh, px as u32, py as u32, color);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    buf: &mut [u8],
    bw: u32,
    bh: u32,
    text: &str,
    mut x: u32,
    y: u32,
    scale: u32,
    gap: u32,
    color: [u8; 4],
) {
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (ry, row) in rows.iter().enumerate() {
            for rx in 0..5u32 {
                if (row >> (4 - rx)) & 1 == 1 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            put_px(
                                buf,
                                bw,
                                bh,
                                x + rx * scale + sx,
                                y + (ry as u32) * scale + sy,
                                color,
                            );
                        }
                    }
                }
            }
        }
        x += 5 * scale + gap;
    }
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
        ],
        '+' => [
            0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        _ => [0; 7],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renders_compact_when_offline_and_wide_pills_when_connected() {
        let mut state = TrayState::default();
        let (buf, w, h) = render_icon(&state, true);
        assert_eq!((w, h), (44, 44));
        assert_eq!(buf.len(), (w * h * 4) as usize);

        state.apply(&json!({
            "connected": true,
            "counts": {"working": 2, "waiting": 1, "done": 12, "failed": 0}
        }));
        let (wide_buf, wide_w, wide_h) = render_icon(&state, true);
        assert!(wide_w > 44);
        assert_eq!(wide_h, 44);
        assert_eq!(wide_buf.len(), (wide_w * wide_h * 4) as usize);

        let (sq_buf, sq_w, sq_h) = render_icon(&state, false);
        assert_eq!((sq_w, sq_h), (44, 44));
        assert_eq!(sq_buf.len(), (sq_w * sq_h * 4) as usize);
    }

    #[test]
    fn formats_status_and_tooltip_for_live_and_offline() {
        let mut state = TrayState::default();
        assert_eq!(state.status_line(true), "T3 · Sin conexión");
        assert_eq!(state.status_line(false), "T3 · Offline");

        state.apply(&json!({
            "connected": true,
            "counts": {"working": 2, "waiting": 1, "done": 3, "failed": 0},
            "update": {"installed": "v0.1.15-nightly.20261207.5864", "pendingRestart": true, "patchesOk": 9, "patchesTotal": 10}
        }));
        let tip = state.tooltip(true);
        assert!(tip.contains("2 trabajando"));
        assert!(tip.contains("9/10 parches"));
        assert!(tip.contains("Actualización lista"));
    }
}
