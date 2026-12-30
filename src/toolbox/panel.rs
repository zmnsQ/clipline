use super::*;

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
        let at = |x, y| r.min + vec2(x, y);
        let ctx = ui.ctx();
        let title = if self.confirm_lid {
            "合盖不休眠"
        } else {
            "工具箱"
        };
        p.text(at(50., 29.), Align2::LEFT_CENTER, title, bold(17.), INK);
        if self.confirm_lid {
            symbol(p, at(219., 83.), 3, 1.);
            let warning = if cfg!(target_os = "macos") {
                "需要管理员授权，期间会暂停整台 Mac 的睡眠。"
            } else {
                "临时调整当前电源计划，接通电源和使用电池时均生效。"
            };
            for (i, line) in [
                warning,
                "最长 1 小时，退出桌面模式时提前恢复。",
                "请保持散热，放入包中前先关闭此功能。",
            ]
            .iter()
            .enumerate()
            {
                centered(
                    p,
                    at(219., 130. + i as f32 * 25.),
                    line,
                    14.,
                    if i == 2 { rgb(0xc26432) } else { SUB },
                );
            }
            if button(ui, p, "取消", at(145., 235.), 124., false) && enabled {
                self.confirm_lid = false;
            }
            if button(ui, p, "开启 1 小时", at(293., 235.), 144., true) && enabled {
                self.confirm_lid = false;
                self.error = self.lid.start(ctx).err();
            }
            return false;
        }
        if self.timer.entry(ui, p, at(176., 28.), minutes) && enabled {
            self.open_pomodoro();
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        let wellness = Rect::from_center_size(at(297., 28.), vec2(94., 32.));
        let item = area(ui, "life-reminders", wellness, "");
        let over = hover(ctx, item.id.with("hot"), item.hovered());
        p.rect_filled(wellness, 12, mix(rgb(0xfff3dd), rgb(0xffe7bd), over));
        crate::wellness::bell(p, at(268., 28.), over);
        label(p, at(281., 28.), "生活提醒", 13., rgb(0xa65a0e));
        if item.clicked() && enabled {
            self.open_wellness();
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        let sleep = Rect::from_center_size(at(386., 28.), vec2(74., 32.));
        let power = area(ui, "sleep-display", sleep, "让屏幕休眠");
        let h = hover(ctx, power.id.with("over"), power.hovered());
        p.rect_filled(sleep, 12, mix(rgb(0xeceaff), rgb(0xe1dcff), h));
        let moon = sleep.left_center() + vec2(20., 0.);
        let violet = rgb(0x6957ce);
        p.circle_filled(moon, 7.3, violet);
        p.circle_filled(
            moon + vec2(3.3, -3.2),
            6.4,
            mix(rgb(0xeceaff), rgb(0xe1dcff), h),
        );
        p.circle_filled(moon + vec2(5., -4. - h), 1.5, violet);
        label(p, moon + vec2(15., 0.), "息屏", 13.5, violet);
        if power.clicked() && enabled {
            self.error = display_off().err();
            return self.error.is_none();
        }
        // Two toggles above two actions. The component sits beside the pet
        // and fits inside the same input mask as the other settings pages.
        for (i, name) in ["隐藏桌面图标", "合盖不休眠"].into_iter().enumerate() {
            let tile = Rect::from_min_size(at(14. + 208. * i as f32, 53.), vec2(201., 61.));
            let row = area(ui, ("tool-option", i), tile, "");
            let over = hover(ctx, row.id.with("hot"), row.hovered());
            let active = if i == 0 {
                self.hidden.is_some()
            } else {
                self.lid.active()
            };
            let left = tile.left_center();
            p.rect_filled(
                tile,
                15,
                mix(
                    if active { rgb(0xeaf4ff) } else { rgb(0xf3f6fb) },
                    rgb(0xe8effa),
                    over,
                ),
            );
            symbol(p, left + vec2(26., 0.), if i == 0 { 0 } else { 3 }, over);
            let sub = if i == 0 {
                if active {
                    "已隐藏".into()
                } else {
                    "保留壁纸".into()
                }
            } else if self.lid.pending() {
                "等待系统授权".into()
            } else if let Some(n) = self.lid.minutes() {
                format!("剩余 {n} 分钟")
            } else {
                "最长 1 小时".into()
            };
            label(p, left + vec2(50., -10.), name, 14., INK);
            label(p, left + vec2(50., 11.), &sub, 12., DIM);
            crate::dialogs::setting_switch(p, &row, left + vec2(169., 0.), active, over);
            if row.clicked() && enabled {
                self.error = None;
                if i == 0 {
                    self.error = self.toggle_icons().err();
                } else if matches!(self.overlay, Some(Overlay::Cleaning { .. })) {
                    self.error = Some("请先结束清洁模式".into());
                } else if active {
                    self.lid = lid::Session::default();
                } else {
                    self.confirm_lid = true;
                }
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
        let error = self.error.is_some();
        let (h, gap) = if error { (61., 6.) } else { (73., 8.) };
        for (i, title) in ["清洁模式", "系统更新摸鱼"].into_iter().enumerate() {
            let row = Rect::from_min_size(at(14., 121. + i as f32 * (h + gap)), vec2(409., h));
            let c = row.left_center();
            p.rect_filled(row, 15, rgb(0xf3f6fb));
            let hovered = ctx.input(|s| s.pointer.hover_pos().is_some_and(|pos| row.contains(pos)));
            let hot = hover(ctx, ui.id().with(("tool-ink", i)), hovered);
            symbol(p, c + vec2(29., 0.), i + 1, hot);
            label(p, c + vec2(56., -11.), title, 15., INK);
            if i == 0 {
                label(
                    p,
                    c + vec2(56., 12.),
                    &format!("{UNLOCK} 解锁 · 最长 3 分钟"),
                    12.,
                    SUB,
                );
                if button(
                    ui,
                    p,
                    "锁定键盘",
                    row.right_center() - vec2(66., 0.),
                    101.,
                    true,
                ) && enabled
                {
                    if self.lid.pending() {
                        self.error = Some("请先完成电源授权".into());
                        return false;
                    }
                    if matches!(self.overlay, Some(Overlay::Cleaning { .. })) {
                        return true;
                    }
                    match clean::Guard::start() {
                        Ok(guard) => {
                            self.overlay = Some(Overlay::Cleaning {
                                started: Instant::now(),
                                _guard: guard,
                            });
                            ctx.request_repaint_of(ViewportId::ROOT);
                            return true;
                        }
                        Err(e) => self.error = Some(e),
                    }
                }
            } else {
                label(p, c + vec2(56., 12.), "全屏模拟 · 按任意键退出", 12., SUB);
                for (apple, txt, offset, w) in
                    [(true, "macOS", 155., 80.), (false, "Windows", 61., 94.)]
                {
                    if button(
                        ui,
                        p,
                        txt,
                        row.right_center() - vec2(offset, 0.),
                        w,
                        apple == cfg!(target_os = "macos"),
                    ) && enabled
                    {
                        if self.lid.pending() {
                            self.error = Some("请先完成电源授权".into());
                            return false;
                        }
                        if self.overlay.is_some() {
                            self.error = Some("请先结束清洁模式".into());
                            return false;
                        }
                        self.overlay = Some(Overlay::Update {
                            started: Instant::now(),
                            apple,
                            focused: false,
                            requested: false,
                        });
                        ctx.request_repaint_of(ViewportId::ROOT);
                        return true;
                    }
                }
            }
        }
        if let Some(e) = &self.error {
            let msg = short(p, e, font(12.5), 407.);
            label(p, at(17., 269.), &msg, 12.5, RED);
        }
        false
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

pub(super) fn symbol(p: &Painter, c: Pos2, i: usize, hot: f32) {
    let at = |x, y| c + vec2(x, y);
    let box_at = |x, y, w, h| Rect::from_center_size(at(x, y), vec2(w, h));
    let color = rgb([0x367feb, 0x15ad98, 0x7c65ee, 0xe9903e][i]);
    p.circle_filled(c, 18.5, mix(WHITE, color, 0.14));
    if i == 1 {
        p.rect_filled(box_at(0., 1., 25., 16.), 4, color);
        for y in [-3., 1.] {
            for x in [-8., -4., 0., 4., 8.] {
                p.rect_filled(box_at(x, y, 2.4, 2.2), 1, WHITE);
            }
        }
        p.rect_filled(box_at(0., 5., 12., 1.8), 1, WHITE);
        let star = at(8., -9. - hot * 2.);
        for d in [Vec2::X, Vec2::Y] {
            p.line_segment(
                [star - d * 3., star + d * 3.],
                Stroke::new(1.8_f32, rgb(0xffaf39)),
            );
        }
        return;
    }
    let y = if i == 3 { -1. - hot } else { -2. };
    p.rect_filled(box_at(0., y, 22., 15.), 3, color);
    if i == 3 {
        p.rect_filled(box_at(0., y, 18., 11.), 2, rgb(0xfff3da));
        p.rect_filled(box_at(0., 8., 27., 2.7), 1, color);
        p.circle_filled(at(0., y), 4., color);
        p.circle_filled(at(2., y - 2.), 3.5, rgb(0xfff3da));
    } else {
        p.rect_filled(box_at(0., 6., 3., 6.), 1, color);
        p.rect_filled(box_at(0., 9., 12., 2.3), 1, color);
        if i == 0 {
            for y in [-5., 0.] {
                for x in [-7., -2.] {
                    p.rect_filled(box_at(x, y, 3.2, 3.2), 1, white((245. - hot * 159.) as u8));
                }
            }
        } else {
            p.rect_filled(box_at(0., -2., 15., 2.6), 1, white(100));
            let w = 7. + hot * 5.;
            p.rect_filled(box_at(-7.5 + w / 2., -2., w, 2.6), 1, WHITE);
        }
    }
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
