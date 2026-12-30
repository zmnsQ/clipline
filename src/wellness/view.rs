use super::*;
use crate::{
    App,
    art::*,
    motion::{hover, mix},
};
use egui::*;

#[derive(Default)]
pub(super) struct Editor {
    pub(super) open: bool,
    query: String,
    pending: Option<Reply<Vec<City>>>,
    choices: Vec<City>,
    error: Option<String>,
    enable: Option<usize>,
}
impl Editor {
    fn show(&mut self, ui: &mut Ui, p: &Painter, r: Rect, prefs: &mut Preferences) {
        let at = |x, y| r.min + vec2(x, y);
        label(p, at(49., 29.), "选择城市", 17., INK);
        let cancel = area(
            ui,
            "city-cancel",
            center(at(388., 29.).x, at(0., 29.).y, 66., 32.),
            "",
        );
        centered(p, cancel.rect.center(), "返回", 14., BLUE);
        if cancel.clicked() {
            *self = Self::default();
            return;
        }
        let field = Rect::from_min_size(at(17., 53.), vec2(309., 39.));
        p.rect_filled(field, 12, rgb(0xeff4fb));
        let answer = ui.put(
            field.shrink2(vec2(12., 8.)),
            TextEdit::singleline(&mut self.query)
                .frame(false)
                .font(font(15.))
                .char_limit(64)
                .hint_text("输入城市名或拼音"),
        );
        let search = area(
            ui,
            "search-city",
            Rect::from_min_size(at(335., 53.), vec2(86., 39.)),
            "",
        );
        p.rect_filled(search.rect, 12, BLUE);
        centered(
            p,
            search.rect.center(),
            if self.pending.is_some() {
                "搜索中"
            } else {
                "搜索"
            },
            14.,
            WHITE,
        );
        if answer.changed() {
            self.choices.clear();
            self.error = None;
        }
        if (search.clicked() || (answer.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))))
            && self.pending.is_none()
        {
            let query = self.query.clone();
            self.pending = Some(request(ui.ctx(), move || weather::search(&query)));
            self.choices.clear();
            self.error = None;
        }
        if let Some(response) = poll(&mut self.pending) {
            match response {
                Ok(rows) if rows.is_empty() => {
                    self.error = Some("没有找到城市，试试拼音或英文名".into())
                }
                Ok(rows) => self.choices = rows,
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(err) = &self.error {
            label(p, at(20., 119.), err, 13., RED);
        }
        for (i, city) in self.choices.iter().enumerate() {
            let row = area(
                ui,
                ("select-city", i),
                Rect::from_min_size(at(17., 103. + i as f32 * 49.), vec2(404., 43.)),
                "",
            );
            p.rect_filled(
                row.rect,
                12,
                if row.hovered() { FAINT } else { rgb(0xf6f8fb) },
            );
            label(
                p,
                row.rect.left_center() + vec2(15., 0.),
                &short(p, &city.name, font(14.), 355.),
                14.,
                INK,
            );
            icon(
                p,
                "chevron-right",
                row.rect.right_center() - vec2(20., 0.),
                16.,
                BLUE,
            );
            if row.clicked() {
                prefs.city = Some(city.clone());
                if let Some(index) = self.enable {
                    prefs.enabled[index] = true;
                }
                *self = Self::default();
                break;
            }
        }
        label(
            p,
            at(18., 265.),
            "仅将搜索词和所选城市坐标发送至 Open-Meteo",
            12.,
            SUB,
        );
    }
}
impl Wellness {
    pub(crate) fn back(&mut self) -> bool {
        let open = self.editor.open;
        self.editor = Editor::default();
        open
    }
    fn panel(&mut self, ui: &mut Ui, p: &Painter, r: Rect, settings: &mut Preferences) {
        if self.editor.open {
            self.editor.show(ui, p, r, settings);
            return;
        }
        let at = |x, y| r.min + vec2(x, y);
        label(p, at(49., 29.), "生活提醒", 17., INK);
        let city = area(
            ui,
            "reminder-city",
            Rect::from_center_size(at(327., 29.), vec2(188., 32.)),
            "",
        );
        p.rect_filled(city.rect, 11, FAINT);
        let place = settings.city.as_ref().map_or("选择城市", |c| &c.name);
        centered(
            p,
            at(318., 29.),
            &short(p, place, font(13.), 144.),
            13.,
            BLUE,
        );
        icon(p, "chevron-right", at(406., 29.), 14., BLUE);
        if city.clicked() {
            self.editor.open = true;
        }
        let labels = ["喝水", "久坐", "降温", "降雨", "恶劣天气", "日落"];
        for (i, name) in labels.into_iter().enumerate() {
            let tile = Rect::from_min_size(
                at(15. + 208. * (i % 2) as f32, 53. + 65. * (i / 2) as f32),
                vec2(200., 59.),
            );
            let c = tile.left_center();
            let enabled = settings.enabled[i];
            let mut hit = tile;
            if i < 2 {
                hit.min.x = tile.right() - 62.;
            }
            let row = area(ui, ("reminder-switch", i), hit, "");
            let hot = hover(ui.ctx(), row.id.with("hot"), row.hovered());
            p.rect_filled(tile, 13, mix(rgb(0xf3f6fb), FAINT, hot));
            glyph(p, c + vec2(24., 0.), i, 1.28);
            label(p, c + vec2(46., -10.), name, 14., INK);
            crate::dialogs::setting_switch(p, &row, c + vec2(168., 0.), enabled, hot);
            if row.clicked() {
                if i >= 2 && !enabled && settings.city.is_none() {
                    self.editor.open = true;
                    self.editor.enable = Some(i);
                } else {
                    settings.enabled[i] = !enabled;
                }
            }
            if i < 2 {
                let val = settings.intervals[i].clamp(1, 180);
                centered(p, c + vec2(92., 12.), &format!("{val} 分钟"), 12., SUB);
                for (step, offset, symbol) in [(-5, 53., "minus"), (5, 131., "plus")] {
                    let b = c + vec2(offset, 12.);
                    let adjust = area(
                        ui,
                        ("reminder-interval", i, step),
                        Rect::from_center_size(b, Vec2::splat(22.)),
                        "",
                    );
                    p.circle_filled(b, 9., WHITE);
                    icon(p, symbol, b, 12., if adjust.hovered() { BLUE } else { SUB });
                    if adjust.clicked() {
                        settings.intervals[i] = val.saturating_add_signed(step).clamp(5, 180);
                    }
                }
            } else {
                let sub = [
                    "6 小时降 5°C",
                    "3 小时内 ≥ 60%",
                    "未来 3 小时",
                    "提前 30 分钟",
                ][i - 2];
                label(p, c + vec2(46., 11.), sub, 12., SUB);
            }
        }
        let status = if let Some(err) = &self.error {
            err.clone()
        } else if let Some(f) = &self.forecast {
            format!("当前 {:.0}°C  ·  降水概率 {}%", f.temp, f.rain)
        } else if self.fetch.is_some() {
            "正在更新天气…".into()
        } else {
            "天气提醒依据当地预报".into()
        };
        label(p, at(18., 265.), &status, 12.5, SUB);
        let link = area(
            ui,
            "weather-source",
            Rect::from_center_size(at(341., 265.), vec2(164., 29.)),
            "",
        );
        centered(p, link.rect.center(), "天气数据  Open-Meteo ↗", 12., BLUE);
        if link.clicked() {
            ui.ctx()
                .open_url(OpenUrl::new_tab("https://open-meteo.com/"));
        }
    }
}
impl App {
    pub(crate) fn wellness_settings(&mut self, ui: &mut Ui, p: &Painter, r: Rect) {
        let mut settings = self.store.data.reminders.clone();
        self.desk.wellness.panel(ui, p, r, &mut settings);
        if settings != self.store.data.reminders {
            self.change(|s| s.reminders = settings);
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
    }
}
