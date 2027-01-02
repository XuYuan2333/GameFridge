//! 数据模型与持久化：settings.json / frozen.json（字段名与 WPF v3.0 的 PascalCase JSON 兼容）。
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const APP_VERSION: &str = "0.40.0";
/// 热键默认值版本：v0.9 起手柄呼出默认 菜单 + 查看 + X
const HOTKEY_REV: u32 = 3;
pub const MIN_FPS: i32 = 30;
pub const MAX_FPS: i32 = 360;

/// 锁帧挡位：30 FPS 起，30–120 每 5 FPS 一挡；120 以上每 10 FPS 一挡；最高挡为当前屏幕刷新率。
/// 例：60Hz → 30/35/…/60；120Hz → 30/35/…/120；144Hz → 30/…/120/130/140/144。
pub fn fps_presets_for_refresh(refresh_hz: u32) -> Vec<i32> {
    let max = (refresh_hz as i32).clamp(30, MAX_FPS);
    let mut out = Vec::new();
    let mut f = 30;
    while f <= max {
        out.push(f);
        f += if f < 120 { 5 } else { 10 };
    }
    if out.last().copied() != Some(max) {
        out.push(max);
    }
    out
}

/// 去掉超过当前刷新率的锁帧目标时的收口值（至少 30）。
pub fn clamp_fps_to_refresh(fps: i32, refresh_hz: u32) -> i32 {
    let max = (refresh_hz as i32).clamp(30, MAX_FPS);
    fps.clamp(MIN_FPS, max)
}

/// 锁帧挡位的上一档 / 下一档（与动态预设列表一致；超出范围时贴住两端）。
pub fn prev_fps_preset(fps: i32, refresh_hz: u32) -> i32 {
    let presets = fps_presets_for_refresh(refresh_hz);
    presets
        .iter()
        .rev()
        .find(|p| **p < fps)
        .copied()
        .unwrap_or(MIN_FPS)
}

pub fn next_fps_preset(fps: i32, refresh_hz: u32) -> i32 {
    let presets = fps_presets_for_refresh(refresh_hz);
    presets
        .iter()
        .find(|p| **p > fps)
        .copied()
        .unwrap_or_else(|| *presets.last().unwrap_or(&MIN_FPS))
}

/// 长按冻结触发自动休眠的秒数范围（默认 3 秒）
pub const HOLD_SECS_MIN: u32 = 1;
pub const HOLD_SECS_MAX: u32 = 10;
/// 冻结完成后休眠倒计时等待秒数范围（默认 3 秒）
pub const SLEEP_WAIT_MIN: u32 = 1;
pub const SLEEP_WAIT_MAX: u32 = 15;

pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;

// XInput 原始按键位（与 macros::PAD_* 一致），用于手柄呼出组合键
pub const PAD_LT: u32 = 0x0001_0000;
pub const PAD_RT: u32 = 0x0002_0000;
pub const PAD_BACK: u32 = 0x0020; // 查看键（View）
pub const PAD_START: u32 = 0x0010; // 菜单键（Menu）
pub const PAD_LB: u32 = 0x0100;
pub const PAD_RB: u32 = 0x0200;
pub const PAD_X: u32 = 0x4000;

pub fn local_appdata() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn data_dir() -> PathBuf {
    local_appdata().join("GameToolbox")
}

pub fn legacy_dir() -> PathBuf {
    local_appdata().join("GameFridge")
}

pub fn bin_dir() -> PathBuf {
    data_dir().join("bin")
}

/// 主目录优先，其次兼容旧版 GameFridge 的数据文件。
pub fn find_data_file(name: &str) -> PathBuf {
    let p = data_dir().join(name);
    if p.exists() {
        return p;
    }
    let old = legacy_dir().join(name);
    if old.exists() {
        return old;
    }
    p
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub last_target_name: String,
    pub last_target_path: String,
    pub limit_fps: i32,
    pub limit_remember: bool,
    pub limit_enabled: bool,
    pub limit_exe_path: String,
    pub limit_process_name: String,
    /// 呼出 / 收起面板的全局键盘快捷键
    pub panel_mods: u32,
    pub panel_key: u32,
    /// 呼出 / 收起面板的手柄组合键（默认 菜单 + 查看 + X，只保留这一套）
    pub panel_pad_mask: u32,
    /// 热键默认值迁移版本
    pub hotkey_rev: u32,
    /// 界面 / 面板显隐动画开关
    pub animations: bool,
    /// 界面主题："default"（曜黑红魂 · 静态）/ "flow"（熔光流影 · 动态低占用）
    pub theme: String,
    /// 用户手动添加的游戏库文件夹 / 游戏文件路径（存档页「游戏库」扫描来源）
    pub save_library_paths: Vec<String>,
    /// 开机自启（Windows 当前用户 Run 注册表项）
    pub autostart: bool,
    /// 长按冻结进入自动休眠所需秒数（1–10，默认 3）
    pub freeze_hold_secs: u32,
    /// 冻结完成后休眠倒计时等待秒数（1–15，默认 3）
    pub sleep_wait_secs: u32,
    /// 自动更新（启动后及每 24 小时检查一次，有新版本时后台下载并校验，就绪后提示重启安装）
    pub auto_update: bool,
    /// 面板显示在哪块屏幕：显示器设备名（如 \.\DISPLAY1）；空 = 主屏
    pub panel_display: String,
    /// OpenAI 兼容 AI 接口配置（设置 → AI 模型）
    pub ai_base_url: String,
    pub ai_model: String,
    pub ai_api_key: String,
    /// 阿里云盘云存档登录凭据（扫码登录后自动写入，无需用户手填）
    pub cloud_refresh_token: String,
    pub cloud_access_token: String,
    pub cloud_token_expires_ms: u64,
    pub cloud_drive_id: String,
    pub cloud_user_name: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            last_target_name: String::new(),
            last_target_path: String::new(),
            limit_fps: 60,
            limit_remember: true,
            limit_enabled: false,
            limit_exe_path: String::new(),
            limit_process_name: String::new(),
            panel_mods: MOD_CONTROL | MOD_ALT,
            panel_key: 0x54, // T
            panel_pad_mask: PAD_START | PAD_BACK | PAD_X,
            hotkey_rev: HOTKEY_REV,
            animations: true,
            theme: "default".to_string(),
            save_library_paths: Vec::new(),
            autostart: false,
            freeze_hold_secs: 3,
            sleep_wait_secs: 3,
            auto_update: true,
            panel_display: String::new(),
            ai_base_url: "https://api.openai.com/v1".to_string(),
            ai_model: "gpt-4o-mini".to_string(),
            ai_api_key: String::new(),
            cloud_refresh_token: String::new(),
            cloud_access_token: String::new(),
            cloud_token_expires_ms: 0,
            cloud_drive_id: String::new(),
            cloud_user_name: String::new(),
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let path = find_data_file("settings.json");
        let Ok(text) = fs::read_to_string(&path) else {
            return Self::default();
        };
        match serde_json::from_str::<Settings>(&text) {
            Ok(mut s) => {
                if s.limit_fps < MIN_FPS || s.limit_fps > MAX_FPS {
                    s.limit_fps = 60;
                }
                s.freeze_hold_secs = s.freeze_hold_secs.clamp(HOLD_SECS_MIN, HOLD_SECS_MAX);
                s.sleep_wait_secs = s.sleep_wait_secs.clamp(SLEEP_WAIT_MIN, SLEEP_WAIT_MAX);
                if s.theme == "video" {
                    // 旧版动态主题键名迁移到新版动态主题
                    s.theme = "flow".to_string();
                }
                if s.theme != "flow" {
                    s.theme = "default".to_string();
                }
                // 旧默认（LB+RB 或 LB+RB+菜单）迁移到 v0.9 默认：菜单 + 查看 + X；用户自定义过的组合保留
                if s.hotkey_rev < HOTKEY_REV {
                    let old_lb_rb = PAD_LB | PAD_RB;
                    let old_lb_rb_start = old_lb_rb | PAD_START;
                    let old_default = s.panel_pad_mask == 0
                        || s.panel_pad_mask == old_lb_rb
                        || s.panel_pad_mask == old_lb_rb_start;
                    if old_default {
                        s.panel_pad_mask = PAD_START | PAD_BACK | PAD_X;
                    }
                    s.hotkey_rev = HOTKEY_REV;
                    s.save();
                }
                s
            }
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let dir = data_dir();
        let _ = fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_string(self) {
            let _ = fs::write(dir.join("settings.json"), json);
        }
    }

    pub fn panel_hotkey_text(&self) -> String {
        format_hotkey(self.panel_mods, self.panel_key)
    }

    pub fn panel_pad_text(&self) -> String {
        format_pad_hotkey(self.panel_pad_mask)
    }

    pub fn hold_secs(&self) -> u32 {
        self.freeze_hold_secs.clamp(HOLD_SECS_MIN, HOLD_SECS_MAX)
    }

    pub fn hold_duration(&self) -> Duration {
        Duration::from_secs(self.hold_secs() as u64)
    }

    pub fn sleep_wait_secs(&self) -> u32 {
        self.sleep_wait_secs.clamp(SLEEP_WAIT_MIN, SLEEP_WAIT_MAX)
    }

    pub fn theme_flow(&self) -> bool {
        self.theme == "flow"
    }
}

/// 手柄组合键文本（呼出热键用，查看 / 菜单 按掌机习惯命名）。
pub fn format_pad_hotkey(mask: u32) -> String {
    const ITEMS: [(u32, &str); 12] = [
        (PAD_LB, "LB"),
        (PAD_RB, "RB"),
        (PAD_LT, "LT"),
        (PAD_RT, "RT"),
        (0x0040, "L3"),
        (0x0080, "R3"),
        (PAD_START, "菜单"),
        (PAD_BACK, "查看"),
        (0x1000, "A"),
        (0x2000, "B"),
        (0x4000, "X"),
        (0x8000, "Y"),
    ];
    let mut parts: Vec<&str> = Vec::new();
    for (bit, label) in ITEMS {
        if mask & bit != 0 {
            parts.push(label);
        }
    }
    if parts.is_empty() {
        "未设置".to_string()
    } else {
        parts.join(" + ")
    }
}

/// 呼出手柄组合键是否可用：至少 2 个按键，或单独 L3 / R3。
pub fn pad_hotkey_valid(mask: u32) -> bool {
    mask.count_ones() >= 2 || mask == 0x0040 || mask == 0x0080
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct FrozenRecord {
    pub pid: u32,
    pub process_name: String,
    pub display_name: String,
    pub start_ticks_utc: i64,
    pub was_muted_before: bool,
    pub muted_by_fridge: bool,
    pub released_ram_mb: i32,
    /// 写入 ISO 8601 字符串；读取旧版 JavaScriptSerializer 的 "\/Date(...)\/" 也按字符串收下（仅展示用）。
    pub frozen_at_utc: String,
    pub exe_path: String,
}

impl Default for FrozenRecord {
    fn default() -> Self {
        Self {
            pid: 0,
            process_name: String::new(),
            display_name: String::new(),
            start_ticks_utc: 0,
            was_muted_before: false,
            muted_by_fridge: false,
            released_ram_mb: 0,
            frozen_at_utc: String::new(),
            exe_path: String::new(),
        }
    }
}

impl FrozenRecord {
    pub fn title(&self) -> String {
        if self.display_name.trim().is_empty() {
            self.process_name.clone()
        } else {
            self.display_name.clone()
        }
    }

    /// 本地时间 HH:MM（从 ISO 字符串粗略解析，失败返回空）。
    pub fn frozen_time_hm(&self) -> String {
        // ISO: 2026-12-25T10:22:31Z（UTC）→ 转本地时间 +8 仅作为展示近似；更严谨用文件时间不做。
        if let Some(t) = self.frozen_at_utc.strip_prefix("L:") {
            return t.to_string();
        }
        self.frozen_at_utc.get(11..16).map(|s| s.to_string()).unwrap_or_default()
    }
}

pub fn load_frozen() -> Vec<FrozenRecord> {
    let path = find_data_file("frozen.json");
    let Ok(text) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<FrozenRecord>>(&text).unwrap_or_default()
}

pub fn save_frozen(records: &[FrozenRecord]) {
    let dir = data_dir();
    let path = dir.join("frozen.json");
    if records.is_empty() {
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(legacy_dir().join("frozen.json"));
        return;
    }
    let _ = fs::create_dir_all(&dir);
    if let Ok(json) = serde_json::to_string(records) {
        let _ = fs::write(path, json);
    }
}

// ------------------------------------------------------------ 时间 / 热键文本

pub fn now_iso_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as i64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

pub fn format_hotkey(mods: u32, key: u32) -> String {
    let mut parts: Vec<String> = Vec::new();
    if mods & MOD_CONTROL != 0 {
        parts.push("Ctrl".into());
    }
    if mods & MOD_ALT != 0 {
        parts.push("Alt".into());
    }
    if mods & MOD_SHIFT != 0 {
        parts.push("Shift".into());
    }
    if mods & MOD_WIN != 0 {
        parts.push("Win".into());
    }
    parts.push(key_name(key));
    parts.join(" + ")
}

pub fn key_name(vk: u32) -> String {
    if (0x70..=0x87).contains(&vk) {
        return format!("F{}", vk - 0x6F);
    }
    if (0x30..=0x39).contains(&vk) || (0x41..=0x5A).contains(&vk) {
        return char::from_u32(vk).map(|c| c.to_string()).unwrap_or_default();
    }
    if (0x60..=0x69).contains(&vk) {
        return format!("Num{}", vk - 0x60);
    }
    match vk {
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x13 => "Pause".into(),
        0x14 => "CapsLock".into(),
        0x1B => "Esc".into(),
        0x20 => "Space".into(),
        0x21 => "PgUp".into(),
        0x22 => "PgDn".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x2C => "PrintScreen".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x5B => "LWin".into(),
        0x5C => "RWin".into(),
        0x90 => "NumLock".into(),
        0x91 => "ScrollLock".into(),
        0x6A => "Num*".into(),
        0x6B => "Num+".into(),
        0x6D => "Num-".into(),
        0x6E => "Num.".into(),
        0x6F => "Num/".into(),
        0xAD => "Mute".into(),
        0xAE => "Vol-".into(),
        0xAF => "Vol+".into(),
        0xB0 => "NextTrack".into(),
        0xB1 => "PrevTrack".into(),
        0xB2 => "Stop".into(),
        0xB3 => "PlayPause".into(),
        0xBA => ";".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBD => "-".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        _ => format!("0x{:02X}", vk),
    }
}