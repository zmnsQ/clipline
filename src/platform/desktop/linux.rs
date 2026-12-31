use super::*;
use egui::{pos2, vec2};
use x11rb::{
    connection::Connection,
    protocol::{
        randr::ConnectionExt as _,
        shape::{ConnectionExt as _, SK, SO},
        xproto::{AtomEnum, ClipOrdering, ConnectionExt as _, Rectangle, Window},
    },
    rust_connection::RustConnection,
};

#[path = "displays/linux.rs"]
mod monitors;
pub(super) use monitors::enumerate;

struct Display {
    conn: RustConnection,
    root: Window,
    composited: bool,
}

impl Display {
    fn connect() -> Option<Self> {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[screen].root;
        let owner = format!("_NET_WM_CM_S{screen}");
        let atom = conn
            .intern_atom(false, owner.as_bytes())
            .ok()?
            .reply()
            .ok()?
            .atom;
        let composited = conn.get_selection_owner(atom).ok()?.reply().ok()?.owner != x11rb::NONE;
        Some(Self {
            conn,
            root,
            composited,
        })
    }

    fn property(&self, name: &[u8], offset: u32, length: u32) -> Option<Vec<u32>> {
        let atom = self.conn.intern_atom(true, name).ok()?.reply().ok()?.atom;
        if atom == x11rb::NONE {
            return None;
        }
        let reply = self
            .conn
            .get_property(false, self.root, atom, AtomEnum::CARDINAL, offset, length)
            .ok()?
            .reply()
            .ok()?;
        Some(reply.value32()?.collect())
    }

    fn work_for(&self, frame: Rect) -> Option<Rect> {
        let (conn, root) = (&self.conn, self.root);
        let usable = self.usable();
        let monitor = conn
            .randr_get_monitors(root, true)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .into_iter()
            .flat_map(|reply| reply.monitors)
            .map(|m| {
                Rect::from_min_size(
                    pos2(m.x.into(), m.y.into()),
                    vec2(m.width.into(), m.height.into()),
                )
            })
            .max_by_key(|r| {
                let overlap = r.intersect(frame).size().max(egui::Vec2::ZERO);
                (overlap.x * overlap.y) as u64
            })
            .or(usable)?;
        Some(
            usable
                .map(|r| r.intersect(monitor))
                .filter(Rect::is_positive)
                .unwrap_or(monitor),
        )
    }

    fn usable(&self) -> Option<Rect> {
        let desk = self
            .property(b"_NET_CURRENT_DESKTOP", 0, 1)
            .and_then(|v| v.first().copied())
            .unwrap_or(0);
        let [x, y, w, h]: [u32; 4] = self
            .property(b"_NET_WORKAREA", desk.checked_mul(4)?, 4)?
            .try_into()
            .ok()?;
        Some(Rect::from_min_size(
            pos2(x as i32 as f32, y as i32 as f32),
            vec2(w as f32, h as f32),
        ))
    }
}

thread_local! {
    static DISPLAY: Option<Display> = Display::connect();
}

pub(super) fn clips_drawing() -> bool {
    DISPLAY.with(|d| d.as_ref().is_some_and(|display| !display.composited))
}

fn window(handle: RawWindowHandle) -> Option<Window> {
    match handle {
        RawWindowHandle::Xlib(h) => Some(h.window as u32),
        RawWindowHandle::Xcb(h) => Some(h.window.get()),
        _ => None,
    }
}

pub fn work_area(handle: RawWindowHandle) -> Option<Rect> {
    let window = window(handle)?;
    DISPLAY.with(|display| {
        let display = display.as_ref()?;
        let (conn, root) = (&display.conn, display.root);
        let size = conn.get_geometry(window).ok()?.reply().ok()?;
        let origin = conn
            .translate_coordinates(window, root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        let frame = Rect::from_min_size(
            pos2(origin.dst_x.into(), origin.dst_y.into()),
            vec2(size.width.into(), size.height.into()),
        );
        display.work_for(frame)
    })
}

pub(super) fn reference_work(cursor: Pos2) -> Option<Rect> {
    use std::{
        cell::Cell,
        time::{Duration, Instant},
    };
    // A fresh query on every pointer move would make several X11 round
    // trips. Refresh on display changes or after a short cache interval.
    thread_local! {
        static RECENT: Cell<Option<(Instant, Rect)>> = const { Cell::new(None) };
    }
    let cursor = cursor.round();
    if let Some((stamp, area)) = RECENT.get()
        && stamp.elapsed() < Duration::from_secs(1)
        && area.contains(cursor)
        && cursor.x < area.right()
        && cursor.y < area.bottom()
    {
        return Some(area);
    }
    let area = DISPLAY.with(|d| {
        d.as_ref()?
            .work_for(Rect::from_min_size(cursor, vec2(1., 1.)))
    })?;
    RECENT.set(Some((Instant::now(), area)));
    Some(area)
}

pub(super) fn drag_pointer() -> Option<(Pos2, bool)> {
    DISPLAY.with(|display| {
        let d = display.as_ref()?;
        let p = d.conn.query_pointer(d.root).ok()?.reply().ok()?;
        p.same_screen.then_some((
            pos2(p.root_x.into(), p.root_y.into()),
            p.mask
                .contains(x11rb::protocol::xproto::KeyButMask::BUTTON1),
        ))
    })
}

pub fn pointer(handle: RawWindowHandle) -> Option<Pos2> {
    DISPLAY.with(|display| {
        let p = display
            .as_ref()?
            .conn
            .query_pointer(window(handle)?)
            .ok()?
            .reply()
            .ok()?;
        p.same_screen
            .then_some(pos2(p.win_x.into(), p.win_y.into()))
    })
}

#[derive(Default)]
pub struct Region {
    applied: Option<Vec<[i32; 4]>>,
}

impl Region {
    fn apply(handle: RawWindowHandle, rectangles: Option<&[Rectangle]>) -> Option<()> {
        DISPLAY.with(|display| {
            let display = display.as_ref()?;
            let win = window(handle)?;
            // Without compositing, also clip the drawing surface. Otherwise
            // fully transparent pixels can appear as a solid black background.
            for kind in [SK::INPUT, SK::BOUNDING] {
                if kind == SK::BOUNDING && display.composited {
                    continue;
                }
                if let Some(rects) = rectangles {
                    display
                        .conn
                        .shape_rectangles(SO::SET, kind, ClipOrdering::UNSORTED, win, 0, 0, rects)
                        .ok()?;
                } else {
                    display
                        .conn
                        .shape_mask(SO::SET, kind, win, 0, 0, x11rb::NONE)
                        .ok()?;
                }
            }
            display.conn.flush().ok()
        })
    }

    pub fn update(&mut self, handle: RawWindowHandle, factor: f32, rects: &[Rect]) -> bool {
        let next: Vec<_> = pixels(rects, factor).collect();
        if self.applied.as_ref() == Some(&next) {
            return true;
        }
        let rectangles: Vec<_> = next
            .iter()
            .map(|&[l, t, r, b]| Rectangle {
                x: l as i16,
                y: t as i16,
                width: (r - l) as u16,
                height: (b - t) as u16,
            })
            .collect();
        if Self::apply(handle, Some(&rectangles)).is_none() {
            return false;
        }
        self.applied = Some(next);
        true
    }

    pub fn reset(&mut self, handle: RawWindowHandle) {
        if self.applied.is_some() && Self::apply(handle, None).is_some() {
            self.applied = None;
        }
    }
}

pub(super) fn owned_window(expected: &str) -> Option<RawWindowHandle> {
    DISPLAY.with(|display| {
        let d = display.as_ref()?;
        let server = &d.conn;
        let atom = |name: &[u8]| Some(server.intern_atom(false, name).ok()?.reply().ok()?.atom);
        let title = atom(b"_NET_WM_NAME")?;
        let pid = atom(b"_NET_WM_PID")?;
        let ours = |win: Window| -> Option<bool> {
            let name = server
                .get_property(false, win, title, AtomEnum::ANY, 0, 128)
                .ok()?
                .reply()
                .ok()?;
            if name.value != expected.as_bytes() {
                return Some(false);
            }
            let process = server
                .get_property(false, win, pid, AtomEnum::CARDINAL, 0, 1)
                .ok()?
                .reply()
                .ok()?;
            Some(process.value32()?.next()? == std::process::id())
        };
        // Include direct children when running without a window manager.
        let clients = server
            .get_property(
                false,
                d.root,
                atom(b"_NET_CLIENT_LIST")?,
                AtomEnum::WINDOW,
                0,
                4096,
            )
            .ok()?
            .reply()
            .ok()?;
        let top = server.query_tree(d.root).ok()?.reply().ok()?;
        let win = clients
            .value32()
            .into_iter()
            .flatten()
            .chain(top.children.into_iter().rev())
            .find(|&w| ours(w) == Some(true))?;
        Some(raw_window_handle::XlibWindowHandle::new(win.into()).into())
    })
}
