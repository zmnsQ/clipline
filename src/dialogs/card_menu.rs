//! Shared by the paper, the list and the desktop. The menu lives inside
//! the same attached surface as the subsequent editor or confirmation.
use super::*;

pub(super) const PADDING: f32 = 8.;
const ROW: f32 = 38.;
const GAP: f32 = 9.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Copy,
    CopyGroup,
    Locate,
    Expand,
    Star,
    Edit,
    Mark,
    Pin,
    OpenLink,
    CopyPath,
    Folder,
    Detail,
    Delete,
}

fn choices(kind: Kind) -> &'static [Choice] {
    use Choice::*;
    match kind {
        Kind::Image | Kind::Shot => &[Copy, Star, Mark, Pin, Detail, Delete],
        Kind::Link => &[Copy, Star, Edit, Pin, OpenLink, Detail, Delete],
        Kind::File => &[Copy, Star, CopyPath, Folder, Detail, Delete],
        Kind::Sticky => &[Copy, Star, Pin, Detail, Delete],
        Kind::Text => &[Copy, Star, Edit, Detail, Delete],
    }
}

pub(super) fn size(kind: Kind) -> Vec2 {
    vec2(190., choices(kind).len() as f32 * ROW + GAP + 2. * PADDING)
}

impl Choice {
    fn appearance(
        self,
        kind: Kind,
        starred: bool,
        folder: bool,
    ) -> (&'static str, &'static str, Color32) {
        match self {
            Self::CopyGroup => ("copy", "复制清单项", BLUE),
            Self::Locate => ("folder-open", "定位首项", rgb(0x159779)),
            Self::Expand => ("eye", "展开清单", rgb(0x4278aa)),
            Self::Copy => (
                "copy",
                match kind {
                    Kind::Shot | Kind::Image => "复制图片",
                    Kind::File if folder => "复制文件夹",
                    Kind::File => "复制文件",
                    Kind::Link => "复制链接",
                    Kind::Sticky => "复制内容",
                    Kind::Text => "复制文本",
                },
                BLUE,
            ),
            Self::Star if starred => ("star-filled", "取消收藏", rgb(0xe99b0f)),
            Self::Star => ("star", "收藏", rgb(0xe99b0f)),
            Self::Edit => ("square-pen", "编辑", rgb(0x7251cc)),
            Self::Mark => ("pen-line", "标注", rgb(0x7251cc)),
            Self::Pin if kind == Kind::Link => ("globe", "预览网页", BLUE),
            Self::Pin if kind == Kind::Sticky => ("move-up-right", "移到桌面", rgb(0x159779)),
            Self::Pin => ("pin", "置顶参考图", rgb(0x159779)),
            Self::OpenLink => ("external-link", "在浏览器中打开", rgb(0x159779)),
            Self::CopyPath => ("link", "复制路径", rgb(0x7251cc)),
            Self::Folder if folder => ("folder-open", "打开文件夹", rgb(0x159779)),
            Self::Folder => ("folder-open", "打开所在文件夹", rgb(0x159779)),
            Self::Detail => ("eye", "查看详情", rgb(0x4278aa)),
            Self::Delete if kind == Kind::File => ("trash-2", "移除记录", RED),
            Self::Delete => ("trash-2", "删除", RED),
        }
    }

    fn row(self, ui: &Ui, r: Rect, kind: Kind, starred: bool, folder: bool) -> bool {
        let (glyph, name, tint) = self.appearance(kind, starred, folder);
        let response = area(ui, glyph, r, "");
        let hot = hover(
            ui.ctx(),
            response.id.with("over"),
            response.hovered() || response.has_focus(),
        );
        let press = fade(
            ui.ctx(),
            response.id.with("press"),
            response.is_pointer_button_down_on(),
            0.075,
        );
        let p = ui.painter();
        let point = r.left_center() + vec2(22., 0.);
        let ink = if self == Self::Delete { RED } else { INK };
        if hot > 0. {
            p.rect_filled(
                r.shrink2(vec2(press, 1. + press)),
                11,
                tint.gamma_multiply((0.09 + press * 0.06) * hot),
            );
        }
        let badge = Rect::from_center_size(point, Vec2::splat(26. + hot - 2. * press));
        p.rect_filled(badge, 9, mix(WHITE, tint, 0.118 + 0.06 * hot));
        icon(p, glyph, point, 16.5 + hot - press, tint);
        label(p, point + vec2(22. + hot, 0.), name, 14.5, ink);
        if matches!(self, Self::Detail | Self::Mark | Self::Edit) {
            icon(
                p,
                "chevron-right",
                r.right_center() - vec2(16. - 2. * hot, 0.),
                15.,
                mix(DIM, tint, hot),
            );
        }
        response.clicked()
    }
}

fn clicked(
    ui: &Ui,
    r: Rect,
    kind: Kind,
    starred: bool,
    folder: bool,
    group: bool,
) -> Option<Choice> {
    let mut selected = None;
    let mut y = r.top();
    for &choice in choices(kind) {
        if choice == Choice::Delete {
            ui.painter().hline(
                r.shrink(9.).x_range(),
                y + GAP * 0.5,
                Stroke::new(1_f32, EDGE),
            );
            y += GAP;
        }
        let row = rect(r.left(), y, r.width(), ROW);
        y += ROW;
        let choice = match choice {
            Choice::Copy if group => Choice::CopyGroup,
            Choice::Folder if group => Choice::Locate,
            Choice::Detail if folder => Choice::Expand,
            _ => choice,
        };
        if choice.row(ui, row, kind, starred, folder) {
            selected = Some(choice);
        }
    }
    selected
}

impl App {
    pub(super) fn card_menu(&mut self, ui: &Ui, r: Rect, id: u64) -> bool {
        let Some(item) = self.store.data.find(id) else {
            return true;
        };
        let Some(choice) = clicked(
            ui,
            r,
            item.kind,
            item.star,
            item.is_folder(),
            item.collection.is_some(),
        ) else {
            return false;
        };
        match choice {
            Choice::Copy | Choice::CopyGroup => self.operate(Operation::Copy(id, None)),
            Choice::Star => self.operate(Operation::Star(id, None)),
            Choice::Edit => self.write(Some(id)),
            Choice::Mark => self.operate(Operation::Mark(id, None)),
            Choice::Pin => self.operate(Operation::Pin(id)),
            Choice::CopyPath => self.copy_paths(id),
            Choice::OpenLink => {
                if Kind::of(&item.text) != Kind::Link
                    || open::that_detached(item.text.trim()).is_err()
                {
                    self.error("无法打开链接");
                }
            }
            Choice::Folder | Choice::Locate => self.reveal_item(id),
            Choice::Detail | Choice::Expand => self.operate(Operation::Detail(id)),
            Choice::Delete => self.operate(Operation::Delete(id)),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_its_own_actions_and_delete_is_always_last() {
        use Choice::*;
        for kind in [
            Kind::Text,
            Kind::File,
            Kind::Link,
            Kind::Image,
            Kind::Shot,
            Kind::Sticky,
        ] {
            let rows = choices(kind);
            assert!(rows.starts_with(&[Copy, Star]));
            assert!(rows.ends_with(&[Detail, Delete]));
            assert_eq!(rows.contains(&Mark), kind.image());
            assert_eq!(
                rows.contains(&Pin),
                kind.image() || matches!(kind, Kind::Sticky | Kind::Link)
            );
            assert_eq!(
                rows.contains(&Edit),
                matches!(kind, Kind::Text | Kind::Link)
            );
            assert_eq!(rows.contains(&OpenLink), kind == Kind::Link);
            assert_eq!(rows.contains(&Folder), kind == Kind::File);
            for starred in [true, false] {
                let mut icons = std::collections::HashSet::new();
                for choice in rows {
                    let (icon, _, _) = choice.appearance(kind, starred, false);
                    assert!(icons.insert(icon));
                    assert!(
                        include_str!("../../assets/icons.txt")
                            .lines()
                            .any(|line| line == icon)
                    );
                }
            }
        }
    }

    #[test]
    fn compact_menu_clicks_match_painted_rows_at_both_screen_edges() {
        for scale in [0.7, 0.85, 1.] {
            for (kind, x, y) in [(Kind::Text, 4., 31.), (Kind::Shot, 676., 392.)] {
                let ctx = Context::default();
                let screen = rect(0., 0., 870., 580.);
                let panel = Placement::for_dialog(
                    screen,
                    rect(x, y, 188., 181.),
                    &Dialog::CardMenu(1),
                    kind,
                    scale,
                );
                let mut action = None;
                let mut draw = |events| {
                    let _ = ctx.run(
                        RawInput {
                            screen_rect: Some(screen),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            panel.show(ctx, Id::new("menu-test"), 1., false, false, |ui, size| {
                                let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                                action = clicked(ui, r, kind, false, false, false);
                                action.is_some()
                            });
                        },
                    );
                    action.take()
                };
                draw(vec![]);
                for (i, choice) in choices(kind).iter().enumerate() {
                    let row_y = PADDING
                        + ROW * (i as f32 + 0.5)
                        + if *choice == Choice::Delete { GAP } else { 0. };
                    let at = (panel.bounds.center_top() + vec2(0., row_y)) * scale;
                    assert!(screen.contains(at));
                    let events = [true, false].map(|pressed| Event::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    });
                    assert!(
                        draw(events.to_vec()) == Some(*choice),
                        "{scale} {kind:?} row {i}"
                    );
                }
            }
        }
    }
}
