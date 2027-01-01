//! Embeds the LURKR logo as the executable's Windows icon resource so
//! Explorer, shortcuts and the taskbar pick it up even before the window
//! creates its runtime icon.

fn main() {
    println!("cargo:rerun-if-changed=assets/lurkr.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/lurkr.ico");
        if let Err(err) = res.compile() {
            println!("cargo:warning=failed to embed Windows icon resource: {err}");
        }
    }
}
