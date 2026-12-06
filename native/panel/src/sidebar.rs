use fltk::{
    app, draw,
    enums::{Align, ColorDepth, Event, FrameType},
    image::RgbImage,
    prelude::*,
    widget::Widget,
};
use fltk_omarchy::{
    anim::{self, Anim, Ease},
    focus, paint,
    panel::KeyboardPanel,
    scroll::Scroll,
    theme::{self, Rgb},
    tr, ListModel, State, Subscription,
};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

type Select = Rc<dyn Fn(String)>;
struct Inner {
    model: ListModel<String, Value>,
    offset: i64,
    positions: Vec<i64>,
    scroll: Scroll,
    hover: Option<usize>,
    transitions: HashMap<usize, Anim<Rgb>>,
    icons: HashMap<(String, u32), RgbImage>,
    project_images: HashMap<String, Option<RgbImage>>,
    generation: u64,
    view_height: i32,
    follow_cursor: bool,
}
impl Inner {
    fn rebuild(&mut self) {
        self.positions.clear();
        self.positions.push(0);
        for index in 0..self.model.len() {
            let height = self
                .model
                .with_at(index, |v| {
                    if v["branch"].as_str().is_some_and(|b| !b.is_empty()) {
                        82
                    } else {
                        68
                    }
                })
                .unwrap_or(68);
            self.positions
                .push(self.positions.last().copied().unwrap_or(0) + height);
        }
    }
    fn height(&self, i: usize) -> i32 {
        (self.top(i + 1) - self.top(i)) as i32
    }
    fn top(&self, i: usize) -> i64 {
        self.positions
            .get(i)
            .copied()
            .unwrap_or_else(|| self.positions.last().copied().unwrap_or(0))
    }
    fn max(&self, h: i32) -> i64 {
        (self.positions.last().copied().unwrap_or(0) - i64::from(h)).max(0)
    }
    fn index(&self, y: i64) -> Option<usize> {
        if y < 0 {
            return None;
        }
        let index = self
            .positions
            .partition_point(|top| *top <= y)
            .saturating_sub(1);
        (index < self.model.len()).then_some(index)
    }
    fn icon(&mut self, kind: &str, color: Rgb, x: i32, y: i32, size: i32) {
        let key = (kind.to_owned(), color.0);
        if !self.icons.contains_key(&key) {
            use fltk_omarchy::gfx::{Canvas, Color, Path, Stroke};
            let k = size as f32 / 24.0;
            let path = match kind {
                "codex" | "claudeAgent" => super::provider_paths::provider(kind, size as f32),
                "working" => {
                    let mut path = Path::new();
                    for n in 0..8 {
                        let angle = n as f32 * std::f32::consts::TAU / 8.;
                        let (x, y) = (angle.cos(), angle.sin());
                        path = path
                            .move_to(12. + x * 6., 12. + y * 6.)
                            .line_to(12. + x * 10., 12. + y * 10.);
                    }
                    path.scale(k, k)
                }
                "monitor" => Path::rounded_rect(2., 3., 20., 14., [2.; 4])
                    .append(
                        &Path::new()
                            .move_to(8., 21.)
                            .line_to(16., 21.)
                            .move_to(12., 17.)
                            .line_to(12., 21.),
                    )
                    .scale(k, k),
                "pin" => Path::new()
                    .move_to(16., 9.)
                    .line_to(16., 3.)
                    .line_to(17., 3.)
                    .line_to(17., 2.)
                    .line_to(7., 2.)
                    .line_to(7., 3.)
                    .line_to(8., 3.)
                    .line_to(8., 9.)
                    .line_to(5., 12.)
                    .line_to(5., 15.)
                    .line_to(11., 15.)
                    .move_to(12., 15.)
                    .line_to(12., 22.)
                    .move_to(13., 15.)
                    .line_to(19., 15.)
                    .line_to(19., 12.)
                    .close()
                    .scale(k, k),
                "draft" => Path::new()
                    .move_to(12., 3.)
                    .line_to(5., 3.)
                    .line_to(3., 5.)
                    .line_to(3., 21.)
                    .line_to(21., 21.)
                    .line_to(21., 12.)
                    .move_to(10., 14.)
                    .line_to(11., 9.)
                    .line_to(19., 1.)
                    .line_to(24., 6.)
                    .line_to(16., 14.)
                    .close()
                    .move_to(16., 3.)
                    .line_to(21., 8.)
                    .scale(k, k),
                _ => return,
            };
            let mut canvas = Canvas::new(size as usize, size as usize);
            let paint = Color::rgba(
                color.r() as f32 / 255.,
                color.g() as f32 / 255.,
                color.b() as f32 / 255.,
                1.,
            );
            if matches!(kind, "codex" | "claudeAgent") {
                canvas.fill_even_odd(&path, paint)
            } else {
                canvas.stroke(&path, &Stroke::new(1.3), paint)
            }
            let mut pixels = Vec::new();
            canvas.to_rgba8(&mut pixels);
            if let Ok(image) = RgbImage::new(&pixels, size, size, ColorDepth::Rgba8) {
                self.icons.insert(key.clone(), image);
            }
        }
        if let Some(image) = self.icons.get_mut(&key) {
            image.draw(x, y, size, size);
        }
    }
}

pub struct Sidebar {
    widget: Widget,
    _subscriptions: Vec<Subscription>,
    inner: Rc<RefCell<Inner>>,
    panel: KeyboardPanel,
}
fltk::widget_extends!(Sidebar, Widget, widget);

impl Sidebar {
    pub fn sync_snapshot(&self, items: Vec<Value>) {
        let (previous_offset, anchor) = {
            let i = self.inner.borrow();
            let anchor = if i.offset == 0 {
                None
            } else {
                i.index(i.offset).and_then(|index| {
                    i.model
                        .key_at(index)
                        .map(|key| (key, i.offset - i.top(index)))
                })
            };
            (i.offset, anchor)
        };
        let model = self.inner.borrow().model.clone();
        model.sync_from(items);
        let mut i = self.inner.borrow_mut();
        i.rebuild();
        let offset = anchor
            .and_then(|(key, inset)| i.model.index_of_key(&key).map(|index| i.top(index) + inset))
            .unwrap_or(previous_offset);
        i.offset = offset.clamp(0, i.max(self.widget.h()));
        let shift = i.offset - previous_offset;
        if shift != 0 {
            i.scroll.shift(shift);
        }
        i.hover = None;
        i.transitions.clear();
        self.widget.clone().redraw();
    }
    pub fn diagnostics(&self) -> Value {
        let i = self.inner.borrow();
        serde_json::json!({"cursorIndex":self.panel.cursor_index(),"firstKey":i.model.key_at(0),"anchorKey":i.index(i.offset).and_then(|index|i.model.key_at(index)),"firstVisible":i.index(i.offset),"lastVisible":i.index(i.offset+i64::from(self.widget.h())-1).or_else(||i.model.len().checked_sub(1)),"scrollOffset":i.offset,"focused":self.panel.has_focus()})
    }
    pub fn new(
        model: &ListModel<String, Value>,
        selected: &State<Option<usize>>,
        on_select: impl Fn(String) + 'static,
    ) -> Self {
        let mut widget = Widget::default().with_size(420, 500);
        widget.set_frame(FrameType::NoBox);
        widget.set_visible_focus();
        let panel = KeyboardPanel::new(&tr!("Recent threads"));
        model.bind_panel(&panel);
        let labels = model.clone();
        panel.accessible_labels(move |id| {
            labels
                .index_of(id)
                .and_then(|i| {
                    labels.with_at(i, |v| {
                        format!(
                            "{}: {}",
                            v["project"].as_str().unwrap_or("Project"),
                            v["title"].as_str().unwrap_or("Thread")
                        )
                    })
                })
                .unwrap_or_default()
        });
        let inner = Rc::new(RefCell::new(Inner {
            model: model.clone(),
            offset: 0,
            positions: vec![0],
            scroll: Scroll::new().with_feel(fltk_omarchy::scroll::Feel::Adaptive),
            hover: None,
            transitions: HashMap::new(),
            icons: HashMap::new(),
            project_images: HashMap::new(),
            generation: theme::generation(),
            view_height: 0,
            follow_cursor: true,
        }));
        let open: Select = Rc::new(on_select);
        let choose = model.clone();
        let action = open.clone();
        panel.on_activate(move |id| {
            if let Some(key) = choose.index_of(id).and_then(|i| {
                choose.with_at(i, |v| v["threadId"].as_str().unwrap_or("").to_owned())
            }) {
                action(key)
            }
        });
        let i = inner.clone();
        let p = panel.clone();
        let state = selected.clone();
        let mut w = widget.clone();
        panel.on_change(move || {
            let index = p.cursor_index();
            if state.get() != index {
                state.set(index);
            }
            if let Some(index) = index {
                let mut i = i.borrow_mut();
                i.follow_cursor = true;
                let top = i.top(index);
                let bottom = top + i64::from(i.height(index));
                let h = i64::from(w.h());
                let offset = if top < i.offset {
                    top
                } else if bottom > i.offset + h {
                    bottom - h
                } else {
                    i.offset
                };
                if offset != i.offset {
                    i.offset = offset;
                    i.scroll.jump(offset);
                }
            }
            w.redraw();
        });
        let mut subs = Vec::new();
        let p = panel.clone();
        let m = model.clone();
        subs.push(selected.subscribe(move |index| {
            if p.cursor_index() != *index {
                if let Some(id) = index.and_then(|i| m.id_at(i)) {
                    p.select_only(id)
                } else {
                    p.set_cursor(None)
                }
            }
        }));
        let mut w = widget.clone();
        let inn = inner.clone();
        subs.push(model.subscribe(move |_, _| {
            inn.borrow_mut().rebuild();
            w.redraw();
        }));
        let inn = inner.clone();
        let p = panel.clone();
        widget.draw(move |w| {
            let mut i = inn.borrow_mut();
            let generation = theme::generation();
            if generation != i.generation {
                i.icons.clear();
                i.transitions.clear();
                i.generation = generation;
            }
            p.set_page_rows((w.h() / 68).max(1) as usize);
            if i.view_height != w.h() {
                if let Some(index) = p.cursor_index().filter(|_| i.follow_cursor) {
                    let top = i.top(index);
                    let bottom = top + i64::from(i.height(index));
                    if top < i.offset {
                        i.offset = top
                    } else if bottom > i.offset + i64::from(w.h()) {
                        i.offset = bottom - i64::from(w.h());
                    }
                    let offset = i.offset;
                    i.scroll.jump(offset);
                }
                i.view_height = w.h();
            }
            let max = i.max(w.h());
            let offset = i.offset;
            i.offset = i.scroll.position(offset, max);
            if i.scroll.running() {
                anim::request_redraw(w);
            }
            theme::with(|t| {
                let bg = t.palette.background;
                paint::fill(w.x(), w.y(), w.w(), w.h(), 0, bg);
                draw::push_clip(w.x(), w.y(), w.w(), w.h());
                let first = i.index(i.offset).unwrap_or(0);
                let mut top = (i.top(first) - i.offset) as i32;
                let mut visible = Vec::new();
                for index in first..i.model.len() {
                    let h = i.height(index);
                    if top + h > 0 && top < w.h() {
                        visible.push((index, top, h));
                    }
                    top += h;
                    if top >= w.h() {
                        break;
                    }
                }
                let mut active = Vec::new();
                for (index, top, height) in visible {
                    let row = i.model.with_at(index, Clone::clone).unwrap();
                    let x = w.x();
                    let y = w.y() + top;
                    let width = w.w() - 6;
                    let selected = i.model.id_at(index).is_some_and(|id| p.is_selected(id));
                    let hovered = i.hover == Some(index);
                    let has_draft = row["hasDraft"].as_bool().unwrap_or(false);
                    let unread = row["unread"].as_bool().unwrap_or(false);
                    let target = if selected {
                        t.palette.foreground.over(bg, 0.08)
                    } else if hovered {
                        t.palette.foreground.over(bg, 0.05)
                    } else if has_draft {
                        t.palette.orange.over(bg, 0.035)
                    } else {
                        bg
                    };
                    let fill = i.transitions.entry(index).or_default().get(
                        target,
                        anim::ms::INDICATOR,
                        Ease::OutCubic,
                        w,
                    );
                    active.push(index);
                    paint::fill(x, y, width, height - 2, 6, fill);
                    let mut left = x + 10;
                    if has_draft {
                        i.icon("draft", t.palette.yellow, left, y + 14, 14);
                        left += 20;
                    }
                    let badge = row["monogram"].as_str().unwrap_or("T3");
                    let project = row["project"].as_str().unwrap_or("t3code");
                    let title = row["title"].as_str().unwrap_or("");
                    // T3 project identity colors stay fixed across application themes.
                    let color = match row["projectColor"].as_str().unwrap_or("") {
                        "red" => Rgb(0xf87171),
                        "orange" => Rgb(0xfb923c),
                        "amber" => Rgb(0xfbbf24),
                        "yellow" => Rgb(0xfacc15),
                        "green" => Rgb(0x4ade80),
                        "emerald" => Rgb(0x34d399),
                        "sky" => Rgb(0x38bdf8),
                        "blue" => Rgb(0x60a5fa),
                        "indigo" => Rgb(0x818cf8),
                        "violet" => Rgb(0xa78bfa),
                        "pink" => Rgb(0xf472b6),
                        "rose" => Rgb(0xfb7185),
                        "lime" => Rgb(0xa3e635),
                        "purple" => Rgb(0xc084fc),
                        "fuchsia" => Rgb(0xe879f9),
                        "gray" => Rgb(0x9ca3af),
                        "teal" => Rgb(0x2dd4bf),
                        "cyan" => Rgb(0x22d3ee),
                        _ => t.palette.blue,
                    };
                    let icon_key = format!(
                        "{}:{}:{}:{}:{}",
                        row["environmentLabel"],
                        row["projectId"],
                        row["projectColor"],
                        row["projectIcon"],
                        row["projectImageRevision"]
                    );
                    if !i.project_images.contains_key(&icon_key) {
                        if i.project_images.len() >= 128 {
                            i.project_images.clear();
                        }
                        let image = if row["projectIcon"]["kind"] == "lucide" {
                            super::project_icons::lucide(
                                row["projectIcon"]["name"].as_str().unwrap_or("folder-code"),
                                color,
                                16,
                            )
                        } else {
                            row["projectImage"]
                                .as_str()
                                .and_then(|source| super::project_icons::decode(source, color, 16))
                        };
                        i.project_images.insert(icon_key.clone(), image);
                    }
                    if let Some(Some(image)) = i.project_images.get_mut(&icon_key) {
                        image.draw(left, y + 12, 16, 16);
                    } else if let Some(emoji) = row["projectIcon"]["emoji"].as_str() {
                        paint::text(emoji, left, y + 12, 16, 16, 14, false, color, Align::Center);
                    } else {
                        paint::fill(left, y + 12, 16, 16, 4, color.over(fill, 0.14));
                        paint::text(badge, left, y + 12, 16, 16, 9, true, color, Align::Center);
                    }
                    left += 22;
                    if row["pinned"].as_bool().unwrap_or(false) {
                        i.icon("pin", t.palette.muted, left, y + 13, 14);
                        left += 20;
                    }
                    let right = x + width - 10;
                    let state = super::thread_metadata::status_label(&row);
                    let status_w = if state.is_some() { 100 } else { 42 };
                    paint::text_elided(
                        project,
                        left,
                        y + 10,
                        (right - left - status_w).max(0),
                        22,
                        12,
                        false,
                        t.palette.muted,
                        Align::Left | Align::Inside,
                    );
                    let (label, color) = if let Some((label, kind)) = state {
                        (
                            label.to_owned(),
                            match kind {
                                "done" => t.palette.green,
                                "failed" => t.palette.red,
                                "waiting" => t.palette.yellow,
                                _ => t.palette.blue,
                            },
                        )
                    } else {
                        (
                            super::thread_metadata::relative_age(
                                super::thread_metadata::activity(&row),
                                SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_secs() as i64,
                            ),
                            t.palette.muted,
                        )
                    };
                    paint::text(
                        &label,
                        right - status_w,
                        y + 10,
                        status_w,
                        22,
                        12,
                        false,
                        color,
                        Align::Right | Align::Inside,
                    );
                    let branch = row["branch"].as_str().unwrap_or("");
                    let icon_y = if branch.is_empty() { y + 36 } else { y + 56 };
                    let providers = row["providers"].as_array();
                    let count = providers.map_or(1, Vec::len);
                    let working = row["inProgress"].as_bool().unwrap_or(false);
                    let icon_width = (count as i32 + 1 + i32::from(working)) * 19;
                    let mut icon_x = right - icon_width;
                    i.icon(
                        "monitor",
                        t.palette.muted.over(bg, 0.75),
                        icon_x,
                        icon_y,
                        14,
                    );
                    icon_x += 19;
                    if working {
                        i.icon(
                            "working",
                            t.palette.muted.over(bg, 0.65),
                            icon_x,
                            icon_y,
                            16,
                        );
                        icon_x += 19;
                    }
                    if let Some(providers) = providers {
                        for kind in providers {
                            let kind = kind.as_str().unwrap_or("codex");
                            let color = if kind == "claudeAgent" {
                                t.palette.orange.over(bg, 0.7)
                            } else {
                                t.palette.foreground.over(bg, 0.38)
                            };
                            i.icon(kind, color, icon_x, icon_y, 16);
                            icon_x += 19;
                        }
                    } else {
                        i.icon(
                            "codex",
                            t.palette.foreground.over(bg, 0.4),
                            icon_x,
                            icon_y,
                            16,
                        );
                    }
                    let title_width =
                        width - 20 - if branch.is_empty() { icon_width + 7 } else { 0 };
                    let color = if selected || unread {
                        t.palette.foreground
                    } else {
                        t.palette.foreground.over(fill, 0.82)
                    };
                    paint::text_elided(
                        title,
                        x + 10,
                        y + 30,
                        title_width.max(0),
                        24,
                        14,
                        false,
                        color,
                        Align::Left | Align::Inside,
                    );
                    if !branch.is_empty() {
                        paint::text_elided(
                            branch,
                            x + 10,
                            y + 54,
                            (width - 20 - icon_width).max(0),
                            22,
                            12,
                            false,
                            t.palette.muted,
                            Align::Left | Align::Inside,
                        );
                    }
                    if selected && p.show_ring() {
                        paint::stroke(x, y, width, height - 2, 6, 1, t.palette.accent);
                    }
                }
                i.transitions.retain(|index, _| active.contains(index));
                if max > 0 {
                    let h =
                        ((w.h() as i64 * w.h() as i64) / (max + i64::from(w.h()))).max(20) as i32;
                    let y = w.y() + ((w.h() - h) as i64 * i.offset / max) as i32;
                    paint::fill(
                        w.x() + w.w() - 3,
                        y,
                        2,
                        h,
                        1,
                        t.palette.muted.over(bg, 0.35),
                    );
                }
                draw::pop_clip();
            });
        });
        let inn = inner.clone();
        let p = panel.clone();
        let select = open.clone();
        widget.handle(move |w, event| match event {
            Event::Focus | Event::Unfocus => {
                w.redraw();
                true
            }
            Event::Move | Event::Enter => {
                let mut i = inn.borrow_mut();
                let index = i.index(i.offset + i64::from(app::event_y() - w.y()));
                if index != i.hover {
                    i.hover = index;
                    w.redraw();
                }
                true
            }
            Event::Leave => {
                inn.borrow_mut().hover = None;
                w.redraw();
                true
            }
            Event::MouseWheel => {
                let mut i = inn.borrow_mut();
                let Some(delta) = fltk_omarchy::scroll::wheel_delta(w, 36.) else {
                    return false;
                };
                i.follow_cursor = false;
                let offset = i.offset;
                let max = i.max(w.h());
                if i.scroll.passes(offset, delta, max) {
                    return false;
                }
                i.offset = i.scroll.wheel(offset, delta, max);
                w.redraw();
                true
            }
            Event::Push if app::event_mouse_button() == app::MouseButton::Left => {
                let target =
                    {
                        let i = inn.borrow();
                        i.index(i.offset + i64::from(app::event_y() - w.y()))
                            .and_then(|n| {
                                i.model.id_at(n).zip(i.model.with_at(n, |v| {
                                    v["threadId"].as_str().unwrap_or("").to_owned()
                                }))
                            })
                    };
                if let Some((id, key)) = target {
                    inn.borrow_mut().follow_cursor = true;
                    p.select_only(id);
                    p.focus();
                    select(key);
                }
                true
            }
            _ => false,
        });
        focus::host(&widget, &[&panel]);
        Self {
            widget,
            _subscriptions: subs,
            inner,
            panel,
        }
    }
}
