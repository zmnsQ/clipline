//! Reuse the desktop connection and EWMH work-area query, including the
//! current virtual desktop. A RandR monitor need not have a physical output.
use super::super::displays::Display;
use egui::{Pos2, Rect, pos2, vec2};
use x11rb::{
    connection::Connection,
    protocol::{
        randr::{ConnectionExt as _, MonitorInfo},
        xproto::{AtomEnum, ConnectionExt as _},
    },
    rust_connection::RustConnection,
};

fn global_scale(conn: &RustConnection, root: u32) -> Option<f32> {
    if let Ok(value) = std::env::var("WINIT_X11_SCALE_FACTOR")
        && !value.is_empty()
    {
        // "randr" explicitly requests density-based per-monitor scaling.
        return value.parse().ok();
    }
    let reply = conn
        .get_property(
            false,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            0,
            65536,
        )
        .ok()?
        .reply()
        .ok()?;
    let resources = String::from_utf8_lossy(&reply.value);
    resources.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim() != "Xft.dpi" {
            return None;
        }
        Some(value.trim().parse::<f32>().ok()? / 96.)
    })
}

fn density(m: &MonitorInfo) -> f32 {
    // winit's X11 backend rounds the geometric mean DPI to 1/12 steps.
    let mm = m.width_in_millimeters as f64 * m.height_in_millimeters as f64;
    if mm == 0. {
        return 1.;
    }
    let px = m.width as f64 * m.height as f64;
    let scale = ((px / mm).sqrt() * (12. * 25.4 / 96.)).round() / 12.;
    if (1. ..=20.).contains(&scale) {
        scale as f32
    } else {
        1.
    }
}

pub(crate) fn enumerate() -> Vec<Display> {
    super::DISPLAY.with(|display| {
        let Some(d) = display else { return Vec::new() };
        let conn = &d.conn;
        let work = d.usable();
        let global = global_scale(conn, d.root);
        let monitors = conn
            .randr_get_monitors(d.root, true)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.monitors)
            .unwrap_or_default();
        if monitors.is_empty() {
            // RandR < 1.5: a root window still permits single-screen use.
            let Some(root) = conn.setup().roots.iter().find(|r| r.root == d.root) else {
                return Vec::new();
            };
            let full = Rect::from_min_size(
                Pos2::ZERO,
                vec2(root.width_in_pixels.into(), root.height_in_pixels.into()),
            );
            return vec![Display {
                id: "x11:root".into(),
                native_id: d.root,
                name: "主显示器".into(),
                full,
                work: work.unwrap_or(full),
                scale: global.unwrap_or(1.),
                primary: true,
            }];
        }
        monitors
            .into_iter()
            .map(|m| {
                let name = conn
                    .get_atom_name(m.name)
                    .ok()
                    .and_then(|cookie| cookie.reply().ok())
                    .map(|reply| String::from_utf8_lossy(&reply.name).into_owned())
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| format!("Monitor {}", m.name));
                let full = Rect::from_min_size(
                    pos2(m.x.into(), m.y.into()),
                    vec2(m.width.into(), m.height.into()),
                );
                Display {
                    id: format!("x11:{name}"),
                    native_id: d.root,
                    name,
                    full,
                    work: work.unwrap_or(full),
                    scale: global.unwrap_or_else(|| density(&m)),
                    primary: m.primary,
                }
            })
            .collect()
    })
}
