#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod art;
mod card;
mod editor;
mod history;
mod motion;
mod platform;
use art::*;
mod board;
mod desk;
mod dialogs;
mod outgoing;
mod pet;
use card::Operation;
use egui::{Context, ViewportCommand as View};
use history::{Item, Kind, Library, Store};
use image::RgbaImage;
use std::{collections::HashMap, time::Duration};

const MOD: &str = if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl"
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let logo = image::load_from_memory(include_bytes!("../assets/logo.png"))
        .unwrap()
        .into_rgba8();
    let mut opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1340., 860.])
            .with_transparent(true)
            .with_drag_and_drop(true)
            .with_min_inner_size([850., 600.])
            .with_icon(egui::IconData {
                width: logo.width(),
                height: logo.height(),
                rgba: logo.into_raw(),
            }),
        centered: true,
        ..Default::default()
    };
    let root = directories::ProjectDirs::from("com", "Clipline", "Clipline")
        .ok_or_else(|| std::io::Error::other("本地数据目录不可用"))?
        .data_local_dir()
        .to_owned();
    let store = match Store::open(root) {
        Ok(s) => s,
        Err(err) => {
            #[cfg(any(windows, target_os = "macos"))]
            rfd::MessageDialog::new()
                .set_title("Clipline")
                .set_description(if err.kind() == std::io::ErrorKind::WouldBlock {
                    format!("晾剪已在运行，按 {MOD} + Shift + V 唤起。")
                } else {
                    format!("无法打开本地记录，原有文件不会被覆盖。\n{err}")
                })
                .show();
            eprintln!("{err}");
            return Ok(());
        }
    };
    if store.data.on_top {
        opts.viewport = opts.viewport.with_always_on_top();
    }
    Ok(eframe::run_native(
        "Clipline 晾剪",
        opts,
        Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, store)))),
    )?)
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    All,
    Kind(Kind),
    Stars,
}
enum Dialog {
    Settings,
    Detail(u64),
    Write {
        edit: Option<u64>,
        text: String,
        color: u8,
        focus: bool,
    },
    Remove(Remove),
}
#[derive(Clone, Copy)]
enum Remove {
    One(u64),
    Samples,
    All,
}
struct App {
    desk: desk::Desk,
    ropes: board::Ropes,
    outgoing: outgoing::Outgoing,
    stage: motion::Stage,
    returning: Option<editor::ReturnFlight>,
    art: Art,
    store: Store,
    platform: platform::Platform,
    thumbs: HashMap<u64, egui::TextureHandle>,
    preview: Option<(u64, egui::TextureHandle)>,
    tab: Tab,
    query: String,
    selection: Option<platform::Selection>,
    editor: Option<editor::Editor>,
    editor_kind: Kind,
    dialog: Option<Dialog>,
    toast: Option<(String, f64, bool)>,
    clock: f64,
    copied: Option<(u64, f64)>,
    focus: Option<usize>,
    reset_scroll: bool,
    follow_focus: bool,
}
impl App {
    fn new(ctx: &Context, store: Store) -> Self {
        init(ctx);
        let art = Art::new(ctx);
        let platform = platform::Platform::new(ctx);
        platform.set_monitoring(store.data.monitoring);
        Self {
            art,
            stage: motion::Stage::default(),
            desk: desk::Desk::default(),
            ropes: board::Ropes::default(),
            outgoing: outgoing::Outgoing::default(),
            returning: None,
            store,
            platform,
            thumbs: HashMap::new(),
            preview: None,
            tab: Tab::All,
            query: String::new(),
            selection: None,
            editor: None,
            editor_kind: Kind::Shot,
            dialog: None,
            toast: None,
            clock: 0.,
            copied: None,
            focus: None,
            reset_scroll: false,
            follow_focus: false,
        }
    }
    fn message(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), self.clock, false))
    }
    fn error(&mut self, text: impl ToString) {
        self.toast = Some((text.to_string(), self.clock, true))
    }
    fn reset(&mut self) {
        self.focus = None;
        self.reset_scroll = true;
    }
    fn show_latest(&mut self) {
        self.tab = Tab::All;
        self.query.clear();
        self.reset();
    }
    fn change(&mut self, edit: impl FnOnce(&mut Library)) -> bool {
        match self.store.change(edit) {
            Ok(()) => true,
            Err(e) => {
                self.error(format!("本地保存失败，{e}"));
                false
            }
        }
    }
    fn add_text(&mut self, text: String, color: u8) -> bool {
        if text.len() > 2_000_000 {
            self.error("单条文本不能超过 2 MB");
            return false;
        }
        self.change(move |data| data.add_text(text, color))
    }
    fn add_image(&mut self, image: &RgbaImage, kind: Kind, name: String) -> Option<u64> {
        if image.len() > 200_000_000 {
            self.error("图片太大，请缩小后重试");
            return None;
        }
        match self.store.add_image(image, kind, name) {
            Ok(id) => Some(id),
            Err(e) => {
                self.error(format!("无法保存图片，{e}"));
                None
            }
        }
    }
    fn import(&mut self, path: &std::path::Path) {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let success = if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
        {
            if path.metadata().is_ok_and(|m| m.len() > 2_000_000) {
                self.error("文本文件不能超过 2 MB");
                return;
            }
            match std::fs::read_to_string(path) {
                Ok(text) if !text.trim().is_empty() => self.add_text(text, 1),
                _ => {
                    self.error("请选择非空的 UTF-8 文本文件");
                    false
                }
            }
        } else {
            match image::open(path) {
                Ok(img) => self
                    .add_image(&img.into_rgba8(), Kind::Image, name)
                    .is_some(),
                Err(_) => self.collect_files(&[path.to_owned()]).is_some(),
            }
        };
        if success {
            self.show_latest();
            self.message("已添加到晾衣绳");
        }
    }
    fn save_file(&mut self, image: &RgbaImage) {
        if let Some(mut path) = platform::save_path(&format!("Clipline-{}.png", history::now())) {
            if path.extension().is_none() {
                path.set_extension("png");
            }
            match history::save_png(image, &path) {
                Ok(()) => self.message("已保存 PNG 图片"),
                Err(e) => self.error(format!("保存失败，{e}")),
            }
        }
    }
    fn on_top(&mut self, ctx: &Context) {
        let value = !self.store.data.on_top;
        if self.change(|s| s.on_top = value) {
            ctx.send_viewport_cmd(View::WindowLevel(if value {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            }));
            self.message(if value {
                "窗口已置顶"
            } else {
                "已取消置顶"
            });
        }
    }
    fn monitor(&mut self) {
        let active = !self.store.data.monitoring;
        if self.change(|s| s.monitoring = active) {
            self.platform.set_monitoring(active);
            self.message(if active {
                "已恢复剪贴板监听"
            } else {
                "已暂停剪贴板监听"
            });
        }
    }
    fn capture(&mut self, ctx: &Context, frame: &eframe::Frame) {
        if self.selection.is_some() || self.editor.is_some() {
            self.error("请先完成当前标注");
            return;
        }
        match platform::Selection::start(ctx, frame) {
            Ok(s) => self.selection = Some(s),
            Err(e) => self.error(e),
        }
    }
    fn native(&mut self, ctx: &Context, frame: &eframe::Frame) {
        use platform::Event;
        for event in self.platform.poll() {
            match event {
                Event::Text(text) => {
                    self.add_text(text, 0);
                }
                Event::Image(img) => {
                    self.add_image(&img, Kind::Image, String::new());
                }
                Event::Show => {
                    self.switch_mode(ctx, false);
                    ctx.send_viewport_cmd(View::Minimized(false));
                    ctx.send_viewport_cmd(View::Visible(true));
                    ctx.send_viewport_cmd(View::Focus);
                    if self.editor.is_none() && self.dialog.is_none() {
                        self.show_latest();
                        ctx.memory_mut(|m| m.request_focus(egui::Id::new("search")));
                    }
                }
                Event::Capture => self.capture(ctx, frame),
                Event::Copied(source) => {
                    self.copied = source.map(|id| (id, self.clock));
                    self.message("已复制到剪贴板")
                }
                Event::Error(e) => self.error(e),
            }
        }
    }
    fn operate(&mut self, op: Operation) {
        use Operation::*;
        match op {
            Lift(id) => self.outgoing.begin(id, self.clock),
            Star(id) => {
                self.change(|s| {
                    if let Some(i) = s.get_mut(id) {
                        i.star = !i.star
                    }
                });
            }
            Check(id, n) => {
                self.change(|s| {
                    if let Some(i) = s.get_mut(id) {
                        let mut lines: Vec<_> = i.text.lines().map(str::to_string).collect();
                        if let Some(line) = lines.get_mut(n) {
                            let mark = if line.starts_with('☑') {
                                "☐"
                            } else {
                                "☑"
                            };
                            if line.starts_with(['☑', '☐']) {
                                line.replace_range(0..3, mark)
                            }
                        }
                        i.text = lines.join("\n");
                        i.sample = false;
                    }
                });
            }
            Detail(id) => self.dialog = Some(Dialog::Detail(id)),
            Copy(id) => {
                if let Some(item) = self.store.data.find(id) {
                    if item.kind == Kind::File {
                        self.platform.copy_file(&item.text, id);
                    } else if item.kind.image() {
                        match self.store.image(id, false) {
                            Ok(img) => self.platform.copy_image(img, Some(id)),
                            Err(e) => self.error(e),
                        }
                    } else {
                        self.platform.copy_text(&item.text, id)
                    }
                }
            }
            Mark(id, _) => {
                if let Some(c) = self.store.data.find(id) {
                    self.editor_kind = c.kind;
                }
                match self.store.image(id, false) {
                    Ok(img) => {
                        self.dialog = None;
                        self.editor = Some(editor::Editor::new(img, CJK));
                    }
                    Err(e) => self.error(e),
                }
            }
            Delete(id) => self.dialog = Some(Dialog::Remove(Remove::One(id))),
        }
    }
    fn annotate(&mut self, ctx: &Context) {
        if let Some(action) = self.editor.as_mut().unwrap().show(ctx) {
            use editor::Action::*;
            match action {
                Close => self.editor = None,
                Save(img) => {
                    if let Some(id) = self.add_image(&img, self.editor_kind, "标注图片".into())
                    {
                        if self.store.data.immersive {
                            self.desk.reveal_latest();
                        } else if motion::enabled(ctx) && self.dialog.is_none() {
                            self.returning = self.editor.as_ref().and_then(|ed| ed.saved(id));
                        }
                        self.editor = None;
                        if self.dialog.is_none() {
                            self.show_latest();
                        }
                        self.message("已保存到晾衣绳")
                    }
                }
                Copy(img) => {
                    self.platform.copy_image(img, None);
                }
                Download(img) => self.save_file(&img),
            }
            ctx.request_repaint();
        }
    }
}

impl eframe::App for App {
    #[cfg(target_os = "macos")]
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        self.outgoing.release(ctx, input)
    }
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.; 4]
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.clock = ctx.input(|i| i.time);
        motion::set_enabled(ctx, !self.store.data.reduce_motion);
        self.outbound(ctx, frame);
        self.native(ctx, frame);
        if let Some(selection) = &mut self.selection {
            if let Some(result) = selection.update(ctx) {
                self.selection = None;
                if let Ok(img) = result {
                    self.editor = Some(editor::Editor::new(img, CJK));
                    self.editor_kind = Kind::Shot;
                }
                ctx.request_repaint();
            }
            return;
        }
        let free = self.editor.is_none() && self.dialog.is_none();
        if free
            && ctx.input_mut(|i| {
                i.consume_key(
                    egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                    egui::Key::I,
                )
            })
        {
            self.switch_mode(ctx, !self.store.data.immersive);
        }
        let immersive = self.store.data.immersive && free;
        self.desk.sync(
            ctx,
            frame,
            immersive,
            self.store.data.on_top,
            self.store.data.pet_position,
        );
        if immersive {
            self.returning = None;
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| self.desktop(ui, frame));
            ctx.request_repaint_after(Duration::from_secs(30));
        } else if self.editor.is_some() {
            self.annotate(ctx)
        } else {
            if self.dialog.is_none() {
                for file in ctx.input(|i| i.raw.dropped_files.clone()) {
                    if let Some(path) = file.path {
                        self.import(&path);
                    }
                }
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| self.board(ui, frame));
            if let Some(transfer) = &mut self.returning
                && (self.dialog.is_some() || self.editor.is_some() || !transfer.paint(ctx))
            {
                self.returning = None;
            }
            self.dialogs(ctx);
            if !matches!(self.dialog, Some(Dialog::Detail(_))) {
                self.preview = None
            }
            ctx.request_repaint_after(Duration::from_secs(30));
        }
        if let Some((msg, time, error)) = &self.toast {
            let duration = Duration::from_millis(if *error { 4200 } else { 1600 });
            let age = Duration::from_secs_f64((self.clock - time).max(0.));
            if let Some(left) = duration.checked_sub(age) {
                let animated = motion::enabled(ctx);
                let enter = if animated {
                    motion::ease_out(age.as_secs_f32() / 0.22)
                } else {
                    1.
                };
                let exit = if animated {
                    1. - motion::smooth(left.as_secs_f32() / 0.18)
                } else {
                    0.
                };
                let alpha = enter * (1. - exit);
                let mut p =
                    ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, "toast".into()));
                p.set_opacity(alpha);
                let c = if immersive {
                    egui::pos2(ctx.screen_rect().center().x, desk::HEIGHT)
                } else {
                    ctx.screen_rect().center_bottom()
                } - egui::vec2(
                    if immersive { desk::GUTTER * 0.5 } else { 0. },
                    if immersive { 34. } else { 82. } - (1. - enter) * 16. - exit * 8.,
                );
                let text = p.layout(msg.to_string(), font(15.), WHITE, 650.);
                let bounds = egui::Rect::from_center_size(c, text.size() + egui::vec2(66., 24.));
                p.add(
                    egui::Shadow {
                        offset: [0, 6],
                        blur: 18,
                        spread: 0,
                        color: egui::Color32::from_black_alpha(42),
                    }
                    .as_shape(bounds, 18),
                );
                p.rect_filled(bounds, 21, if *error { RED } else { rgb(0x21344c) });
                icon(
                    &p,
                    if *error {
                        "circle-alert"
                    } else {
                        "circle-check"
                    },
                    bounds.left_center() + egui::vec2(23., 0.),
                    19.,
                    if *error { WHITE } else { rgb(0x74eaba) },
                );
                p.galley(c - text.size() / 2. + egui::vec2(10., 0.), text, WHITE);
                if animated && (enter < 1. || left.as_secs_f32() <= 0.18) {
                    ctx.request_repaint()
                } else {
                    ctx.request_repaint_after(left.saturating_sub(if animated {
                        Duration::from_millis(180)
                    } else {
                        Duration::ZERO
                    }));
                }
            } else {
                self.toast = None
            }
        }
    }
}
