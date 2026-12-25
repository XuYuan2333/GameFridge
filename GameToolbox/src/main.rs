#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod appicon;
mod audio;
mod fridge;
mod input;
mod limiter;
mod monitor;
mod native;
mod store;
mod ui;

fn main() {
    if !native::acquire_single_instance() {
        native::message_box(
            "GameToolbox 已经在运行。\n请切换到已打开的窗口。",
            "游戏工具箱",
        );
        return;
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Game Toolbox · 游戏工具箱")
            .with_inner_size([1200.0, 730.0])
            .with_min_inner_size([1000.0, 600.0])
            .with_decorations(false)
            .with_icon(std::sync::Arc::new(appicon::icon_data())),
        vsync: true,
        centered: true,
        ..Default::default()
    };

    if let Err(e) = eframe::run_native(
        "GameToolbox",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    ) {
        native::message_box(&format!("启动失败：{}", e), "游戏工具箱");
    }
}