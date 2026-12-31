//! Generate the same folded document at card and compact-list sizes without
//! reading the original file or requiring a thumbnail service.
use crate::{art::*, history::Item, motion::mix};
use egui::*;
use std::path::Path;

fn extension(name: &str) -> &str {
    Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && s.len() <= 5 && s.bytes().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("FILE")
}

pub(crate) fn color(name: &str) -> Color32 {
    match extension(name).to_ascii_uppercase().as_str() {
        "PDF" => rgb(0xe45653),
        "PPT" | "PPTX" | "KEY" | "ODP" => rgb(0xe98135),
        "XLS" | "XLSX" | "CSV" | "TSV" | "ODS" => rgb(0x21a272),
        "ZIP" | "7Z" | "RAR" | "GZ" | "TAR" | "XZ" | "DMG" => rgb(0xcb9025),
        "MP4" | "MOV" | "MKV" | "MP3" | "WAV" | "M4A" | "FLAC" => rgb(0xc35597),
        "JPG" | "JPEG" | "PNG" | "HEIC" | "GIF" | "SVG" | "WEBP" | "PSD" | "FIG" => rgb(0x9464d8),
        "RS" | "JS" | "TS" | "GO" | "PY" | "JSON" | "CSS" | "HTML" => rgb(0x278e9f),
        "DOC" | "DOCX" | "PAGES" | "ODT" | "RTF" => rgb(0x3876e8),
        _ => rgb(0x637fbb),
    }
}

pub(crate) const FOLDER: Color32 = rgb(0x398bed);

pub fn file_icon(p: &Painter, center: Pos2, height: f32, item: &Item) {
    document(
        p,
        Rotation {
            origin: center,
            angle: 0.,
        },
        center,
        height,
        &item.name,
        item.is_folder(),
    );
}

pub(crate) fn document(p: &Painter, rot: Rotation, c: Pos2, h: f32, name: &str, folder: bool) {
    if h < 1. {
        return;
    }
    if folder {
        let paper = |x, y, w, height, radius, fill| {
            let r = Rect::from_center_size(c + vec2(x, y) * h, vec2(w, height) * h);
            rot.paper(p, r, radius * h, fill, Stroke::NONE);
        };
        // Raised tab, two inset sheets and a lip matching the card's tilt.
        paper(0., 0.09, 1.04, 0.68, 0.10, FOLDER.gamma_multiply(0.15));
        paper(-0.29, -0.275, 0.44, 0.27, 0.08, rgb(0x3789e5));
        paper(0., 0.018, 1.02, 0.70, 0.09, rgb(0x3789e5));
        paper(0., -0.075, 0.88, 0.38, 0.036, rgb(0xbdeaff));
        paper(0., -0.006, 0.91, 0.40, 0.04, WHITE);
        paper(0., 0.134, 1.06, 0.54, 0.083, rgb(0x479cf3));
        paper(0., 0.10, 1.06, 0.50, 0.083, rgb(0x6abaff));
        paper(0., 0.086, 1.06, 0.44, 0.083, rgb(0x78c9ff));
        paper(0., 0.12, 0.27, 0.043, 0.022, white(204));
        return;
    }
    let hue = color(name);
    let at = |x: f32, y: f32| rot.at(c + vec2(x, y) * h);
    let sheet = vec![
        at(-0.36, -0.42),
        at(-0.34, -0.48),
        at(-0.29, -0.5),
        at(0.13, -0.5),
        at(0.37, -0.26),
        at(0.37, 0.42),
        at(0.35, 0.48),
        at(0.3, 0.5),
        at(-0.29, 0.5),
        at(-0.34, 0.48),
        at(-0.36, 0.42),
    ];
    let shade = sheet.iter().map(|v| *v + vec2(0., h * 0.035)).collect();
    p.add(Shape::convex_polygon(
        shade,
        hue.gamma_multiply(0.14),
        Stroke::NONE,
    ));
    p.add(Shape::convex_polygon(
        sheet,
        WHITE,
        Stroke::new((h * 0.016).max(0.8), mix(WHITE, hue, 0.48)),
    ));
    p.add(Shape::convex_polygon(
        vec![
            at(0.13, -0.5),
            at(0.37, -0.26),
            at(0.18, -0.26),
            at(0.13, -0.31),
        ],
        mix(WHITE, hue, 0.48),
        Stroke::NONE,
    ));
    for (y, right) in [(-0.25, 0.03), (-0.12, 0.21), (0.01, 0.12)] {
        p.line_segment(
            [at(-0.21, y), at(right, y)],
            Stroke::new((h * 0.04).max(1.), mix(WHITE, hue, 0.34)),
        );
    }
    let ribbon = Rect::from_center_size(c + vec2(-0.073, 0.245) * h, vec2(0.735, 0.285) * h);
    rot.paper(p, ribbon, h * 0.055, hue, Stroke::NONE);
    let ext = extension(name).to_ascii_uppercase();
    if h >= 29. {
        let face = bold(
            h * match ext.len() {
                5 => 0.151,
                4 => 0.183,
                _ => 0.214,
            },
        );
        let width = p.layout_no_wrap(ext.clone(), face.clone(), WHITE).size().x;
        rot.text(p, ribbon.center() - vec2(width / 2., 0.), &ext, face, WHITE);
    }
}

pub(super) fn hang(p: &Painter, rot: Rotation, r: Rect, item: &Item, lift: f32) {
    let hue = if item.is_folder() {
        FOLDER
    } else {
        color(&item.name)
    };
    let cap = rect(
        r.left() + 9.,
        r.top() + 9.,
        r.width() - 18.,
        r.height() - 113.,
    );
    rot.paper(p, cap, 6., mix(WHITE, hue, 0.105), Stroke::NONE);
    let h = (cap.height() * 0.68).clamp(38., 88.);
    let c = cap.center() + vec2(0., 3. - 2. * lift);
    document(
        p,
        rot,
        c,
        h * (1. + 0.035 * lift),
        &item.name,
        item.is_folder(),
    );
    let face = bold((r.width() / 16.8).clamp(13., 16.));
    // Share the title width so a single long basename cannot hide the rest.
    let title = if let Some(list) = &item.collection
        && list.origin.is_none()
        && list.entries.len() >= 2
    {
        let width = (r.width() - 32. - face.size) * 0.5;
        list.entries
            .iter()
            .take(2)
            .map(|m| {
                short(
                    p,
                    &m.name().replace(char::is_control, " "),
                    face.clone(),
                    width,
                )
            })
            .collect::<Vec<_>>()
            .join("、")
    } else {
        short(
            p,
            &item.name.replace(char::is_control, " "),
            face.clone(),
            r.width() - 32.,
        )
    };
    rot.text(
        p,
        pos2(r.left() + 16., cap.bottom() + 19.),
        &title,
        face,
        INK,
    );
    let folder = if let Some(list) = &item.collection {
        if list.origin.is_some() {
            format!("已筛选 · 保留 {} 项", list.entries.len())
        } else {
            format!("共 {} 个文件 · 转格式", list.entries.len())
        }
    } else {
        Path::new(&item.text)
            .parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .unwrap_or("本地文件")
            .replace(char::is_control, " ")
    };
    let line = pos2(r.left() + 16., cap.bottom() + 43.);
    icon(p, "folder-open", rot.at(line + vec2(7.5, 0.)), 15., DIM);
    rot.text(
        p,
        line + vec2(22., 0.),
        &short(p, &folder, font(13.), r.width() - 54.),
        font(13.),
        DIM,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_badges_use_safe_short_extensions() {
        assert_eq!(color("封面.pDf"), color("report.PDF"));
        assert_ne!(color("表格.xlsx"), color("report.pdf"));
        assert_eq!(extension("代码.tar.gz"), "gz");
        for name in [
            "LICENSE",
            ".env",
            "test.verylongextension",
            "a.脚本",
            "empty.",
        ] {
            assert_eq!(extension(name), "FILE");
        }
    }
}
