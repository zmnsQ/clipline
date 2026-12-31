fn main() {
    // A Cargo dev build retains the normal WebView2 binding. The standalone
    // Windows build supplies the checked SDK file from scripts/package.sh.
    println!("cargo:rustc-check-cfg=cfg(clipline_portable)");
    println!("cargo:rerun-if-env-changed=CLIPLINE_WEBVIEW2_LOADER");
    if std::env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-gnullvm")
        && let Some(path) = std::env::var_os("CLIPLINE_WEBVIEW2_LOADER")
    {
        println!(
            "cargo:rerun-if-changed={}",
            std::path::Path::new(&path).display()
        );
        println!("cargo:rustc-cfg=clipline_portable");
    }
}
