use super::*;
mod symbols;

#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq)]
pub(super) enum Confirm {
    Lid,
    Display,
    Clean,
    Update,
}

#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq)]
enum Tool {
    Focus,
    Wellness,
    Icons,
    Storage,
    Ask(Confirm),
}

const TOOLS: [Tool; 8] = [
    Tool::Focus,
    Tool::Wellness,
    Tool::Icons,
    Tool::Ask(Confirm::Lid),
    Tool::Ask(Confirm::Display),
    Tool::Storage,
    Tool::Ask(Confirm::Clean),
    Tool::Ask(Confirm::Update),
];

impl Tool {
    fn title(self) -> &'static str {
        match self {
            Self::Focus => "番茄钟",
            Self::Wellness => "生活提醒",
            Self::Icons => "隐藏桌面图标",
            Self::Storage => "USB 存储",
            Self::Ask(Confirm::Lid) => "合盖不休眠",
            Self::Ask(Confirm::Display) => "屏幕休眠",
            Self::Ask(Confirm::Clean) => "清洁模式",
            Self::Ask(Confirm::Update) => "系统更新摸鱼",
        }
    }
    fn card(self, ui: &Ui, p: &Painter, bounds: Rect, subtitle: &str, active: bool) -> bool {
        let tap = area(ui, ("tool-card", self), bounds, "");
        let hot = hover(
            ui.ctx(),
            tap.id.with("hot"),
            tap.hovered() || tap.has_focus(),
        );
        let press = hover(
            ui.ctx(),
            tap.id.with("press"),
            tap.is_pointer_button_down_on(),
        );
        let tint = self.color();
        let tile = if crate::motion::enabled(ui.ctx()) {
            bounds
                .translate(vec2(0., press - hot * 0.65))
                .shrink(press * 0.8)
        } else {
            bounds
        };
        let base = if active {
            mix(WHITE, tint, 0.085)
        } else {
            rgb(0xf4f7fb)
        };
        p.rect_filled(tile, 13, mix(base, mix(WHITE, tint, 0.11), hot));
        p.rect_stroke(
            tile,
            13,
            Stroke::new(1_f32, tint.gamma_multiply(0.24 * hot)),
            StrokeKind::Inside,
        );
        let left = tile.left_center();
        self.symbol(p, left + vec2(26., 0.), hot);
        p.text(
            left + vec2(52., -9.5),
            Align2::LEFT_CENTER,
            self.title(),
            bold(14.5),
            INK,
        );
        label(
            p,
            left + vec2(52., 10.5),
            subtitle,
            12.,
            if active { mix(tint, INK, 0.28) } else { SUB },
        );
        if matches!(self, Self::Icons | Self::Ask(Confirm::Lid)) {
            crate::dialogs::setting_switch(
                p,
                &tap,
                tile.right_center() - vec2(32., 0.),
                active,
                hot,
            );
        } else {
            icon(
                p,
                "chevron-right",
                tile.right_center() - vec2(18. - hot * 1.8, 0.),
                15.,
                mix(rgb(0x8da0b8), tint, hot),
            );
        }
        tap.clicked()
    }
}

fn bounds(r: Rect, i: usize) -> Rect {
    Rect::from_min_size(
        r.min + vec2(14. + 209. * (i % 2) as f32, 51. + 58. * (i / 2) as f32),
        vec2(201., 51.),
    )
}

pub(super) fn clean_icon(p: &Painter, c: Pos2) {
    Tool::Ask(Confirm::Clean).symbol(p, c, 0.);
}

impl Toolbox {
    pub(crate) fn picker(
        &mut self,
        ui: &Ui,
        p: &Painter,
        r: Rect,
        enabled: bool,
        minutes: &mut [u8; 3],
    ) -> bool {
        if self.pomodoro_page {
            self.timer.picker(ui, p, r, enabled, minutes);
            return false;
        }
        if let Some(step) = self.confirm {
            return self.confirm_action(ui, p, r, enabled, step);
        }
        let ctx = ui.ctx();
        let header = r.min + vec2(50., 29.);
        p.text(header, Align2::LEFT_CENTER, "工具箱", bold(17.), INK);
        if let Some(error) = &self.error {
            let message = short(p, error, font(12.5), 273.);
            icon(p, "circle-alert", header + vec2(83., 0.), 15., RED);
            label(p, header + vec2(95., 0.), &message, 12.5, RED);
        }

        let timer = self.timer.summary(minutes);
        let power = if self.lid.pending() {
            "等待系统授权".to_string()
        } else if let Some(n) = self.lid.minutes() {
            format!("剩余 {n} 分钟")
        } else {
            "最长 1 小时".to_string()
        };
        for (i, tool) in TOOLS.into_iter().enumerate() {
            let (text, active) = match tool {
                Tool::Focus => (timer.as_str(), self.timer.active()),
                Tool::Wellness => ("天气、喝水和久坐", false),
                Tool::Icons if self.hidden.is_some() => ("已隐藏", true),
                Tool::Icons => ("只保留壁纸", false),
                Tool::Storage => ("查看外接设备", false),
                Tool::Ask(Confirm::Lid) => (power.as_str(), self.lid.active()),
                Tool::Ask(Confirm::Display) => ("关闭显示，保持运行", false),
                Tool::Ask(Confirm::Clean) => ("暂时锁定键盘", false),
                Tool::Ask(Confirm::Update) => ("全屏模拟更新", false),
            };
            if tool.card(ui, p, bounds(r, i), text, active) && enabled {
                self.error = None;
                match tool {
                    Tool::Focus => self.open_pomodoro(),
                    Tool::Wellness => self.open_wellness(),
                    Tool::Storage => self.open_storage(),
                    Tool::Icons => self.error = self.toggle_icons().err(),
                    Tool::Ask(_) if self.lid.pending() => {
                        self.error = Some("请先完成电源授权".into())
                    }
                    Tool::Ask(Confirm::Lid) if active => self.lid = lid::Session::default(),
                    Tool::Ask(Confirm::Clean)
                        if matches!(self.overlay, Some(Overlay::Cleaning { .. })) =>
                    {
                        return true;
                    }
                    Tool::Ask(_) if self.overlay.is_some() => {
                        self.error = Some("请先结束当前全屏或清洁模式".into())
                    }
                    Tool::Ask(step) => self.confirm = Some(step),
                }
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
        false
    }

    // Opening a card never locks input, starts a fullscreen window or
    // changes the power plan. The second click uses a different widget ID.
    fn confirm_action(
        &mut self,
        ui: &Ui,
        p: &Painter,
        r: Rect,
        enabled: bool,
        step: Confirm,
    ) -> bool {
        let at = |x, y| r.min + vec2(x, y);
        let ctx = ui.ctx();
        let tool = Tool::Ask(step);
        p.text(
            at(50., 29.),
            Align2::LEFT_CENTER,
            tool.title(),
            bold(17.),
            INK,
        );
        let update = step == Confirm::Update;
        tool.symbol(p, at(219., if update { 64. } else { 80. }), 1.);
        let unlock = format!("按 {UNLOCK} 或点击「解锁」恢复输入。");
        let (action, lines) = match step {
            Confirm::Lid => (
                "开启 1 小时",
                [
                    if cfg!(target_os = "macos") {
                        "需要管理员授权，期间会暂停整台 Mac 的睡眠。"
                    } else {
                        "临时调整当前电源计划，接通电源和使用电池时均生效。"
                    },
                    "最长 1 小时，退出桌面模式时提前恢复。",
                    "请保持散热，放入包中前先关闭此功能。",
                ],
            ),
            Confirm::Display => (
                "立即息屏",
                [
                    "关闭屏幕显示，电脑继续运行。",
                    "移动鼠标或按键即可唤醒屏幕。",
                    "息屏不会代替系统锁屏。",
                ],
            ),
            Confirm::Clean => (
                "锁定键盘",
                [
                    "临时阻止键盘输入，方便擦拭键盘。",
                    unlock.as_str(),
                    "3 分钟后自动解锁。",
                ],
            ),
            Confirm::Update => (
                "",
                [
                    "选择一种全屏效果，不会安装更新。",
                    "按任意键或点击屏幕退出。",
                    "",
                ],
            ),
        };
        for (i, line) in lines.into_iter().enumerate() {
            let y = if update { 106. } else { 125. };
            centered(
                p,
                at(219., y + 25. * i as f32),
                line,
                14.,
                if i == 2 { rgb(0xb36528) } else { SUB },
            );
        }
        let cancel = if update { 219. } else { 145. };
        if button(ui, p, "取消", at(cancel, 235.), 124., false) && enabled {
            self.confirm = None;
            ctx.request_repaint_of(ViewportId::ROOT);
            return false;
        }
        let mut mac = false;
        if update {
            // The platform choices are clear of the original tile. A double
            // click on that tile must never open a fullscreen simulation.
            for (apple, name, x) in [(true, "macOS", 145.), (false, "Windows", 293.)] {
                let selected = button(
                    ui,
                    p,
                    name,
                    at(x, 178.),
                    137.,
                    apple == cfg!(target_os = "macos"),
                );
                if enabled && selected {
                    self.confirm = None;
                    mac = apple;
                }
            }
            if self.confirm.is_some() {
                return false;
            }
        } else if !(button(ui, p, action, at(293., 235.), 144., true) && enabled) {
            return false;
        }
        self.confirm = None;
        ctx.request_repaint_of(ViewportId::ROOT);
        match step {
            Confirm::Lid => {
                self.error = self.lid.start(ctx).err();
                false
            }
            Confirm::Display => {
                self.error = display_off().err();
                self.error.is_none()
            }
            Confirm::Clean => match clean::Guard::start() {
                Ok(guard) => {
                    self.overlay = Some(Overlay::Cleaning {
                        started: Instant::now(),
                        _guard: guard,
                    });
                    true
                }
                Err(e) => {
                    self.error = Some(e);
                    false
                }
            },
            Confirm::Update => {
                self.overlay = Some(Overlay::Update {
                    started: Instant::now(),
                    apple: mac,
                    focused: false,
                    requested: false,
                });
                true
            }
        }
    }
}

fn button(ui: &Ui, p: &Painter, text: &str, pos: Pos2, width: f32, primary: bool) -> bool {
    let r = Rect::from_center_size(pos, vec2(width, 34.));
    let res = area(ui, ("tool", text), r, "");
    let over = hover(ui.ctx(), res.id.with("over"), res.hovered());
    let pressed = hover(
        ui.ctx(),
        res.id.with("pressed"),
        res.is_pointer_button_down_on(),
    );
    let fill = if primary {
        mix(BLUE, rgb(0x215ce1), over)
    } else {
        mix(WHITE, rgb(0xe5eefe), over)
    };
    p.rect_filled(r.shrink(pressed), 12, fill);
    centered(p, pos, text, 13.5, if primary { WHITE } else { BLUE });
    res.clicked()
}

#[cfg(windows)]
fn display_off() -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetDesktopWindow, PostMessageW, SC_MONITORPOWER, WM_SYSCOMMAND,
    };
    // The shell handles the same monitor-off request used by the system idle timer.
    if unsafe {
        PostMessageW(
            GetDesktopWindow(),
            WM_SYSCOMMAND,
            SC_MONITORPOWER as usize,
            2,
        )
    } != 0
    {
        Ok(())
    } else {
        Err("系统未接受屏幕休眠请求".into())
    }
}

#[cfg(not(windows))]
fn display_off() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let command = ("/usr/bin/pmset", &["displaysleepnow"][..]);
    #[cfg(target_os = "linux")]
    let command = ("/usr/bin/xset", &["dpms", "force", "off"][..]);
    if std::process::Command::new(command.0)
        .args(command.1)
        .output()
        .is_ok_and(|o| o.status.success() && o.stderr.is_empty())
    {
        Ok(())
    } else {
        Err("当前显示设备无法进入休眠".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_have_separate_targets_and_a_second_click_away_from_the_card() {
        let panel = rect(10., 20., 438., 290.);
        for (i, tool) in TOOLS.into_iter().enumerate() {
            let tile = bounds(panel, i);
            assert!(panel.shrink(12.).contains_rect(tile));
            for other in 0..i {
                assert!(!tile.intersects(bounds(panel, other)));
            }
            match tool {
                Tool::Ask(Confirm::Update) => {
                    for x in [145., 293.] {
                        assert!(!tile.contains(panel.min + vec2(x, 178.)));
                    }
                }
                Tool::Ask(_) => assert!(!tile.intersects(Rect::from_center_size(
                    panel.min + vec2(293., 235.),
                    vec2(144., 34.)
                ))),
                _ => {}
            }
        }
    }

    #[test]
    fn returning_from_storage_or_a_confirmation_keeps_the_tools_open() {
        let mut t = Toolbox::default();
        t.open_storage();
        assert!(t.panel && t.storage_page);
        assert!(t.back_to_tools());
        assert!(t.panel && !t.storage_page);
        assert!(!t.back_to_tools());
        t.confirm = Some(Confirm::Clean);
        assert!(t.back_to_tools());
        assert!(t.panel && t.confirm.is_none() && t.overlay.is_none());
        t.open_storage();
        t.open_pomodoro();
        assert!(t.pomodoro_page && !t.storage_page);
        t.open_storage();
        t.open_wellness();
        assert!(t.wellness_page && !t.pomodoro_page && !t.storage_page);
        t.close_panel();
        assert!(!t.panel && !t.wellness_page);
    }
}
