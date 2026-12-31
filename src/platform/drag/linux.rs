//! Xdnd file source for the X11 build. winit keeps its implicit button grab:
//! querying the root pointer also works during a grab and lets winit receive
//! the matching release. Only XdndSelection is owned, never CLIPBOARD.
use raw_window_handle::RawWindowHandle;
use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    CURRENT_TIME, NONE,
    connection::Connection,
    protocol::{
        Event,
        shape::{ConnectionExt as _, SK, SO},
        xproto::*,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

x11rb::atom_manager! {
    Atoms: Cookie {
        XdndAware, XdndEnter, XdndLeave, XdndPosition, XdndStatus, XdndDrop,
        XdndFinished, XdndActionCopy, XdndActionList, XdndSelection, TARGETS,
        uri: b"text/uri-list",
        pid: b"_NET_WM_PID",
    }
}

type XResult<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Default)]
pub struct Source {
    pointer: Option<(RustConnection, usize)>,
}

impl Source {
    pub fn prepare(&mut self, _: RawWindowHandle) {
        if self.pointer.is_none() {
            self.pointer = x11rb::connect(None).ok();
        }
    }

    pub fn pressed(&self) -> bool {
        self.pointer.as_ref().is_some_and(|(conn, index)| {
            let root = conn.setup().roots[*index].root;
            conn.query_pointer(root)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|p| p.mask.contains(KeyButMask::BUTTON1))
        })
    }

    pub fn start(
        &mut self,
        handle: RawWindowHandle,
        _secondary: bool,
        path: &Path,
        done: super::Finish,
    ) -> Result<(), String> {
        let owner = match handle {
            RawWindowHandle::Xlib(h) => h.window as Window,
            RawWindowHandle::Xcb(h) => h.window.get(),
            _ => return Err("需要 X11 窗口才能拖出文件".into()),
        };
        let url = if path.is_dir() {
            url::Url::from_directory_path(path)
        } else {
            url::Url::from_file_path(path)
        }
        .map_err(|_| "无法识别文件路径")?;
        let uri = format!("{url}\r\n");
        thread::Builder::new()
            .name("clipline-xdnd".into())
            .spawn(move || {
                let success = Drag::new(owner)
                    .and_then(|drag| drag.run(uri.as_bytes()))
                    .unwrap_or(false);
                done.finish(success);
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

struct Drag {
    conn: RustConnection,
    root: Window,
    owner: Window,
    source: Window,
    atoms: Atoms,
    escape: Option<usize>,
}

impl Drag {
    fn new(owner: Window) -> XResult<Self> {
        let (conn, index) = x11rb::connect(None)?;
        let screen = &conn.setup().roots[index];
        let root = screen.root;
        let source = conn.generate_id()?;
        let atoms = Atoms::new(&conn)?.reply()?;
        conn.create_window(
            screen.root_depth,
            source,
            root,
            -64,
            -64,
            27,
            34,
            2,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &CreateWindowAux::new()
                .override_redirect(1)
                .background_pixel(screen.white_pixel)
                .border_pixel(0x3976d9)
                .event_mask(EventMask::PROPERTY_CHANGE | EventMask::EXPOSURE),
        )?;
        // Keep the little document preview invisible to hit testing.
        conn.shape_rectangles(
            SO::SET,
            SK::INPUT,
            ClipOrdering::UNSORTED,
            source,
            0,
            0,
            &[],
        )?;
        conn.map_window(source)?;
        conn.set_selection_owner(source, atoms.XdndSelection, CURRENT_TIME)?;
        conn.change_property32(
            PropMode::REPLACE,
            source,
            atoms.XdndActionList,
            AtomEnum::ATOM,
            &[atoms.XdndActionCopy],
        )?;
        let first = conn.setup().min_keycode;
        let keys = conn
            .get_keyboard_mapping(first, conn.setup().max_keycode - first + 1)?
            .reply()?;
        let escape = keys
            .keysyms
            .chunks(keys.keysyms_per_keycode as usize)
            .position(|row| row.contains(&0xff1b))
            .map(|n| n + first as usize);
        Ok(Self {
            conn,
            root,
            owner,
            source,
            atoms,
            escape,
        })
    }

    fn draw(&self) -> XResult<()> {
        let gc = self.conn.generate_id()?;
        self.conn
            .create_gc(gc, self.source, &CreateGCAux::new().foreground(0x3976d9))?;
        let rects = [
            (4, 6, 18, 2),
            (4, 11, 14, 2),
            (4, 16, 18, 2),
            (16, 21, 3, 10),
            (13, 24, 9, 3),
        ]
        .map(|(x, y, width, height)| Rectangle {
            x,
            y,
            width,
            height,
        });
        self.conn.poly_fill_rectangle(self.source, gc, &rects)?;
        self.conn.free_gc(gc)?;
        Ok(())
    }

    // Xdnd uses its own source window. Exclude both winit viewports as
    // destinations regardless of which one initiated the gesture.
    fn ours(&self, window: Window) -> bool {
        window == self.owner
            || window == self.source
            || self
                .conn
                .get_property(false, window, self.atoms.pid, AtomEnum::CARDINAL, 0, 1)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .and_then(|reply| reply.value32()?.next())
                == Some(std::process::id())
    }

    // A reparenting window manager may put one or more frame windows
    // between the root and the actual Xdnd-aware client.
    fn target(&self, mut child: Window) -> Option<(Window, u32)> {
        for _ in 0..32 {
            if child == NONE || child == self.owner || child == self.source {
                break;
            }
            let property = self
                .conn
                .get_property(false, child, self.atoms.XdndAware, AtomEnum::ATOM, 0, 1)
                .ok()?
                .reply()
                .ok()?;
            if let Some(version) = property.value32().and_then(|mut v| v.next()) {
                return (version >= 3 && !self.ours(child)).then_some((child, version.min(5)));
            }
            child = self.conn.query_pointer(child).ok()?.reply().ok()?.child;
        }
        None
    }

    fn send(&self, target: Window, kind: Atom, fields: [u32; 4]) -> XResult<()> {
        let [a, b, c, d] = fields;
        let message = ClientMessageEvent::new(32, target, kind, [self.source, a, b, c, d]);
        self.conn
            .send_event(false, target, EventMask::NO_EVENT, message)?;
        self.conn.flush()?;
        Ok(())
    }

    fn selection(&self, req: SelectionRequestEvent, uri: &[u8]) -> XResult<bool> {
        let a = &self.atoms;
        let mut property = if req.property == NONE {
            req.target
        } else {
            req.property
        };
        let to = req.requestor;
        if req.selection != a.XdndSelection || self.ours(to) {
            property = NONE;
        } else if req.target == a.uri {
            self.conn
                .change_property8(PropMode::REPLACE, to, property, a.uri, uri)?;
        } else if req.target == a.TARGETS {
            self.conn.change_property32(
                PropMode::REPLACE,
                to,
                property,
                AtomEnum::ATOM,
                &[a.TARGETS, a.uri],
            )?;
        } else {
            property = NONE;
        }
        let event = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: req.time,
            requestor: to,
            selection: req.selection,
            target: req.target,
            property,
        };
        self.conn
            .send_event(false, to, EventMask::NO_EVENT, event)?;
        self.conn.flush()?;
        Ok(property != NONE && req.target == a.uri)
    }

    fn run(&self, uri: &[u8]) -> XResult<bool> {
        let c = &self.conn;
        let a = &self.atoms;
        let start = Instant::now();
        let mut timestamp = CURRENT_TIME;
        let mut target = NONE;
        let mut version = 0;
        let mut pointer = None;
        let mut sent = None;
        let mut accepted = None;
        let mut served = false;
        let mut released = None;
        let mut dropped = false;
        loop {
            for _ in 0..64 {
                let Some(event) = c.poll_for_event()? else {
                    break;
                };
                match event {
                    Event::PropertyNotify(e) if e.atom == a.XdndActionList => timestamp = e.time,
                    Event::Expose(_) => self.draw()?,
                    Event::SelectionClear(_) => return Ok(false),
                    Event::SelectionRequest(req) if target != NONE => {
                        served |= self.selection(req, uri)?
                    }
                    Event::ClientMessage(e) if e.window == self.source && e.format == 32 => {
                        let data = e.data.as_data32();
                        if data[0] != target || target == NONE {
                            continue;
                        }
                        if e.type_ == a.XdndStatus && !dropped {
                            accepted = Some(data[1] & 1 != 0 && data[4] == a.XdndActionCopy);
                        } else if e.type_ == a.XdndFinished && dropped {
                            return Ok(served
                                && (version < 5
                                    || data[1] & 1 != 0 && data[2] == a.XdndActionCopy));
                        }
                    }
                    _ => {}
                }
            }
            let now = Instant::now();
            let time = timestamp.wrapping_add(start.elapsed().as_millis() as u32);
            if let Some(when) = released {
                if now.duration_since(when) > Duration::from_secs(if dropped { 5 } else { 1 }) {
                    break;
                }
            } else {
                if start.elapsed() > Duration::from_secs(60) {
                    break;
                }
                if let Some(key) = self.escape
                    && c.query_keymap()?.reply()?.keys[key / 8] & (1 << (key % 8)) != 0
                {
                    break;
                }
                let p = c.query_pointer(self.root)?.reply()?;
                if !p.same_screen {
                    break;
                }
                let (next, v) = self.target(p.child).unwrap_or((NONE, 0));
                if next != target {
                    if target != NONE {
                        self.send(target, a.XdndLeave, [0; 4])?;
                    }
                    target = next;
                    version = v;
                    served = false;
                    sent = None;
                    accepted = None;
                    if target != NONE {
                        self.send(target, a.XdndEnter, [version << 24, a.uri, 0, 0])?;
                    }
                }
                let xy = (p.root_x as u16 as u32) << 16 | p.root_y as u16 as u32;
                if !p.mask.contains(KeyButMask::BUTTON1) {
                    released = Some(now);
                    c.unmap_window(self.source)?;
                    c.flush()?;
                    if target == NONE {
                        break;
                    }
                } else if pointer != Some(xy) {
                    c.configure_window(
                        self.source,
                        &ConfigureWindowAux::new()
                            .x(i32::from(p.root_x) + 12)
                            .y(i32::from(p.root_y) + 16),
                    )?;
                }
                pointer = Some(xy);
            }
            // XdndStatus has no serial number. Keep one outstanding position,
            // coalescing all motion (including release) until it is acknowledged.
            if target != NONE
                && pointer != sent
                && (sent.is_none() || accepted.is_some())
                && let Some(xy) = pointer
            {
                sent = pointer;
                accepted = None;
                self.send(target, a.XdndPosition, [0, xy, time, a.XdndActionCopy])?;
            }
            if released.is_some()
                && !dropped
                && let Some(ok) = accepted
            {
                if !ok {
                    break;
                }
                self.send(target, a.XdndDrop, [0, time, 0, 0])?;
                dropped = true;
            }
            c.flush()?;
            thread::sleep(Duration::from_millis(10));
        }
        if target != NONE && !dropped {
            self.send(target, a.XdndLeave, [0; 4])?;
        }
        Ok(false)
    }
}
