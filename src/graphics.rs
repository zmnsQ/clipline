//! Glow is shared by all native windows. Ask for an accelerated pixel format
//! first and report the driver that actually supplied the current context.
use eframe::{
    HardwareAcceleration, NativeOptions, Renderer,
    glow::{self, HasContext as _},
};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{composition_label, present, sync};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Acceleration {
    Hardware,
    Software,
    Unknown,
}

pub(crate) struct Info {
    pub device: String,
    pub vendor: String,
    pub version: String,
    pub alpha_bits: Option<u8>,
    pub acceleration: Acceleration,
}

fn acceleration(device: &str, vendor: &str) -> Acceleration {
    // Mesa and ANGLE can both run over a CPU rasterizer. Never label an
    // unknown driver as a GPU just because a GL context was created.
    let device = device.trim().to_ascii_lowercase();
    if [
        "llvmpipe",
        "softpipe",
        "swrast",
        "swiftshader",
        "software rasterizer",
        "software renderer",
        "gdi generic",
        "basic render driver",
        "lavapipe",
        "mesa x11",
    ]
    .iter()
    .any(|s| device.contains(s))
    {
        return Acceleration::Software;
    }
    if device.is_empty()
        || ["virtualbox", "svga3d", "virgl", "parallels", "virtual gpu"]
            .iter()
            .any(|s| device.contains(s))
    {
        return Acceleration::Unknown;
    }
    let name = format!("{} {device}", vendor.to_ascii_lowercase());
    if [
        "nvidia",
        "geforce",
        "radeon",
        "amd ",
        "ati technologies",
        "intel",
        "apple m",
        "apple a",
        "adreno",
        "mali-",
        "v3d ",
        "videocore",
        "powervr",
    ]
    .iter()
    .any(|s| name.contains(s))
    {
        Acceleration::Hardware
    } else {
        Acceleration::Unknown
    }
}

impl Info {
    pub(crate) fn read(gl: &glow::Context) -> Self {
        // SAFETY: eframe invokes the app creator on the graphics thread
        // with the double-buffered root surface current. No readback of
        // rendered pixels or recurring queries are required.
        unsafe {
            let device = gl.get_parameter_string(glow::RENDERER);
            let vendor = gl.get_parameter_string(glow::VENDOR);
            let version = gl.get_parameter_string(glow::VERSION);
            let api = gl.version();
            let alpha = if api.major >= 3 && !api.is_embedded {
                gl.get_framebuffer_attachment_parameter_i32(
                    glow::FRAMEBUFFER,
                    glow::BACK_LEFT,
                    glow::FRAMEBUFFER_ATTACHMENT_ALPHA_SIZE,
                )
            } else {
                gl.get_parameter_i32(glow::ALPHA_BITS)
            };
            Self {
                acceleration: acceleration(&device, &vendor),
                device,
                vendor,
                version,
                alpha_bits: u8::try_from(alpha).ok(),
            }
        }
    }
}

pub(crate) fn configure(opts: &mut NativeOptions, retry: bool) {
    opts.renderer = Renderer::Glow;
    // Use the pre-1.11.5 CGL selection policy for macOS. Allow AppKit to
    // choose a hardware renderer compatible with transparent drawables,
    // without imposing NSOpenGLPFAAccelerated on every pixel format.
    opts.hardware_acceleration = if retry || cfg!(target_os = "macos") {
        HardwareAcceleration::Preferred
    } else {
        HardwareAcceleration::Required
    };
    opts.vsync = true;
    #[cfg(windows)]
    {
        // eframe 0.32 feeds NativeOptions.viewport to glutin's WGL pixel
        // format selector, but passes the hooked clone to winit. Request
        // RGBA8 (glutin's default), not WGL_TRANSPARENT_ARB, which asks for
        // a transparent *color key* and can exclude accelerated formats.
        // Keep DWM transparency enabled for the window itself.
        opts.viewport.transparent = Some(false);
        opts.window_builder = Some(Box::new(|v| v.with_transparent(true)));
    }
}

// glutin can return an empty pixel-format iterator instead of an Err. The
// eframe 0.32 config picker uses expect() for this one startup error.
fn missing_config(reason: &(dyn std::any::Any + Send)) -> bool {
    let msg = reason
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| reason.downcast_ref::<String>().map(String::as_str));
    msg == Some("failed to find a matching configuration for creating glutin config")
}

pub(crate) fn run(
    mut opts: NativeOptions,
    store: crate::Store,
) -> Result<(), Box<dyn std::error::Error>> {
    const RETRY: &str = "--auto-gl-format";
    let retry = std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new(RETRY));
    configure(&mut opts, retry);
    let can_retry = matches!(opts.hardware_acceleration, HardwareAcceleration::Required);
    let started = std::cell::Cell::new(false);
    let started_ref = &started;
    let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        eframe::run_native(
            "Clipline 晾剪",
            opts,
            Box::new(move |cc| {
                started_ref.set(true);
                let gl = cc.gl.as_deref().ok_or("无法获取 OpenGL 渲染设备")?;
                let info = Info::read(gl);
                #[cfg(windows)]
                windows::sync(&cc.egui_ctx, store.data.transparent_compat);
                Ok(Box::new(crate::App::new(&cc.egui_ctx, store, info)))
            }),
        )
    }));
    match attempt {
        Ok(Ok(())) => return Ok(()),
        Ok(Err(
            e @ (eframe::Error::NoGlutinConfigs(..)
            | eframe::Error::Glutin(_)
            | eframe::Error::OpenGL(_)),
        )) if can_retry && !started.get() => {
            eprintln!("GPU 初始化失败，尝试由驱动选择像素格式。{e}");
        }
        Err(reason) if can_retry && !started.get() && missing_config(&*reason) => {}
        Ok(Err(error)) => return Err(error.into()),
        Err(reason) => std::panic::resume_unwind(reason),
    }
    // winit permits only one event loop per process. The failed attempt has
    // dropped its app creator and released the library lock. Retry just once.
    std::process::Command::new(std::env::current_exe()?)
        .arg(RETRY)
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn do_not_mislabel_software_or_virtual_drivers_as_hardware() {
        for name in [
            "llvmpipe (LLVM 21.0.1, 256 bits)",
            "Apple Software Renderer",
            "GDI Generic",
            "ANGLE (Microsoft Basic Render Driver Direct3D11)",
            "Google SwiftShader",
            "softpipe",
        ] {
            assert_eq!(acceleration(name, "Intel"), Acceleration::Software);
        }
        assert_eq!(
            acceleration("SVGA3D", "VMware, Inc."),
            Acceleration::Unknown
        );
        assert_eq!(acceleration("", "NVIDIA"), Acceleration::Unknown);
        assert_eq!(acceleration("Unidentified", "Mesa"), Acceleration::Unknown);
        for name in [
            "Apple M3 Max",
            "AMD Radeon Pro 5500M OpenGL Engine",
            "Intel Iris Plus Graphics OpenGL Engine",
            "NVIDIA GeForce RTX 4060",
            "Mesa Intel(R) UHD Graphics",
        ] {
            assert_eq!(acceleration(name, ""), Acceleration::Hardware);
        }
    }

    #[test]
    fn prefer_native_cgl_formats_and_only_retry_strict_hardware_requests() {
        let mut options = NativeOptions::default();
        configure(&mut options, false);
        assert_eq!(
            matches!(
                options.hardware_acceleration,
                HardwareAcceleration::Preferred
            ),
            cfg!(target_os = "macos")
        );
        assert!(!matches!(
            options.hardware_acceleration,
            HardwareAcceleration::Off
        ));
        assert!(options.vsync);
        #[cfg(windows)]
        {
            assert_eq!(options.viewport.transparent, Some(false));
            assert_eq!(
                options.window_builder.take().unwrap()(options.viewport.clone()).transparent,
                Some(true)
            );
        }
        configure(&mut options, true);
        assert!(matches!(
            options.hardware_acceleration,
            HardwareAcceleration::Preferred
        ));
        assert!(missing_config(
            &"failed to find a matching configuration for creating glutin config"
        ));
        assert!(!missing_config(&"unrelated panic"));
    }
}
