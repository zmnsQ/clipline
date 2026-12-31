//! A preview and its clipped reference share a single browser and scroll
//! position. The resize handles live in a separate, temporary native window.
use crate::{
    art::*,
    history::{Kind, Store},
    platform,
    reference::{controls::slider, screens},
};
use egui::{ViewportCommand as View, *};
use platform::desktop::Display;
use std::time::Duration;
mod crop;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", test))]
mod safari;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "macos")]
use macos::Browser;
#[cfg(windows)]
use windows::Browser;

const HEADER: f32 = 48.;
const BAR: Vec2 = Vec2::new(484., 52.);

#[derive(Default)]
pub(super) struct Pages {
    requested: Option<u64>,
    open: Vec<Page>,
}
impl Pages {
    /// Move the native hosts, never recreate the browser or reload an
    /// unrelated URL. Positions are absolute egui points on the new display.
    pub(crate) fn recenter(&mut self, work: Rect, occupied: &mut Vec<Rect>) {
        if !work.is_finite() || work.width() < BAR.x || work.height() < HEADER + BAR.y {
            return;
        }
        for (index, page) in self.open.iter_mut().enumerate() {
            page.recenter(work, index);
            if let Some(region) = page.region.filter(|_| page.pinned()) {
                let size = region.size() * page.shown[0];
                let clip = Rect::from_min_size(page.anchor - vec2(size.x * 0.5, size.y), size);
                let bar = Rect::from_center_size(page.anchor + vec2(0., BAR.y * 0.5 + 3.), BAR);
                let r = clip.union(bar);
                page.anchor += crate::workspace::recovery_slot(work, r, occupied).min - r.min;
            } else {
                page.preview = crate::workspace::recovery_slot(work, page.preview, occupied);
            }
        }
    }

    pub fn displays_changed(&mut self, ctx: &Context, before: &[Display], after: &[Display]) {
        for (index, page) in self.open.iter_mut().enumerate() {
            if let Some(target) = screens::changed(ctx, before, after, page.work) {
                page.recenter(target.work, index);
                page.scale = target.scale;
            }
        }
    }

    pub(super) fn request(&mut self, id: u64) {
        self.requested = Some(id);
    }
    pub(super) fn show(
        &mut self,
        root: &Context,
        frame: &eframe::Frame,
        store: &Store,
        hide: bool,
    ) {
        if self.open.is_empty() && self.requested.is_none() {
            return;
        }
        let item = |id| {
            store
                .data
                .find(id)
                .or_else(|| store.swept_item(id))
                .filter(|i| i.kind == Kind::Link && Kind::of(&i.text) == Kind::Link)
        };
        self.open
            .retain(|page| item(page.id).is_some_and(|i| i.text.trim() == page.url));
        if !hide
            && let Some(id) = self.requested.take()
            && let Some(i) = item(id)
        {
            if let Some(page) = self.open.iter_mut().find(|v| v.id == id) {
                page.focus = true;
            } else {
                let (work, scale) = screens::initial(root, frame);
                let mut page = Page::new(id, i.text.trim(), work, self.open.len());
                page.scale = scale;
                page.reposition = cfg!(windows) || screens::to_window(root, scale) != 1.;
                self.open.push(page);
            }
        }
        self.open.retain_mut(|page| page.show(root, hide));
    }
}

struct Page {
    id: u64,
    url: String,
    browser: Option<Browser>,
    failure: Option<String>,
    focus: bool,
    reposition: bool,
    work: Rect,
    scale: f32,
    preview: Rect,
    region: Option<Rect>,
    choose: Option<crop::Selection>,
    anchor: Pos2,
    move_start: Option<Vec2>,
    zoom: f32,
    opacity: f32,
    shown: [f32; 2],
}

fn window(title: &str, r: Rect, top: bool) -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title(title)
        .with_decorations(false)
        .with_titlebar_shown(false)
        .with_window_level(if top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        })
        .with_resizable(false)
        .with_taskbar(false)
        .with_position(r.min)
        .with_inner_size(r.size())
}

// Keep the scaled document as large as the original CSS viewport. Only
// its intersection with the clipping parent is visible and receives input.
fn placement(region: Rect, source: Vec2, scale: f32) -> (Rect, Rect) {
    (
        Rect::from_min_size(Pos2::ZERO, region.size() * scale),
        Rect::from_min_size(Pos2::ZERO - region.min.to_vec2() * scale, source * scale),
    )
}

fn constrain(r: Rect, work: Rect) -> Rect {
    Rect::from_min_size(
        r.min.clamp(work.min, (work.max - r.size()).max(work.min)),
        r.size(),
    )
}

impl Page {
    fn new(id: u64, url: &str, work: Rect, count: usize) -> Self {
        let size = (work.size() * 0.84)
            .min(vec2(1100., 812.))
            .max(vec2(530., 318.))
            .min(work.size());
        let origin = work.center() + Vec2::splat((count % 5) as f32 * 18.);
        Self {
            id,
            url: url.to_owned(),
            browser: None,
            failure: None,
            focus: true,
            reposition: false,
            work,
            scale: 1.,
            preview: constrain(Rect::from_center_size(origin, size), work),
            region: None,
            choose: None,
            anchor: origin,
            move_start: None,
            zoom: 1.,
            opacity: 100.,
            shown: [1., 100.],
        }
    }

    fn source(&self) -> Vec2 {
        self.preview.size() - vec2(0., HEADER)
    }

    fn recenter(&mut self, work: Rect, index: usize) {
        self.work = work;
        self.move_start = None;
        self.reposition = true;
        let center = work.center() + Vec2::splat((index % 5) as f32 * 18.);
        let size = self
            .preview
            .size()
            .min(work.size() - vec2(0., BAR.y + 4. - HEADER));
        self.preview = constrain(Rect::from_center_size(center, size), work);
        // Moving to a smaller display may shrink the layout viewport. Keep
        // the selected dimensions whenever possible and drop stale drags.
        let source = self.source();
        let fit = |r: Rect| {
            constrain(
                Rect::from_min_size(r.min, r.size().min(source)),
                Rect::from_min_size(Pos2::ZERO, source),
            )
        };
        if let Some(editor) = &mut self.choose {
            *editor = crop::Selection::new(source, Some(fit(editor.region)));
        }
        if let Some(region) = self.region {
            let region = fit(region);
            self.region = Some(region);
            let max = self.zoom_limits()[1];
            self.zoom = self.zoom.min(max);
            self.shown[0] = self.shown[0].min(max);
            let visible = region.size() * self.shown[0];
            self.anchor = center + vec2(0., (visible.y - BAR.y - 3.) * 0.5);
            self.fit_anchor(visible);
        }
    }
    fn pinned(&self) -> bool {
        self.region.is_some() && self.choose.is_none()
    }
    fn zoom_limits(&self) -> [f32; 2] {
        let size = self.region.map_or(self.source(), |r| r.size());
        let max = (self.work.size() - vec2(10., BAR.y + 10.)) / size;
        [0.5, max.x.min(max.y).clamp(1., 2.)]
    }
    fn fit_anchor(&mut self, size: Vec2) {
        let pad = vec2((size.x.max(BAR.x)) / 2., size.y);
        let min = self.work.min + pad;
        let max = pos2(self.work.right() - pad.x, self.work.bottom() - BAR.y - 4.);
        self.anchor = self.anchor.clamp(min, max.max(min));
    }
    fn commit(&mut self, r: Rect) {
        if self.region.is_none() {
            self.anchor = self.preview.min + vec2(r.center().x, HEADER + r.bottom());
        }
        self.region = Some(r);
        self.choose = None;
        self.zoom = self.zoom.min(self.zoom_limits()[1]);
        self.shown[0] = self.zoom;
        self.fit_anchor(r.size() * self.zoom);
    }
    fn motion(&mut self, root: &Context) {
        let dt = root.input(|i| i.stable_dt.clamp(0.001, 0.075));
        for (v, to) in self.shown.iter_mut().zip([self.zoom, self.opacity]) {
            if (*v - to).abs() < 0.001 * to {
                *v = to;
            } else {
                *v = lerp(*v..=to, 1. - (-25. * dt).exp());
                root.request_repaint_after(Duration::from_millis(12));
            }
        }
    }
    // Keep a local grab offset instead of accumulating deltas in the
    // coordinate system of the display where the drag began.
    fn move_to(&mut self, point: Pos2, grab: Vec2, work: Rect, scale: f32) {
        let pinned = self.pinned();
        if !screens::same(self.work, work) || self.scale != scale {
            self.recenter(work, 0);
            self.scale = scale;
        }
        self.move_start = Some(grab);
        if pinned {
            self.anchor = point - grab;
        } else {
            self.preview = Rect::from_min_size(point - grab, self.preview.size());
        }
    }

    fn move_window(&mut self, ctx: &Context, drag: &Response) {
        if drag.dragged() || drag.drag_stopped() {
            let grab = self.move_start.or_else(|| {
                let point = ctx.input(|i| i.pointer.press_origin())?;
                Some(if self.pinned() {
                    point - pos2(BAR.x * 0.5, -3.)
                } else {
                    point.to_vec2()
                })
            });
            if let (Some(grab), Some(point)) = (grab, screen_pointer(ctx)) {
                let (work, scale, point) = screens::drag(ctx, point, self.work, self.scale);
                self.move_to(point, grab, work, scale);
            }
            if drag.drag_stopped() {
                self.move_start = None;
                self.preview = constrain(self.preview, self.work);
                if let Some(region) = self.region {
                    self.fit_anchor(region.size() * self.shown[0]);
                }
            }
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    fn show(&mut self, root: &Context, hide: bool) -> bool {
        let reposition = !hide && std::mem::take(&mut self.reposition);
        if reposition
            && !cfg!(target_os = "macos")
            && let Some(display) =
                screens::for_work(root, &platform::desktop::displays(root), self.work)
        {
            self.scale = display.scale;
        }
        let title = format!("Clipline · 网页 {} · {}", std::process::id(), self.id);
        let pinned = self.pinned();
        self.motion(root);
        let (clip, full) = if let Some(r) = self.region.filter(|_| pinned) {
            placement(r, self.source(), self.shown[0])
        } else {
            let r = Rect::from_min_size(pos2(0., HEADER), self.source());
            (r, r)
        };
        let surface = if pinned {
            if self.move_start.is_none() {
                self.fit_anchor(clip.size());
            }
            Rect::from_min_size(
                self.anchor - vec2(clip.width() / 2., clip.height()),
                clip.size(),
            )
        } else {
            self.preview
        };
        let id = ViewportId::from_hash_of(("web", self.id));
        let window = window(&title, surface, pinned)
            .with_visible(!hide)
            .with_transparent(cfg!(target_os = "macos"))
            // Changing active would destroy the host and its native browser.
            .with_active(true);
        let mut end = false;
        let mut editor = None;
        let mut origin = surface.min;
        root.show_viewport_immediate(id, window, |ctx, _| {
            if hide {
                if let Some(web) = &self.browser {
                    web.visible(false);
                }
                return;
            }
            let (close, pos) = ctx.input(|i| {
                (
                    i.viewport().close_requested(),
                    i.viewport()
                        .inner_rect
                        .filter(|r| (r.size() - surface.size()).length() < 2.)
                        .map(|r| r.min),
                )
            });
            if close {
                end = true;
                return;
            }
            let ratio = screens::to_window(ctx, self.scale);
            if reposition {
                ctx.send_viewport_cmd(View::Minimized(false));
            }
            if reposition || ratio != 1. {
                ctx.send_viewport_cmd(View::OuterPosition(surface.min * ratio));
            } else if let Some(pos) = pos {
                origin = pos / ratio;
            }
            if std::mem::take(&mut self.focus) {
                ctx.send_viewport_cmd(View::Minimized(false));
                ctx.send_viewport_cmd(View::Focus);
            }
            if self.browser.is_none() && self.failure.is_none() {
                match Browser::open(&title, &self.url) {
                    Ok(browser) => self.browser = Some(browser),
                    Err(e) => self.failure = Some(e),
                }
            }
            let error = self.failure.clone().or_else(|| {
                self.browser
                    .as_ref()
                    .and_then(Browser::error)
                    .map(str::to_owned)
            });
            if let Some(web) = &mut self.browser {
                let (z, a) = if pinned {
                    (self.shown[0], self.shown[1] * 0.01)
                } else {
                    (1., 1.)
                };
                web.layout(clip, full, z, a, ctx.pixels_per_point());
                web.visible(error.is_none());
            }
            if !pinned && self.browser.is_some() {
                ctx.request_repaint_after(Duration::from_millis(650));
            }
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                if !pinned {
                    end |= self.header(ui, &mut editor, error.is_none());
                }
                if let Some(err) = error {
                    let c = clip.center();
                    ui.painter().rect_filled(clip, 0, rgb(0xf6f9ff));
                    centered(ui.painter(), c - vec2(0., 22.), &err, 14., SUB);
                    let ext = Rect::from_center_size(c + vec2(0., 22.), vec2(152., 34.));
                    if pill(ui, ext, "external-link", "在浏览器中打开", true) {
                        let _ = open::that_detached(&self.url);
                    }
                }
            });
        });
        if hide || end {
            return !end;
        }
        if !pinned && let Some(sel) = &mut self.choose {
            if let Some(done) = sel.paint(
                root,
                self.id,
                clip.translate(origin.to_vec2()),
                clip.size(),
                self.scale,
            ) {
                editor = Some(done);
            }
            if let Some(accept) = editor {
                let r = sel.region;
                self.choose = None;
                if accept {
                    self.commit(r);
                }
                root.request_repaint();
            }
        } else if pinned {
            end = self.controls(root, reposition);
        }
        !end
    }

    fn header(&mut self, ui: &Ui, edit: &mut Option<bool>, ready: bool) -> bool {
        let r = ui.max_rect();
        let w = r.width();
        let p = ui.painter();
        let at = |x| pos2(x, HEADER / 2.);
        p.rect_filled(rect(0., 0., w, HEADER), 0, WHITE);
        p.line_segment(
            [pos2(0., HEADER - 0.5), pos2(w, HEADER - 0.5)],
            Stroke::new(1_f32, EDGE),
        );
        let selecting = self.choose.is_some();
        if selecting {
            // Clicking the preview header moves keyboard focus back from
            // the transparent chooser. Both windows accept these shortcuts.
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                *edit = Some(false);
            } else if ui.input(|i| i.key_pressed(Key::Enter)) {
                *edit = Some(true);
            }
            icon(p, "crop", at(24.), 18., BLUE);
            label(p, at(43.), "拖动框选 · 拖边调整", 14., INK);
            if pill(ui, center(w - 160., 24., 76., 32.), "x", "取消", false) {
                *edit = Some(false);
            }
            if pill(ui, center(w - 72., 24., 116., 32.), "pin", "贴到屏幕", true) {
                *edit = Some(true);
            }
            return false;
        }
        let address = self
            .browser
            .as_ref()
            .and_then(Browser::address)
            .unwrap_or_else(|| self.url.clone());
        let site = url::Url::parse(&address)
            .map(|u| u.origin().ascii_serialization())
            .unwrap_or_default();
        let hot = |name: &str, x: f32, tip: &str| {
            tool(
                ui,
                Rect::from_center_size(at(x), Vec2::splat(32.)),
                name,
                tip,
                false,
            )
        };
        if hot("chevron-left", 24., "后退")
            && let Some(b) = &self.browser
        {
            b.back();
        }
        if hot("rotate-ccw", 60., "刷新") {
            if ready && let Some(b) = &self.browser {
                b.reload();
            } else {
                self.browser = None;
                self.failure = None;
                ui.ctx().request_repaint_of(ViewportId::ROOT);
            }
        }
        let field = rect(86., 8., (w - 286.).max(65.), 32.);
        p.rect_filled(field, 12, rgb(0xf1f5fb));
        icon(p, "globe", at(104.), 16., SUB);
        label(
            p,
            at(121.),
            &short(p, &site, font(13.), (field.width() - 49.).max(20.)),
            13.,
            INK,
        );
        if hot("external-link", w - 179., "在浏览器中打开") && Kind::of(&address) == Kind::Link
        {
            let _ = open::that_detached(address);
        }
        if ready
            && pill(
                ui,
                center(w - 102., 24., 103., 32.),
                "crop",
                "框选置顶",
                true,
            )
        {
            self.choose = Some(crop::Selection::new(self.source(), self.region));
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        let drag = ui
            .interact(field, ui.id().with("move-web"), Sense::drag())
            .on_hover_cursor(CursorIcon::Grab);
        self.move_window(ui.ctx(), &drag);
        hot("x", w - 25., "关闭网页")
    }
}
fn screen_pointer(ctx: &Context) -> Option<Pos2> {
    platform::desktop::reference_drag(ctx)
        .map(|(p, _)| p)
        .or_else(|| {
            ctx.input(|i| Some(i.viewport().inner_rect?.min + i.pointer.interact_pos()?.to_vec2()))
        })
}
fn pill(ui: &Ui, r: Rect, glyph: &str, label_text: &str, main: bool) -> bool {
    let res = area(ui, ("web-button", label_text), r, "");
    let hot = crate::motion::hover(ui.ctx(), res.id.with("over"), res.hovered());
    let p = ui.painter();
    let (fill, ink) = if main {
        (crate::motion::mix(BLUE, rgb(0x2053cd), hot), WHITE)
    } else {
        (FAINT, SUB)
    };
    p.rect_filled(r, 11, fill);
    let c = r.left_center();
    icon(p, glyph, c + vec2(18., 0.), 15., ink);
    label(p, c + vec2(31., 0.), label_text, 13.5, ink);
    res.clicked()
}

impl Page {
    fn controls(&mut self, root: &Context, reposition: bool) -> bool {
        let id = ViewportId::from_hash_of(("web-bar", self.id));
        let bar = Rect::from_center_size(self.anchor + vec2(0., BAR.y * 0.5 + 3.), BAR);
        let view = window("晾剪 · 网页贴控制", bar, true)
            .with_active(false)
            .with_transparent(true);
        root.show_viewport_immediate(id, view, |ctx, _| {
            let ratio = screens::to_window(ctx, self.scale);
            if reposition || ratio != 1. {
                ctx.send_viewport_cmd(View::OuterPosition(bar.min * ratio));
            }
            let mut close = ctx.input(|i| i.viewport().close_requested());
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                let p = ui.painter();
                let r = ui.max_rect().shrink2(vec2(1., 4.));
                let at = |x| pos2(r.left() + x, r.center().y);
                p.rect_filled(r, 22, white(250));
                p.rect_stroke(r, 22, Stroke::new(1_f32, EDGE), StrokeKind::Inside);
                let grip = ui
                    .interact(
                        Rect::from_center_size(at(20.), vec2(34., 39.)),
                        id.0.with("drag"),
                        Sense::drag(),
                    )
                    .on_hover_cursor(CursorIcon::Grab);
                for x in [17., 22.] {
                    for y in [-5., 0., 5.] {
                        p.circle_filled(at(x) + vec2(0., y), 1.45, SUB);
                    }
                }
                self.move_window(ctx, &grip);
                let button = |glyph, x, tip| {
                    tool(
                        ui,
                        Rect::from_center_size(at(x), vec2(30., 30.)),
                        glyph,
                        tip,
                        false,
                    )
                };
                if button("crop", 52., "调整显示区域") {
                    self.choose = Some(crop::Selection::new(self.source(), self.region));
                }
                if button("pin-off", 83., "返回网页预览") {
                    self.region = None;
                    self.focus = true;
                }
                let limits = self.zoom_limits();
                if button("minus", 122., "缩小") {
                    self.zoom = (self.zoom - 0.1).max(limits[0]);
                }
                if button("plus", 238., "放大") {
                    self.zoom = (self.zoom + 0.1).min(limits[1]);
                }
                slider(
                    ui,
                    p,
                    id.0.with("zoom"),
                    at(145.),
                    70.,
                    &mut self.zoom,
                    limits,
                );
                centered(
                    p,
                    at(274.),
                    &format!("{:.0}%", self.shown[0] * 100.),
                    12.,
                    INK,
                );
                if button("rotate-ccw", 310., "恢复到 100%") {
                    self.zoom = 1.;
                }
                icon(p, "eye", at(345.), 16., SUB);
                slider(
                    ui,
                    p,
                    id.0.with("alpha"),
                    at(363.),
                    47.,
                    &mut self.opacity,
                    [15., 100.],
                );
                let reset = area(
                    ui,
                    id.0.with("restore-transparency"),
                    Rect::from_center_size(at(435.), vec2(34., 30.)),
                    "恢复不透明",
                );
                if reset.clicked() {
                    self.opacity = 100.;
                }
                centered(p, at(435.), &format!("{:.0}%", self.shown[1]), 11., BLUE);
                close |= button("x", 465., "关闭网页贴");
                if ctx.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
                    root.request_repaint_of(ViewportId::ROOT);
                }
            });
            #[cfg(windows)]
            crate::graphics::present(ctx, true);
            close
        })
    }
}

// Unsupported builds still offer the existing explicit system-browser action.
#[cfg(not(any(windows, target_os = "macos")))]
enum Browser {}
#[cfg(not(any(windows, target_os = "macos")))]
impl Browser {
    fn open(_: &str, _: &str) -> Result<Self, String> {
        Err("嵌入式网页预览目前支持 macOS 和 Windows".into())
    }
    fn error(&self) -> Option<&'static str> {
        match *self {}
    }
    fn address(&self) -> Option<String> {
        match *self {}
    }
    fn visible(&self, _: bool) {
        match *self {}
    }
    fn layout(&mut self, _: Rect, _: Rect, _: f32, _: f32, _: f32) {
        match *self {}
    }
    fn back(&self) {
        match *self {}
    }
    fn reload(&self) {
        match *self {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_and_web_clip_follow_the_grab_and_recover_on_unplug() {
        let ctx = Context::default();
        let old = [
            screens::monitor("main", rect(0., 0., 1440., 900.)),
            screens::monitor("left", rect(-1800., -200., 1800., 1080.)),
        ];
        let mut page = Page::new(1, "https://example.org/", old[0].work, 0);
        let pointer = pos2(-1200., -35.);
        let grab = vec2(231., 20.);
        page.move_to(pointer, grab, old[1].work, 1.);
        assert_eq!(page.preview.min + grab, pointer);
        assert_eq!(page.work, old[1].work);
        let region = rect(14., 12., 200., 120.);
        page.commit(region);
        let grip = vec2(20. - BAR.x * 0.5, 28.);
        page.move_to(pos2(417., 520.), grip, old[0].work, 1.);
        assert_eq!(page.anchor + grip, pos2(417., 520.));
        assert_eq!(page.region, Some(region));
        page.move_to(pos2(-875., 511.), grip, old[1].work, 1.);
        let mut pages = Pages {
            open: vec![page],
            ..Default::default()
        };
        pages.displays_changed(&ctx, &old, &old[..1]);
        let page = &pages.open[0];
        assert_eq!(page.work, old[0].work);
        assert_eq!(page.region, Some(region));
        assert!(page.move_start.is_none() && page.reposition && page.pinned());
        assert!(page.work.contains_rect(page.preview));
    }

    #[test]
    fn recenter_moves_the_clip_and_its_controls_without_replacing_the_page() {
        let from = rect(-1440., 27., 1440., 827.);
        let work = rect(0., 25., 1280., 754.);
        let mut pin = Page::new(1, "https://www.bilibili.com/", from, 0);
        let region = rect(100., 76., 211., 148.);
        pin.commit(region);
        pin.move_start = Some(vec2(13., 21.));
        pin.zoom = 1.4;
        pin.opacity = 72.;
        pin.shown = [pin.zoom, pin.opacity];
        let mut editor = Page::new(2, "https://example.org/", from, 1);
        editor.choose = Some(crop::Selection::new(editor.source(), Some(region)));
        let mut pages = Pages {
            open: vec![pin, editor],
            ..Default::default()
        };
        pages.recenter(work, &mut Vec::new());
        let pin = &pages.open[0];
        let size = region.size() * pin.zoom;
        let clip = Rect::from_min_size(pin.anchor - vec2(size.x / 2., size.y), size);
        let bar = Rect::from_center_size(pin.anchor + vec2(0., BAR.y * 0.5 + 3.), BAR);
        assert!(pin.reposition && pin.move_start.is_none());
        assert!(work.contains_rect(clip) && work.contains_rect(bar));
        assert!(clip.union(bar).center().distance(work.center()) < 0.01);
        assert_eq!(pin.region, Some(region));
        assert_eq!(pin.shown, [1.4, 72.]);
        assert!(
            pages
                .open
                .iter()
                .all(|page| work.contains_rect(page.preview))
        );
        assert_eq!(pages.open[1].choose.as_ref().unwrap().region, region);
    }

    #[test]
    fn recenter_on_smaller_monitor_keeps_the_full_selection_reachable() {
        let mut page = Page::new(1, "https://example.org/", rect(0., 25., 1920., 1000.), 0);
        page.commit(Rect::from_min_size(Pos2::ZERO, page.source()));
        let work = rect(-1024., -680., 1024., 680.);
        page.recenter(work, 4);
        assert!(work.contains_rect(page.preview));
        let region = page.region.unwrap();
        assert!(Rect::from_min_size(Pos2::ZERO, page.source()).contains_rect(region));
        assert!(page.anchor.y + BAR.y + 3. <= work.bottom());
    }

    #[test]
    fn pinned_web_layout_preserves_document_coordinates_across_zoom() {
        let region = rect(147.5, 118., 211., 109.);
        let size = vec2(1060., 540.);
        for zoom in [0.5, 0.8, 1., 1.25, 1.5, 2.] {
            let (clip, page) = placement(region, size, zoom);
            assert!(page.contains_rect(clip));
            assert_eq!(page.size() / zoom, size);
            for at in [region.left_top(), region.center(), region.right_bottom()] {
                let input = page.min + at.to_vec2() * zoom;
                assert!((input - (at - region.min).to_pos2() * zoom).length() < 0.001);
            }
        }
    }
    #[test]
    fn desktop_edges_keep_both_pin_and_adjustments_in_reach() {
        for work in [rect(-1440., 27., 1440., 827.), rect(0., 0., 1024., 708.)] {
            let mut page = Page::new(1, "https://example.org/", work, 0);
            page.commit(rect(0., 0., 191., 121.));
            let fixed = page.anchor;
            page.fit_anchor(vec2(191., 121.) * 0.8);
            assert_eq!(fixed, page.anchor);
            for corner in [work.left_top(), work.right_bottom()] {
                page.anchor = corner;
                page.fit_anchor(vec2(191., 121.) * 1.7);
                assert!(work.contains_rect(Rect::from_center_size(
                    page.anchor + vec2(0., BAR.y * 0.5 + 3.),
                    BAR
                )));
            }
        }
    }
}
