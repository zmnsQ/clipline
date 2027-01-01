#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod art;
mod autostart;
mod card;
mod convert;
mod editor;
mod graphics;
mod history;
mod media;
mod media_engine;
mod motion;
mod platform;
mod shortcuts;
mod wellness;
use art::*;
mod board;
mod desk;
mod dialogs;
mod notice;
mod outgoing;
mod pet;
mod quota;
mod reference;
mod sticky;
mod storage;
mod sweep;
mod toolbox;
mod update;
mod web;
mod workspace;
use card::Operation;
use egui::{Context, ViewportCommand as View};
use history::{Item, Kind, Library, Store};
use image::RgbaImage;
use std::{collections::HashMap, time::Duration};
use workspace::{Tools, Windows};

const MOD: &str = if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl"
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if update::helper() || storage::helper() {
        return Ok(());
    }
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--clipline-lid-helper"))
    {
        toolbox::lid::windows::helper();
        return Ok(());
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--claude-statusline")) {
        quota::statusline::receive();
        return Ok(());
    }
    let logo = image::load_from_memory(include_bytes!("../assets/logo.png"))
        .unwrap()
        .into_rgba8();
    let mut opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_titlebar_shown(false)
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
                    "晾剪已在运行，请从系统菜单打开主窗口。".to_owned()
                } else {
                    format!("无法打开本地记录，原有文件不会被覆盖。\n{err}")
                })
                .show();
            eprintln!("{err}");
            return Ok(());
        }
    };
    let level = workspace::level(&store.data, store.data.immersive, false);
    opts.viewport = opts
        .viewport
        .with_window_level(level)
        .with_active(level != egui::WindowLevel::AlwaysOnBottom);
    graphics::run(opts, store)
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    All,
    Kind(Kind),
    Stars,
}
enum Dialog {
    Welcome,
    PetSettings(usize),
    Rendering,
    Settings,
    Shortcuts(dialogs::BindingsPanel),
    CardMenu(u64),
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
    updates: update::Updates,
    conversion: convert::Queue,
    autostart: bool,
    toolbox: toolbox::Toolbox,
    web: web::Pages,
    graphics: graphics::Info,
    desk: desk::Desk,
    ropes: board::Ropes,
    outgoing: outgoing::Outgoing,
    stage: motion::Stage,
    returning: Option<editor::ReturnFlight>,
    art: Art,
    store: Store,
    platform: platform::Platform,
    thumbs: HashMap<u64, egui::TextureHandle>,
    windows: Windows,
    pins: reference::Pins,
    stickies: sticky::Notes,
    sweep: sweep::Sweep,
    quotas: quota::Quotas,
    storage: storage::Storage,
    tools: Tools,
    tab: Tab,
    query: String,
    selection: Option<platform::Selection>,
    clock: f64,
    copied: Option<(u64, f64)>,
    focus: Option<usize>,
    focus_after_edit: Option<u64>,
    reset_scroll: bool,
    follow_focus: bool,
}
impl App {
    fn new(ctx: &Context, store: Store, graphics: graphics::Info) -> Self {
        init(ctx);
        let art = Art::new(ctx);
        let platform = platform::Platform::new(ctx, store.data.shortcuts);
        platform.set_monitoring(store.data.monitoring);
        let welcome = store.data.first_launch && !store.data.immersive;
        Self {
            updates: update::Updates::default(),
            conversion: convert::Queue::default(),
            autostart: autostart::enabled(),
            toolbox: toolbox::Toolbox::default(),
            web: web::Pages::default(),
            art,
            graphics,
            stage: motion::Stage::default(),
            desk: desk::Desk::default(),
            ropes: board::Ropes::default(),
            outgoing: outgoing::Outgoing::default(),
            returning: None,
            sweep: sweep::Sweep::default(),
            stickies: sticky::Notes::restore(&store),
            store,
            platform,
            thumbs: HashMap::new(),
            windows: Windows::default(),
            pins: reference::Pins::default(),
            quotas: quota::Quotas::default(),
            storage: Default::default(),
            tools: Tools {
                dialog: welcome.then_some(Dialog::Welcome),
                ..Default::default()
            },
            tab: Tab::All,
            query: String::new(),
            selection: None,
            clock: 0.,
            copied: None,
            focus: None,
            reset_scroll: false,
            follow_focus: false,
            focus_after_edit: None,
        }
    }
    fn toggle_autostart(&mut self) {
        match autostart::set(!self.autostart) {
            Ok(()) => self.autostart = autostart::enabled(),
            Err(e) => self.error(e),
        }
    }
    fn apply_shortcuts(&mut self, new: shortcuts::Shortcuts) -> Result<(), String> {
        self.platform.apply_shortcuts(&mut self.store, new)
    }
    fn message(&mut self, text: impl Into<String>) {
        let mut toast = notice::Toast::new(text, self.clock, false);
        toast.origin = self.tools.origin();
        self.tools.toast = Some(toast);
    }
    fn error(&mut self, text: impl ToString) {
        let mut toast = notice::Toast::new(text.to_string(), self.clock, true);
        toast.origin = self.tools.origin();
        self.tools.toast = Some(toast);
    }
    fn reset(&mut self) {
        self.focus = None;
        self.focus_after_edit = None;
        self.reset_scroll = true;
    }
    fn show_latest(&mut self) {
        if self.tools.desktop {
            self.desk.reveal_latest();
            return;
        }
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
    fn save_file(&mut self, image: &RgbaImage) {
        self.export_png(image);
    }
    fn export_png(&mut self, image: &RgbaImage) -> bool {
        if let Some(mut path) = platform::save_path(&format!("Clipline-{}.png", history::now())) {
            if path.extension().is_none() {
                path.set_extension("png");
            }
            match history::save_png(image, &path) {
                Ok(()) => {
                    self.message("已保存 PNG 图片");
                    return true;
                }
                Err(e) => self.error(format!("保存失败，{e}")),
            }
        }
        false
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
    fn native(&mut self, ctx: &Context, frame: &eframe::Frame) {
        use platform::Event;
        for event in self.platform.poll() {
            match event {
                Event::Files(paths) => {
                    self.change(|data| {
                        data.add_files(&paths);
                    });
                }
                Event::Text(text) => {
                    self.add_text(text, 0);
                }
                Event::Image(img) => {
                    self.add_image(&img, Kind::Image, String::new());
                }
                Event::Sticky => self.stickies.create(),
                Event::Show => self.open_library(ctx, true),
                Event::Summon => self.summon_here(ctx),
                #[cfg(any(windows, target_os = "macos"))]
                Event::Menu(action) => self.system_menu(ctx, frame, action),
                Event::Capture => self.capture(ctx, frame),
                Event::Copied(source, result) => self.copy_result(source, result),
                Event::Error(e) => self.error(e),
            }
        }
    }
    fn start_conversion(
        &mut self,
        ctx: &Context,
        paths: Vec<std::path::PathBuf>,
        target: &'static str,
    ) {
        if let Err(reason) = self.conversion.start(ctx, paths, target) {
            self.error(reason);
        }
    }

    fn conversion_label(&self) -> Option<String> {
        self.conversion.label()
    }

    fn finish_conversion(&mut self) {
        if let Some((files, summary)) = self.conversion.poll() {
            if files.is_empty() {
                self.error(summary);
            } else if let Err(reason) = self.record_converted(files) {
                self.error(format!("已另存到原目录，但挂绳失败：{reason}"));
            } else {
                self.message(summary);
            }
        }
    }

    fn operate(&mut self, op: Operation) {
        use Operation::*;
        match op {
            Select(id) => self.tools.selected = Some(id),
            Menu(id) => {
                self.tools.selected = Some(id);
                self.tools.dialog = Some(Dialog::CardMenu(id));
            }
            Lift(id) => self.outgoing.begin(
                id,
                self.clock,
                self.store.data.immersive && !self.tools.desktop,
            ),
            Star(id, button) => {
                let Some(item) = self.store.data.find(id) else {
                    return;
                };
                let star = !item.star;
                if self.change(|s| {
                    if let Some(i) = s.get_mut(id) {
                        i.star = star;
                    }
                }) {
                    self.message(if star { "已收藏" } else { "已取消收藏" });
                }
                if let Some(toast) = &mut self.tools.toast {
                    toast.button = button;
                    if button.is_some() {
                        toast.origin = None;
                    }
                }
            }
            Check(id, n) => {
                self.change(|s| {
                    if let Some(task) = s
                        .stickies
                        .get_mut(&id)
                        .and_then(|note| note.tasks.get_mut(n))
                    {
                        task.done = !task.done;
                        return;
                    }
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
            EditText(id) => {
                if self
                    .store
                    .data
                    .find(id)
                    .is_some_and(|i| i.kind == Kind::Text)
                {
                    self.tools.selected = Some(id);
                    self.write(Some(id));
                }
            }
            Detail(id) => {
                self.tools.folder = self.store.data.find(id).and_then(dialogs::FolderView::open);
                self.tools.dialog = Some(Dialog::Detail(id));
            }
            Pin(id) if self.store.data.stickies.contains_key(&id) => {
                self.tools.dialog = None;
                self.stickies.open(id);
            }
            Pin(id)
                if self
                    .store
                    .data
                    .find(id)
                    .is_some_and(|item| item.kind == Kind::Link) =>
            {
                self.tools.dialog = None;
                self.web.request(id);
            }
            Pin(id) => self.pins.request(id, self.tools.desktop),
            Copy(id, button) => {
                let source = self.tools.copy_source(Some(id), button);
                if let Some(item) = self.store.data.find(id) {
                    if let Some(note) = self.store.data.stickies.get(&id) {
                        let text = sticky::contents(&item.text, note);
                        if text.is_empty()
                            && let Some(&image) = note.images.first()
                        {
                            match self.store.sticky_image(id, image, false) {
                                Ok(rgba) => self.platform.copy_image(rgba, source),
                                Err(e) => self.error(e),
                            }
                        } else {
                            self.platform.copy_text(&text, source);
                        }
                    } else if item.kind == Kind::File {
                        match self.store.data.collection_paths(id) {
                            Ok(Some(paths)) => self.platform.copy_files(paths, source),
                            Ok(None) => self
                                .platform
                                .copy_files(vec![item.text.clone().into()], source),
                            Err(message) => self.error(message),
                        }
                    } else if item.kind.image() {
                        match self.store.image(id, false) {
                            Ok(img) => self.platform.copy_image(img, source),
                            Err(e) => {
                                self.error(e);
                                if let Some(toast) = &mut self.tools.toast {
                                    toast.button = button;
                                    if button.is_some() {
                                        toast.origin = None;
                                    }
                                }
                            }
                        }
                    } else {
                        self.platform.copy_text(&item.text, source)
                    }
                }
            }
            Mark(id, _) => {
                if let Some(c) = self.store.data.find(id) {
                    self.tools.editor_kind = c.kind;
                }
                match self.store.image(id, false) {
                    Ok(img) => {
                        self.tools.dialog = None;
                        self.tools.editor = Some(editor::Editor::new(img, CJK));
                    }
                    Err(e) => self.error(e),
                }
            }
            Delete(id) => self.tools.dialog = Some(Dialog::Remove(Remove::One(id))),
        }
    }
    fn annotate(&mut self, ctx: &Context) {
        let bounds = self
            .tools
            .annotation_bounds(ctx.screen_rect(), self.card_panel_scale());
        let ed = self.tools.editor.as_mut().unwrap();
        let action = if self.tools.desktop {
            ed.show_desktop(ctx, bounds)
        } else {
            ed.show(ctx)
        };
        if let Some(action) = action {
            use editor::Action::*;
            match action {
                Close => self.tools.editor = None,
                Save(img) => {
                    if let Some(id) =
                        self.add_image(&img, self.tools.editor_kind, "标注图片".into())
                    {
                        if !self.tools.desktop
                            && motion::enabled(ctx)
                            && self.tools.dialog.is_none()
                        {
                            self.returning = self.tools.editor.as_ref().and_then(|ed| ed.saved(id));
                        }
                        self.tools.editor = None;
                        if self.tools.dialog.is_none() {
                            self.show_latest();
                        }
                        if self.store.data.immersive {
                            self.desk.reveal_latest();
                        }
                        if self.tools.editor_kind == Kind::Shot {
                            self.platform
                                .copy_image(img, self.tools.copy_source(Some(id), None));
                        } else {
                            self.message("已保存到晾衣绳")
                        }
                    }
                }
                Copy(img) => {
                    self.platform
                        .copy_image(img, self.tools.copy_source(None, None));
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
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.toolbox.reset();
        self.stickies.flush(&mut self.store);
        self.finish_sweep();
        self.updates.exit();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.; 4]
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        static STARTED: std::sync::Once = std::sync::Once::new();
        STARTED.call_once(update::started);
        self.clock = ctx.input(|i| i.time);
        self.finish_conversion();
        let (quit, note) = self.updates.tick(
            ctx,
            self.store.data.auto_update,
            self.busy_for_update() || self.conversion_label().is_some(),
        );
        if let Some(note) = note {
            self.message(note);
        }
        if quit {
            #[cfg(any(windows, target_os = "macos"))]
            self.system_menu(ctx, frame, platform::Action::Quit);
            return;
        }
        motion::set_enabled(ctx, !self.store.data.reduce_motion);
        let usb_page = matches!(self.tools.dialog, Some(Dialog::PetSettings(8)));
        self.storage.sync(
            ctx,
            &self.store.data,
            usb_page || (self.desk.picker && self.toolbox.storage_page),
        );
        self.desk.reserve_devices(self.storage.layout);
        self.toolbox.tick_pomodoro(
            ctx,
            self.store.data.immersive || matches!(self.tools.dialog, Some(Dialog::PetSettings(6))),
        );
        self.desk.wellness.sync(ctx, &self.store.data.reminders);
        self.desk.playback.sync(
            ctx,
            self.store.data.media_enabled
                && (self.store.data.immersive
                    || matches!(self.tools.dialog, Some(Dialog::PetSettings(4)))),
        );
        if !self.store.data.immersive
            && self.windows.capture.is_none()
            && self.selection.is_none()
            && let Some(note) = self.desk.wellness.take_notice()
        {
            self.message(format!("{} · {}", note.title, note.text));
        }
        if !self.store.data.immersive
            && self.windows.capture.is_none()
            && self.selection.is_none()
            && let Some(note) = self.toolbox.take_pomodoro_notice()
        {
            self.message(format!("{} · {}", note.title, note.text));
        }
        self.views(ctx, frame);
        self.web
            .show(ctx, frame, &self.store, self.toolbox.simulating());
        if self.store.data.immersive {
            self.toolbox.show(ctx, self.desk.pet_work_rect(ctx));
        } else {
            self.toolbox.leave_desktop();
        }
        #[cfg(windows)]
        {
            graphics::sync(ctx, self.store.data.transparent_compat);
            graphics::present(ctx, self.store.data.immersive);
        }
        #[cfg(any(windows, target_os = "macos"))]
        self.platform.sync_menu(&self.store.data);
    }
}
