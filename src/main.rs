#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adblock;
mod app;
mod chat;
mod chatview;
mod hls;
mod home;
mod images;
mod mpv;
mod popup_menu;
mod theme;
mod twitch;
mod video;
mod vlc;
mod win_surface;

fn main() -> eframe::Result {
    // The Intel Vulkan ICD on some Windows machines crashes inside igvk64.dll
    // during device creation. dx12 is the stable backend on Windows 10+.
    #[cfg(target_os = "windows")]
    if std::env::var_os("WGPU_BACKEND").is_none() {
        // SAFETY: called before any other thread is spawned.
        unsafe { std::env::set_var("WGPU_BACKEND", "dx12") };
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TWITCHY // NATIVE")
            .with_inner_size([1024.0, 600.0])
            .with_min_inner_size([720.0, 440.0]),
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        "TWITCHY",
        options,
        Box::new(|cc| Ok(Box::new(app::TwitchyApp::new(cc)))),
    )
}
