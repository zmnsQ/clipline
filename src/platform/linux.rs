//! Native X11 fallback for development and testing.
use super::desktop::Display;
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xfixes::{ConnectionExt as _, SelectionEventMask},
        xproto::{ConnectionExt as _, ImageFormat, ImageOrder},
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

pub struct Watch {
    connection: Option<RustConnection>,
    revision: u64,
}

impl Watch {
    pub fn new() -> Self {
        Self {
            connection: subscribe(),
            revision: 0,
        }
    }

    pub fn revision(&mut self) -> u64 {
        if let Some(connection) = &self.connection {
            // arboard flushes writes on a separate X11 connection. Wait for
            // queued XFixes notifications before baselining our own copy.
            let _ = connection.sync();
            while let Ok(Some(event)) = connection.poll_for_event() {
                if matches!(event, Event::XfixesSelectionNotify(_)) {
                    self.revision += 1;
                }
            }
        }
        self.revision
    }
}

fn subscribe() -> Option<RustConnection> {
    let (connection, index) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots[index].root;
    connection.xfixes_query_version(5, 0).ok()?.reply().ok()?;
    let clipboard = connection
        .intern_atom(false, b"CLIPBOARD")
        .ok()?
        .reply()
        .ok()?
        .atom;
    connection
        .xfixes_select_selection_input(root, clipboard, SelectionEventMask::SET_SELECTION_OWNER)
        .ok()?
        .check()
        .ok()?;
    Some(connection)
}

pub fn private_entry() -> bool {
    false
}

pub(super) fn read_screen(display: &Display) -> Result<image::RgbaImage, String> {
    let (conn, index) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let setup = conn.setup();
    let screen = &setup.roots[index];
    // RandR monitors are subrectangles of one virtual root. Reading the
    // entire root here would scale the other outputs into this overlay.
    let area = display.full;
    let (x, y) = (area.left().round() as i32, area.top().round() as i32);
    let (w, h) = (area.width().round() as u16, area.height().round() as u16);
    if screen.root != display.native_id
        || !area.is_positive()
        || x < 0
        || y < 0
        || x > i16::MAX.into()
        || y > i16::MAX.into()
        || x + i32::from(w) > i32::from(screen.width_in_pixels)
        || y + i32::from(h) > i32::from(screen.height_in_pixels)
    {
        return Err("显示器布局已变化，请重新截图".into());
    }
    let result = conn
        .get_image(
            ImageFormat::Z_PIXMAP,
            screen.root,
            x as i16,
            y as i16,
            w,
            h,
            !0,
        )
        .map_err(|e| e.to_string())
        .and_then(|cookie| cookie.reply().map_err(|e| e.to_string()));
    let mut pixels = result?.data;
    if pixels.len() != w as usize * h as usize * 4
        || setup.image_byte_order != ImageOrder::LSB_FIRST
    {
        return Err("不支持当前 X11 屏幕格式".into());
    }
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    image::RgbaImage::from_raw(w.into(), h.into(), pixels).ok_or_else(|| "截图失败".into())
}
