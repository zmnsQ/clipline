use super::Sample;
use x11rb::{connection::Connection, protocol::xproto::*, rust_connection::RustConnection};

struct X11 {
    conn: RustConnection,
    root: Window,
    selection: Atom,
}
impl X11 {
    fn connect() -> Option<Self> {
        let (conn, index) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[index].root;
        let selection = conn
            .intern_atom(false, b"XdndSelection")
            .ok()?
            .reply()
            .ok()?
            .atom;
        Some(Self {
            conn,
            root,
            selection,
        })
    }
}
pub(super) struct Sensor(Option<X11>);
impl Default for Sensor {
    fn default() -> Self {
        Self(X11::connect())
    }
}
impl Sensor {
    pub(super) fn sample(&mut self) -> Option<Sample> {
        let x = self.0.as_ref()?;
        let p = x.conn.query_pointer(x.root).ok()?.reply().ok()?;
        let down = p.mask.contains(KeyButMask::BUTTON1);
        let drag = down
            && x.conn
                .get_selection_owner(x.selection)
                .ok()?
                .reply()
                .ok()?
                .owner
                != x11rb::NONE;
        p.same_screen.then(|| Sample {
            pos: egui::pos2(p.root_x.into(), p.root_y.into()),
            down,
            drag,
        })
    }
}
