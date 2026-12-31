#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod cloud;
mod appicon;
mod audio;
mod bgvideo;
mod cover;
mod cpu_tune;
mod fridge;
mod gamelib;
mod input;
mod limiter;
mod macros;
mod monitor;
mod native;
mod padblock;
mod render;
mod shell;
mod sleep;
mod store;
mod sync;
mod ui;
mod updater;

fn main() {
    // 背景视频解码自检（仅供开发诊断，正常启动不设置该环境变量）
    if let Ok(out) = std::env::var("GT_BG_TEST") {
        let msg = bgvideo::debug_first_frame(&out);
        let _ = std::fs::write(&out, msg);
        return;
    }
    if !native::acquire_single_instance() {
        native::message_box(
            "掌机拓展工具箱已经在运行。\n请点击任务栏右下角的托盘图标展开右侧面板。",
            "掌机拓展工具箱",
        );
        return;
    }

    // 主窗口是一个无边框的「右侧 32% 停靠面板」：
    // 启动时先停在屏幕外（不打扰桌面、不占任务栏），启动动画结束后只驻留托盘；
    // 点击托盘或按呼出快捷键时再滑到右侧置顶显示。
    if let Err(e) = shell::run() {
        native::message_box(&format!("启动失败：{}", e), "掌机拓展工具箱");
    }
}