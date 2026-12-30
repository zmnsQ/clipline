//! Native X11 fallback for development and testing.
use super::selection::Snapshot;
use raw_window_handle::RawWindowHandle;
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

pub fn snapshot(handle: RawWindowHandle) -> Result<Snapshot, String> {
    let window = match handle {
        RawWindowHandle::Xlib(handle) => handle.window as u32,
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return Err("请在 X11 会话中使用截图".into()),
    };
    let (conn, index) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let setup = conn.setup();
    let screen = &setup.roots[index];
    let (w, h) = (screen.width_in_pixels, screen.height_in_pixels);
    conn.unmap_window(window)
        .map_err(|e| e.to_string())?
        .check()
        .map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_millis(120));
    let result = conn
        .get_image(ImageFormat::Z_PIXMAP, screen.root, 0, 0, w, h, !0)
        .map_err(|e| e.to_string())
        .and_then(|cookie| cookie.reply().map_err(|e| e.to_string()));
    conn.map_window(window)
        .map_err(|e| e.to_string())?
        .check()
        .map_err(|e| e.to_string())?;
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
    Ok(Snapshot {
        position: egui::Pos2::ZERO,
        size: egui::vec2(w as f32, h as f32),
        image: image::RgbaImage::from_raw(w.into(), h.into(), pixels).ok_or("截图失败")?,
    })
}
