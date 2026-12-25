#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod appicon;
mod audio;
mod fridge;
mod glglass;
mod input;
mod limiter;
mod macros;
mod monitor;
mod native;
mod splash;
mod store;
mod ui;

fn main() {
    if !native::acquire_single_instance() {
        native::message_box(
            "掌机拓展工具箱已经在运行。\n请点击任务栏右下角的托盘图标展开右侧面板。",
            "掌机拓展工具箱",
        );
        return;
    }

    // 主窗口是一个无边框的「右侧 30% 停靠面板」：
    // 启动时先停在屏幕外（不打扰桌面、不占任务栏），点击托盘或呼出 ROG 控制中心时再滑到右侧置顶显示。
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("GameToolboxPanel")
            .with_inner_size([400.0, 700.0])
            .with_position([-32000.0, -32000.0])
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_visible(true)
            .with_active(false)
            .with_taskbar(false)
            .with_icon(std::sync::Arc::new(appicon::icon_data())),
        vsync: true,
        ..Default::default()
    };

    if let Err(e) = eframe::run_native(
        "GameToolbox",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    ) {
        native::message_box(&format!("启动失败：{}", e), "掌机拓展工具箱");
    }
}