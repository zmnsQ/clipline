//! Only a native X11 session can grab the whole keyboard. A successful
//! Xwayland grab would leave Wayland windows unprotected.
use super::{Session, TICK};
use x11rb::{
    CURRENT_TIME,
    connection::Connection,
    protocol::{
        Event,
        xproto::{ConnectionExt as _, GrabMode, GrabStatus, KeyButMask},
    },
};

pub(super) fn run(session: &Session) -> Result<(), String> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s.eq_ignore_ascii_case("wayland"))
    {
        return Err("Wayland 不支持全局清洁模式".into());
    }
    let (conn, screen) = x11rb::connect(None).map_err(|_| "无法连接 X11")?;
    let setup = conn.setup();
    let first = setup.min_keycode;
    let count = setup.max_keycode - first + 1;
    let mapping = conn
        .get_keyboard_mapping(first, count)
        .map_err(|_| "无法读取键盘布局")?
        .reply()
        .map_err(|_| "无法读取键盘布局")?;
    let per_key = usize::from(mapping.keysyms_per_keycode).max(1);
    let k = mapping
        .keysyms
        .chunks(per_key)
        .position(|syms| syms.contains(&u32::from(b'k')) || syms.contains(&u32::from(b'K')))
        .ok_or("当前键盘布局无法使用 Ctrl + Alt + K")? as u8
        + first;
    if !session.running() {
        return Ok(());
    }
    let reply = conn
        .grab_keyboard(
            false,
            setup.roots[screen].root,
            CURRENT_TIME,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
        )
        .map_err(|_| "无法进入清洁模式")?
        .reply()
        .map_err(|_| "无法进入清洁模式")?;
    if reply.status != GrabStatus::SUCCESS {
        return Err("键盘正由其他应用使用，请稍后再试".into());
    }
    if session.activate() {
        while session.running() {
            match conn.poll_for_event() {
                Ok(Some(Event::KeyPress(e)))
                    if e.detail == k
                        && e.state.contains(KeyButMask::CONTROL | KeyButMask::MOD1) =>
                {
                    break;
                }
                Ok(Some(_)) => {}
                Ok(None) => std::thread::park_timeout(TICK),
                Err(_) => break,
            }
        }
    }
    // This dedicated connection is also closed on every error path.
    let _ = conn.ungrab_keyboard(CURRENT_TIME);
    let _ = conn.flush();
    Ok(())
}
