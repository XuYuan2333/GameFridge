//! 「磁贴」页：自定义宏磁贴列表 + 编辑（触发方式：键盘 / 鼠标 / 手柄组合键；执行操作：键盘 / 鼠标 / 延迟），
//! 以及文件磁贴（点击即用系统默认程序打开，相当于双击文件）。
use super::pages::panel_card;
use super::theme::*;
use super::widgets::*;
use super::*;
use crate::macros::{self, MacroAction, MouseButton, ToolOp, KEY_PRESETS, MAX_ACTIONS};
use crate::store::{
    clamp_fps_to_refresh, fps_presets_for_refresh, next_fps_preset, prev_fps_preset, MOD_ALT,
    MOD_CONTROL, MOD_SHIFT, MOD_WIN,
};
use egui::{Align2, Area, Color32, Id, Order, Pos2, Rect, Rounding, Sense, Stroke, Ui};
use std::time::{Duration, Instant};

const DELAY_PRESETS: [u32; 4] = [100, 200, 300, 500];
const DELAY_PRESET_BASE: u64 = 0x3A00_0100;
/// 工具箱动作选择弹窗（None = 特殊「设置帧率」，选后打开帧率弹窗）
const TOOL_OPS: [(&str, Option<ToolOp>); 9] = [
    ("冻结目标", Some(ToolOp::FreezeTarget)),
    ("解冻目标", Some(ToolOp::ThawTarget)),
    ("开关锁帧", Some(ToolOp::ToggleLimit)),
    ("设置帧率", None),
    ("静音切换", Some(ToolOp::ToggleMute)),
    ("上一页", Some(ToolOp::PagePrev)),
    ("下一页", Some(ToolOp::PageNext)),
    ("恢复自动目标", Some(ToolOp::AutoTarget)),
    ("刷新目标", Some(ToolOp::RefreshTarget)),
];
/// 帧率弹窗的快捷挡位：从当前屏幕可用挡位里均匀取最多 4 个，避免 60Hz 屏出现重复的 60 FPS，
/// 同时让 120Hz 屏能直接选到 90 / 120 等高档位。
const MACRO_FPS_PRESET_SLOTS: usize = 4;
fn macro_fps_presets(refresh_hz: u32) -> Vec<i32> {
    let all = fps_presets_for_refresh(refresh_hz);
    if all.len() <= MACRO_FPS_PRESET_SLOTS {
        return all;
    }
    let last = all.len() - 1;
    let mut out: Vec<i32> = Vec::with_capacity(MACRO_FPS_PRESET_SLOTS);
    for i in 0..MACRO_FPS_PRESET_SLOTS {
        let idx =
            (i * last + (MACRO_FPS_PRESET_SLOTS - 1) / 2) / (MACRO_FPS_PRESET_SLOTS - 1);
        let v = all[idx.min(last)];
        if out.last() != Some(&v) {
            out.push(v);
        }
    }
    out
}

const VK_MOD_LABELS: [(&str, u32); 4] = [
    ("Ctrl", MOD_CONTROL),
    ("Alt", MOD_ALT),
    ("Shift", MOD_SHIFT),
    ("Win", MOD_WIN),
];
const VK_SPECIAL: [(&str, u32); 6] = [
    ("Ins", 0x2D),
    ("Home", 0x24),
    ("PgUp", 0x21),
    ("Del", 0x2E),
    ("End", 0x23),
    ("PgDn", 0x22),
];
const VK_F1: [(&str, u32); 6] = [
    ("F1", 0x70),
    ("F2", 0x71),
    ("F3", 0x72),
    ("F4", 0x73),
    ("F5", 0x74),
    ("F6", 0x75),
];
const VK_F2: [(&str, u32); 6] = [
    ("F7", 0x76),
    ("F8", 0x77),
    ("F9", 0x78),
    ("F10", 0x79),
    ("F11", 0x7A),
    ("F12", 0x7B),
];
const VK_NUMS: [(&str, u32); 12] = [
    ("1", 0x31),
    ("2", 0x32),
    ("3", 0x33),
    ("4", 0x34),
    ("5", 0x35),
    ("6", 0x36),
    ("7", 0x37),
    ("8", 0x38),
    ("9", 0x39),
    ("0", 0x30),
    ("-", 0xBD),
    ("=", 0xBB),
];
const VK_QWERTY: [(&str, u32); 12] = [
    ("Q", 0x51),
    ("W", 0x57),
    ("E", 0x45),
    ("R", 0x52),
    ("T", 0x54),
    ("Y", 0x59),
    ("U", 0x55),
    ("I", 0x49),
    ("O", 0x4F),
    ("P", 0x50),
    ("[", 0xDB),
    ("]", 0xDD),
];
const VK_ASDF: [(&str, u32); 12] = [
    ("A", 0x41),
    ("S", 0x53),
    ("D", 0x44),
    ("F", 0x46),
    ("G", 0x47),
    ("H", 0x48),
    ("J", 0x4A),
    ("K", 0x4B),
    ("L", 0x4C),
    (";", 0xBA),
    ("'", 0xDE),
    ("`", 0xC0),
];
const VK_ZXCV: [(&str, u32); 11] = [
    ("Z", 0x5A),
    ("X", 0x58),
    ("C", 0x43),
    ("V", 0x56),
    ("B", 0x42),
    ("N", 0x4E),
    ("M", 0x4D),
    (",", 0xBC),
    (".", 0xBE),
    ("/", 0xBF),
    ("\\", 0xDC),
];
const VK_BOTTOM: [(&str, u32); 7] = [
    ("Esc", 0x1B),
    ("Back", 0x08),
    ("Space", 0x20),
    ("←", 0x25),
    ("↑", 0x26),
    ("↓", 0x28),
    ("→", 0x27),
];
const VK_ROWS: [(&[(&str, u32)], f32); 8] = [
    (&VK_SPECIAL, 38.0),
    (&VK_F1, 36.0),
    (&VK_F2, 36.0),
    (&VK_NUMS, 34.0),
    (&VK_QWERTY, 34.0),
    (&VK_ASDF, 34.0),
    (&VK_ZXCV, 34.0),
    (&VK_BOTTOM, 38.0),
];

fn vk_key_at(idx: usize) -> Option<(&'static str, u32)> {
    let mut n = 0usize;
    for (keys, _) in VK_ROWS.iter() {
        if idx < n + keys.len() {
            return Some(keys[idx - n]);
        }
        n += keys.len();
    }
    None
}

fn vk_mods_preview(mods: u32) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for (label, bit) in VK_MOD_LABELS {
        if mods & bit != 0 {
            parts.push(label);
        }
    }
    if parts.is_empty() {
        "…".to_string()
    } else {
        format!("{} + …", parts.join(" + "))
    }
}

/// 小号选择 chip（触发类型 tab、鼠标键、修饰键、手柄键、延迟预设通用）。
fn chip(
    ui: &Ui,
    p: &egui::Painter,
    nav: &mut Nav,
    id: u64,
    rect: Rect,
    label: &str,
    selected: bool,
    accent: Color32,
) -> bool {
    let resp = ui.interact(rect, Id::new(id), Sense::click());
    let focused = nav.register(id, rect);
    let hovered = resp.hovered();
    let clicked = resp.clicked();
    if clicked {
        nav.focus(id);
    }
    let hover_t = anim_bool(ui.ctx(), Id::new(("chip_hover", id)), hovered, 0.09);
    let sel_t = anim_bool(ui.ctx(), Id::new(("chip_sel", id)), selected, 0.13);
    let focus_t = if focused { 1.0 } else { 0.0 };
    let fill = mix(mix(CARD2, CARD_HOVER, hover_t.max(focus_t * 0.6)), accent, 0.22 * sel_t);
    let border = alpha(
        mix(
            mix(BORDER, FOCUS_BORDER, focus_t.max(hover_t * 0.5)),
            accent,
            sel_t,
        ),
        255,
    );
    p.rect(rect, Rounding::same(8.0), fill, Stroke::new(1.0_f32, border));
    text_elided(
        p,
        Pos2::new(rect.center().x, rect.center().y + 0.5),
        Align2::CENTER_CENTER,
        label,
        if selected { bold(11.5) } else { prop(11.5) },
        mix(TEXT2, Color32::WHITE, sel_t),
        rect.width() - 6.0,
    );
    focus_ring(ui, p, id, rect, 8.0, focused);
    clicked
}

fn action_visual(a: &MacroAction) -> (&'static str, Color32, Color32) {
    match a {
        MacroAction::Key { .. } => ("bolt", BLUE, BLUE_BG),
        MacroAction::Mouse { .. } | MacroAction::Wheel { .. } => ("tune", PURPLE, PURPLE_BG),
        MacroAction::Delay { .. } => ("clock", AMBER, AMBER_BG),
        MacroAction::Toolbox { .. } => ("gear", GREEN, GREEN_BG),
    }
}

fn is_action_modal(id: u64) -> bool {
    id == ids::MACRO_MODAL_CANCEL
        || id == ids::MACRO_MODAL_CUSTOM
        || id == ids::MACRO_MODAL_VK
        || id == ids::MACRO_DELAY_MINUS
        || id == ids::MACRO_DELAY_PLUS
        || id == ids::MACRO_DELAY_OK
        || id == ids::MACRO_FPS_MINUS
        || id == ids::MACRO_FPS_PLUS
        || id == ids::MACRO_FPS_OK
        || ids::dyn_off(id, ids::MACRO_PRESET_BASE).is_some()
        || ids::dyn_off(id, ids::MACRO_MOUSE_OPT_BASE).is_some()
        || ids::dyn_off(id, ids::MACRO_TOOL_OPT_BASE).is_some()
        || ids::dyn_off(id, ids::MACRO_FPS_PRESET_BASE).is_some()
        || ids::dyn_off(id, DELAY_PRESET_BASE).is_some()
}

impl App {
    // ============================================================ 数据与动作

    pub(super) fn open_vk_modal(&mut self, target: RecordTarget, ctx: &Context) {
        let prefill = match target {
            RecordTarget::PanelKey => Some(self.settings.panel_mods),
            RecordTarget::MacroKey(idx) => self
                .macro_editing
                .and_then(|mid| self.macro_store.get(mid))
                .and_then(|m| m.actions.get(idx))
                .and_then(|a| match a {
                    MacroAction::Key { mods, .. } => Some(*mods),
                    _ => None,
                }),
            _ => None,
        };
        self.vk_mods = prefill.unwrap_or(0);
        self.vk_modal = Some(target);
        self.nav.reset_base();
        self.nav.focus(ids::vk_key(0));
        ctx.request_repaint();
    }

    fn apply_virtual_key(&mut self, target: RecordTarget, vk: u32, ctx: &Context) {
        let mods = self.vk_mods;
        match target {
            RecordTarget::MacroKey(idx) => {
                self.vk_modal = None;
                self.vk_mods = 0;
                self.macro_modal = None;
                self.apply_recording(RecordTarget::MacroKey(idx), mods, vk, ctx);
            }
            RecordTarget::PanelKey => {
                self.vk_modal = None;
                self.vk_mods = 0;
                self.apply_recording(RecordTarget::PanelKey, mods, vk, ctx);
            }
            RecordTarget::PanelPad => {}
        }
    }

    pub fn save_macros(&mut self, ctx: &Context) {
        self.macro_store.save();
        // 磁贴不再注册全局快捷键；这里仅同步「录制呼出热键时暂停」的状态
        if let Ok(mut cfg) = self.hotkey_cfg.lock() {
            cfg.macros.clear();
            cfg.suspended = self.recording.is_some();
        }
        input::reload_hotkeys(&self.hotkey_hwnd);
        ctx.request_repaint();
    }

    pub fn macro_add_new(&mut self, ctx: &Context) {
        let id = self.macro_store.add_macro();
        self.macro_editing = Some(id);
        self.macro_modal = None;
        self.macro_delay_modal = None;
        self.macro_fps_modal = None;
        self.args_modal = None;
        self.scroll_macro = 0.0;
        self.save_macros(ctx);
        self.nav.reset_base();
        self.nav.focus(ids::MACRO_NAME_EDIT);
        self.toast("已添加磁贴：可设置名称与执行操作", false);
        ctx.request_repaint();
    }

    /// 在磁贴列表页切换「编辑模式」：每个磁贴变成上方编辑 / 下方删除两个大按钮。
    pub fn macro_toggle_edit_mode(&mut self, ctx: &Context) {
        if self.macro_editing.is_some()
            || self.macro_modal.is_some()
            || self.macro_delay_modal.is_some()
            || self.macro_fps_modal.is_some()
            || self.args_modal.is_some()
            || self.recording.is_some()
        {
            return;
        }
        if self.macro_edit_mode {
            self.macro_exit_edit_mode(ctx);
            return;
        }
        if self.macro_store.macros.is_empty() {
            self.toast("还没有磁贴，请先添加", false);
            return;
        }
        let cur_mid = self.nav.current().and_then(|id| {
            ids::dyn_off(id, ids::MACRO_TILE_BASE)
                .or_else(|| ids::dyn_off(id, ids::MACRO_EDIT_BASE))
                .or_else(|| ids::dyn_off(id, ids::MACRO_DEL_BASE))
                .map(|v| v as u64)
        });
        let mid = cur_mid
            .filter(|mid| self.macro_store.get(*mid).is_some())
            .unwrap_or_else(|| self.macro_store.macros[0].id);
        self.macro_edit_mode = true;
        self.nav.reset_base();
        self.nav.focus(ids::macro_edit(mid));
        self.toast("编辑模式：上方编辑 · 下方删除 · B 退出", false);
        ctx.request_repaint();
    }

    /// 退出磁贴编辑模式，焦点回到刚才磁贴的普通整块按钮。
    pub fn macro_exit_edit_mode(&mut self, ctx: &Context) {
        let cur_mid = self.nav.current().and_then(|id| {
            ids::dyn_off(id, ids::MACRO_EDIT_BASE)
                .or_else(|| ids::dyn_off(id, ids::MACRO_DEL_BASE))
                .map(|v| v as u64)
        });
        self.macro_edit_mode = false;
        self.nav.reset_base();
        let target = cur_mid
            .filter(|mid| self.macro_store.get(*mid).is_some())
            .map(ids::macro_tile)
            .unwrap_or_else(|| self.default_focus(Page::Macros));
        self.nav.focus(target);
        ctx.request_repaint();
    }

    /// 弹出系统文件选择框，新建一个「文件磁贴」：点击磁贴即用默认程序打开（等价于双击）。
    pub fn macro_add_file(&mut self, ctx: &Context) {
        let Some(path) = self.pick_file_guarded() else {
            return;
        };
        let id = self.macro_store.add_file_macro(path);
        self.finish_add_file_macro(id, false, ctx);
    }

    /// 弹出系统文件夹选择框，新建一个「文件夹磁贴」：点击即打开文件夹。
    pub fn macro_add_folder(&mut self, ctx: &Context) {
        let Some(path) = self.pick_folder_guarded() else {
            return;
        };
        let id = self.macro_store.add_folder_macro(path);
        self.finish_add_file_macro(id, true, ctx);
    }

    fn finish_add_file_macro(&mut self, id: u64, is_dir: bool, ctx: &Context) {
        self.macro_editing = None;
        self.macro_modal = None;
        self.macro_delay_modal = None;
        self.macro_fps_modal = None;
        self.args_modal = None;
        self.save_macros(ctx);
        self.nav.reset_base();
        let focus_id = if self.macro_edit_mode {
            ids::macro_edit(id)
        } else {
            ids::macro_tile(id)
        };
        self.nav.focus(focus_id);
        let title = self
            .macro_store
            .get(id)
            .map(macros::macro_title)
            .unwrap_or_default();
        self.toast(
            format!(
                "已添加{}磁贴：{}（点击即打开）",
                if is_dir { "文件夹" } else { "文件" },
                title
            ),
            false,
        );
        ctx.request_repaint();
    }

    /// 点击磁贴 / 编辑器「立即打开」：文件磁贴直接 ShellExecute 打开，快捷键磁贴执行动作。
    pub fn execute_macro_now(&mut self, mid: u64) {
        let Some(m) = self.macro_store.get(mid).cloned() else {
            return;
        };
        let title = macros::macro_title(&m);
        if macros::is_file_macro(&m) {
            let ok = macros::open_file_macro(&m);
            self.toast(
                if ok {
                    format!("已打开：{}", title)
                } else {
                    format!("打开失败：{}（文件或文件夹不存在，或没有关联程序）", title)
                },
                !ok,
            );
        } else if m.actions.is_empty() {
            self.toast("这个磁贴还没有配置操作", true);
        } else if macros::spawn_actions(&m.actions, self.macro_tool_tx.clone()) {
            // 工具箱动作由界面线程在后续帧按顺序执行；运行期间保持轻量快速轮询
            self.macro_running += 1;
            self.toast(format!("已执行：{}", title), false);
        } else {
            self.toast("执行失败：无法启动执行线程", true);
        }
    }

    pub(super) fn focus_action_row(&mut self, idx: usize) {
        self.nav.reset_base();
        self.nav.focus(ids::macro_action_row(idx));
    }

    /// 返回 true 表示 id 属于磁贴页（已处理或已忽略）。
    pub fn handle_macro_action(&mut self, id: u64, ctx: &Context) -> bool {
        // ---- 文件磁贴启动参数弹窗优先处理 ----
        if self.args_modal.is_some() {
            if id == ids::PANEL_HIDE {
                return false; // 右上角隐藏按钮始终可用，由 handle_action 关闭面板并清掉未保存的草稿
            }
            if id == ids::MACRO_ARGS_OK {
                self.confirm_args_modal(ctx);
            } else if id == ids::MACRO_ARGS_CANCEL {
                self.cancel_args_modal(ctx);
            }
            return true;
        }
        if id == ids::MACRO_ARGS_EDIT {
            if let Some(mid) = self.macro_editing {
                let can_args = self
                    .macro_store
                    .get(mid)
                    .map(|m| macros::is_file_macro(m) && !m.file_is_dir)
                    .unwrap_or(false);
                if can_args {
                    self.open_args_modal(mid, ctx);
                }
            }
            return true;
        }
        // ---- 磁贴命名弹窗优先处理 ----
        if id == ids::MACRO_NAME_EDIT {
            if let Some(mid) = self.macro_editing {
                self.open_name_modal(mid, ctx);
            }
            return true;
        }
        if self.name_modal.is_some() {
            if id == ids::PANEL_HIDE {
                return false; // 同参数弹窗：隐藏按钮不被弹窗拦截，未保存的名称草稿随面板关闭丢弃
            }
            if id == ids::MACRO_NAME_OK {
                self.confirm_name_modal(ctx);
            } else if id == ids::MACRO_NAME_CANCEL {
                self.cancel_name_modal(ctx);
            }
            return true;
        }
        // ---- 虚拟键盘弹窗优先处理 ----
        if id == ids::VK_CANCEL {
            if let Some(target) = self.vk_modal.take() {
                self.vk_mods = 0;
                self.nav.reset_base();
                self.nav.focus(match target {
                    RecordTarget::PanelKey => ids::SET_HOTKEY_PANEL_VK,
                    RecordTarget::MacroKey(_) if self.macro_modal.is_some() => ids::MACRO_MODAL_VK,
                    _ => ids::MACRO_MODAL_VK,
                });
            }
            ctx.request_repaint();
            return true;
        }
        if let Some(bi) = ids::dyn_off(id, ids::VK_MOD_BASE) {
            if self.vk_modal.is_some() && bi < VK_MOD_LABELS.len() {
                self.vk_mods ^= VK_MOD_LABELS[bi].1;
                ctx.request_repaint();
            }
            return true;
        }
        if let Some(ki) = ids::dyn_off(id, ids::VK_KEY_BASE) {
            if let Some(target) = self.vk_modal {
                if let Some((_, vk)) = vk_key_at(ki) {
                    self.apply_virtual_key(target, vk, ctx);
                }
            }
            return true;
        }
        if id == ids::MACRO_MODAL_VK {
            if let Some(idx) = self.macro_modal {
                self.open_vk_modal(RecordTarget::MacroKey(idx), ctx);
            }
            return true;
        }

        let modal_open = self.macro_modal.is_some()
            || self.macro_delay_modal.is_some()
            || self.macro_fps_modal.is_some();
        if self.vk_modal.is_some() {
            if id == ids::PANEL_HIDE {
                return false; // 虚拟键盘弹出时仍可用右上角按钮收起整个面板
            }
            return true;
        }

        // ---- 弹窗内控件优先 ----
        if id == ids::MACRO_MODAL_CANCEL {
            if let Some(idx) = self.macro_modal.take() {
                self.focus_action_row(idx);
            }
            if let Some((idx, _)) = self.macro_delay_modal.take() {
                self.focus_action_row(idx);
            }
            if let Some((idx, _)) = self.macro_fps_modal.take() {
                self.focus_action_row(idx);
            }
            ctx.request_repaint();
            return true;
        }
        // ---- 工具箱动作选择弹窗 ----
        if let Some(k) = ids::dyn_off(id, ids::MACRO_TOOL_OPT_BASE) {
            if let Some(idx) = self.macro_modal {
                if let Some(&(_, maybe_op)) = TOOL_OPS.get(k) {
                    let mut open_fps: Option<i32> = None;
                    let mut done = false;
                    match maybe_op {
                        Some(_) => done = true,
                        None => open_fps = Some(self.limiter.target_fps),
                    }
                    if let Some(mid) = self.macro_editing {
                        if let Some(m) = self.macro_store.get_mut(mid) {
                            if let Some(a) = m.actions.get_mut(idx) {
                                if let Some(fps) = open_fps {
                                    // 若原本就是「设置帧率」，用它当前的帧率做草稿；否则用当前锁帧目标。
                                    // 这里不写回动作：取消弹窗时保留原动作不变，点「确定」才写入 SetFps。
                                    let cur = match a {
                                        MacroAction::Toolbox {
                                            op: ToolOp::SetFps { fps },
                                        } => *fps,
                                        _ => fps,
                                    };
                                    open_fps = Some(clamp_fps_to_refresh(cur, self.display_hz));
                                } else if let Some(op) = maybe_op {
                                    *a = MacroAction::Toolbox { op };
                                }
                            }
                        }
                    }
                    self.macro_modal = None;
                    self.save_macros(ctx);
                    if let Some(fps) = open_fps {
                        self.macro_fps_modal = Some((idx, fps));
                        self.nav.reset_base();
                        self.nav.focus(ids::MACRO_FPS_OK);
                    } else if done {
                        self.focus_action_row(idx);
                    }
                }
            }
            ctx.request_repaint();
            return true;
        }
        // ---- 工具箱动作 · 帧率弹窗 ----
        if id == ids::MACRO_FPS_MINUS || id == ids::MACRO_FPS_PLUS {
            if let Some((idx, fps)) = self.macro_fps_modal {
                let next = if id == ids::MACRO_FPS_PLUS {
                    next_fps_preset(fps, self.display_hz)
                } else {
                    prev_fps_preset(fps, self.display_hz)
                };
                self.macro_fps_modal = Some((idx, clamp_fps_to_refresh(next, self.display_hz)));
            }
            ctx.request_repaint();
            return true;
        }
        if let Some(k) = ids::dyn_off(id, ids::MACRO_FPS_PRESET_BASE) {
            if let Some((idx, _)) = self.macro_fps_modal {
                if let Some(p) = macro_fps_presets(self.display_hz).get(k).copied() {
                    self.macro_fps_modal = Some((idx, clamp_fps_to_refresh(p, self.display_hz)));
                }
            }
            ctx.request_repaint();
            return true;
        }
        if id == ids::MACRO_FPS_OK {
            if let Some((idx, fps)) = self.macro_fps_modal.take() {
                let fps = clamp_fps_to_refresh(fps, self.display_hz);
                if let Some(mid) = self.macro_editing {
                    if let Some(m) = self.macro_store.get_mut(mid) {
                        if let Some(a) = m.actions.get_mut(idx) {
                            *a = MacroAction::Toolbox {
                                op: ToolOp::SetFps { fps },
                            };
                        }
                    }
                }
                self.save_macros(ctx);
                self.focus_action_row(idx);
            }
            ctx.request_repaint();
            return true;
        }
        if id == ids::MACRO_MODAL_CUSTOM {
            if let Some(idx) = self.macro_modal.take() {
                self.start_recording(RecordTarget::MacroKey(idx), ctx);
            }
            return true;
        }
        if id == ids::MACRO_DELAY_MINUS || id == ids::MACRO_DELAY_PLUS {
            if let Some((idx, ms)) = self.macro_delay_modal {
                let step = if id == ids::MACRO_DELAY_PLUS { 20 } else { -20 };
                let next = (ms as i32 + step).clamp(0, 2000) as u32;
                self.macro_delay_modal = Some((idx, next));
            }
            ctx.request_repaint();
            return true;
        }
        if id == ids::MACRO_DELAY_OK {
            if let Some((idx, ms)) = self.macro_delay_modal.take() {
                if let Some(mid) = self.macro_editing {
                    if let Some(m) = self.macro_store.get_mut(mid) {
                        if let Some(a) = m.actions.get_mut(idx) {
                            *a = MacroAction::Delay { ms };
                        }
                    }
                }
                self.save_macros(ctx);
                self.focus_action_row(idx);
            }
            return true;
        }
        if let Some(k) = ids::dyn_off(id, DELAY_PRESET_BASE) {
            if let Some((idx, _)) = self.macro_delay_modal {
                if let Some(ms) = DELAY_PRESETS.get(k) {
                    self.macro_delay_modal = Some((idx, *ms));
                }
            }
            ctx.request_repaint();
            return true;
        }
        if let Some(preset_i) = ids::dyn_off(id, ids::MACRO_PRESET_BASE) {
            if let Some(action_i) = self.macro_modal {
                if let Some((_, mods, vk)) = KEY_PRESETS.get(preset_i) {
                    if let Some(mid) = self.macro_editing {
                        if let Some(m) = self.macro_store.get_mut(mid) {
                            if let Some(a) = m.actions.get_mut(action_i) {
                                *a = MacroAction::Key { mods: *mods, vk: *vk };
                            }
                        }
                    }
                }
                self.macro_modal = None;
                self.save_macros(ctx);
                self.focus_action_row(action_i);
            }
            return true;
        }
        if let Some(opt) = ids::dyn_off(id, ids::MACRO_MOUSE_OPT_BASE) {
            if let Some(idx) = self.macro_modal {
                let act = match opt {
                    0 => MacroAction::Mouse { button: MouseButton::Left },
                    1 => MacroAction::Mouse { button: MouseButton::Right },
                    2 => MacroAction::Mouse { button: MouseButton::Middle },
                    3 => MacroAction::Wheel { delta: 120 },
                    4 => MacroAction::Wheel { delta: -120 },
                    5 => MacroAction::Mouse { button: MouseButton::X1 },
                    6 => MacroAction::Mouse { button: MouseButton::X2 },
                    _ => MacroAction::default(),
                };
                if let Some(mid) = self.macro_editing {
                    if let Some(m) = self.macro_store.get_mut(mid) {
                        if let Some(a) = m.actions.get_mut(idx) {
                            *a = act;
                        }
                    }
                }
                self.macro_modal = None;
                self.save_macros(ctx);
                self.focus_action_row(idx);
            }
            return true;
        }

        // 弹窗打开时，屏蔽底层磁贴页控件的操作
        if modal_open {
            return is_action_modal(id) || id >= ids::MACRO_TILE_BASE;
        }

        // ---- 列表 / 编辑器按钮 ----
        if id == ids::MACRO_ADD {
            self.macro_add_new(ctx);
            return true;
        }
        if id == ids::MACRO_ADD_FILE {
            self.macro_add_file(ctx);
            return true;
        }
        if id == ids::MACRO_ADD_FOLDER {
            self.macro_add_folder(ctx);
            return true;
        }
        if id == ids::MACRO_FILE_REPLACE {
            if let Some(mid) = self.macro_editing {
                let kind = self
                    .macro_store
                    .get(mid)
                    .filter(|m| macros::is_file_macro(m))
                    .map(|m| m.file_is_dir);
                if let Some(is_dir) = kind {
                    let picked = if is_dir {
                        self.pick_folder_guarded()
                    } else {
                        self.pick_file_guarded()
                    };
                    if let Some(path) = picked {
                        if let Some(m) = self.macro_store.get_mut(mid) {
                            m.file_path = path;
                            if is_dir {
                                m.file_is_dir = true;
                                m.file_args.clear();
                            }
                        }
                        self.save_macros(ctx);
                        self.nav.focus(ids::MACRO_FILE_REPLACE);
                        let title = self
                            .macro_store
                            .get(mid)
                            .map(macros::macro_title)
                            .unwrap_or_default();
                        self.toast(
                            format!(
                                "已更换{}：{}",
                                if is_dir { "文件夹" } else { "文件" },
                                title
                            ),
                            false,
                        );
                    }
                }
            }
            return true;
        }
        if id == ids::MACRO_EDIT_BACK {
            let prev_mid = self.macro_editing.take();
            self.macro_modal = None;
            self.macro_delay_modal = None;
            self.macro_fps_modal = None;
            self.args_modal = None;
            self.args_buf.clear();
            self.nav.reset_base();
            let f = match prev_mid {
                Some(mid) if self.macro_store.get(mid).is_some() => {
                    if self.macro_edit_mode {
                        ids::macro_edit(mid)
                    } else {
                        ids::macro_tile(mid)
                    }
                }
                _ => self.default_focus(Page::Macros),
            };
            self.nav.focus(f);
            ctx.request_repaint();
            return true;
        }
        if id == ids::MACRO_EXEC {
            if let Some(mid) = self.macro_editing {
                self.execute_macro_now(mid);
            }
            return true;
        }
        if id == ids::MACRO_ADD_ACTION_KEY
            || id == ids::MACRO_ADD_ACTION_MOUSE
            || id == ids::MACRO_ADD_ACTION_DELAY
            || id == ids::MACRO_ADD_ACTION_TOOL
        {
            let mut new_idx = None;
            if let Some(mid) = self.macro_editing {
                if let Some(m) = self.macro_store.get_mut(mid) {
                    if m.actions.len() < MAX_ACTIONS {
                        let a = if id == ids::MACRO_ADD_ACTION_KEY {
                            MacroAction::Key { mods: MOD_ALT, vk: 0x09 }
                        } else if id == ids::MACRO_ADD_ACTION_MOUSE {
                            MacroAction::Mouse { button: MouseButton::Left }
                        } else if id == ids::MACRO_ADD_ACTION_DELAY {
                            MacroAction::Delay { ms: 120 }
                        } else {
                            MacroAction::Toolbox { op: ToolOp::ToggleLimit }
                        };
                        m.actions.push(a);
                        new_idx = Some(m.actions.len() - 1);
                    }
                }
            }
            if let Some(idx) = new_idx {
                self.save_macros(ctx);
                if id == ids::MACRO_ADD_ACTION_DELAY {
                    self.macro_delay_modal = Some((idx, 120));
                    self.nav.reset_base();
                    self.nav.focus(ids::MACRO_DELAY_OK);
                } else {
                    self.macro_modal = Some(idx);
                    self.nav.reset_base();
                    self.nav.focus(if id == ids::MACRO_ADD_ACTION_KEY {
                        ids::macro_preset(0)
                    } else if id == ids::MACRO_ADD_ACTION_MOUSE {
                        ids::macro_mouse_opt(0)
                    } else {
                        ids::macro_tool_opt(0)
                    });
                }
            }
            ctx.request_repaint();
            return true;
        }

        // ---- 磁贴列表动态控件 ----
        if let Some(mid) = ids::dyn_off(id, ids::MACRO_TILE_BASE) {
            self.execute_macro_now(mid as u64);
            return true;
        }
        if let Some(mid) = ids::dyn_off(id, ids::MACRO_DEL_BASE) {
            let mid = mid as u64;
            let idx = self.macro_store.macros.iter().position(|m| m.id == mid);
            if self.macro_store.remove_macro(mid) {
                if self.macro_editing == Some(mid) {
                    self.macro_editing = None;
                }
                if self.macro_store.macros.is_empty() {
                    self.macro_edit_mode = false;
                }
                self.save_macros(ctx);
                let next = if self.macro_store.macros.is_empty() {
                    ids::MACRO_ADD
                } else {
                    let next_mid = idx
                        .map(|i| i.min(self.macro_store.macros.len().saturating_sub(1)))
                        .and_then(|i| self.macro_store.macros.get(i))
                        .map(|m| m.id)
                        .unwrap_or(self.macro_store.macros[0].id);
                    if self.macro_edit_mode {
                        ids::macro_edit(next_mid)
                    } else {
                        ids::macro_tile(next_mid)
                    }
                };
                self.nav.reset_base();
                self.nav.focus(next);
                self.toast("已删除磁贴", false);
            }
            return true;
        }
        if let Some(mid) = ids::dyn_off(id, ids::MACRO_EDIT_BASE) {
            let mid = mid as u64;
            if self.macro_store.get(mid).is_some() {
                self.macro_editing = Some(mid);
                self.macro_modal = None;
                self.macro_delay_modal = None;
                self.macro_fps_modal = None;
                self.args_modal = None;
                self.scroll_macro = 0.0;
                self.nav.reset_base();
                self.nav.focus(ids::MACRO_NAME_EDIT);
            }
            ctx.request_repaint();
            return true;
        }

        // ---- 编辑器动态控件 ----
        let Some(mid) = self.macro_editing else { return false };

        if let Some(idx) = ids::dyn_off(id, ids::MACRO_ACTION_ROW_BASE) {
            let act = self.macro_store.get(mid).and_then(|m| m.actions.get(idx)).cloned();
            match act {
                Some(MacroAction::Delay { ms }) => {
                    self.macro_delay_modal = Some((idx, ms));
                    self.nav.reset_base();
                    self.nav.focus(ids::MACRO_DELAY_OK);
                }
                Some(MacroAction::Toolbox { op: ToolOp::SetFps { fps } }) => {
                    self.macro_fps_modal = Some((idx, clamp_fps_to_refresh(fps, self.display_hz)));
                    self.nav.reset_base();
                    self.nav.focus(ids::MACRO_FPS_OK);
                }
                Some(MacroAction::Toolbox { .. }) => {
                    self.macro_modal = Some(idx);
                    self.nav.reset_base();
                    self.nav.focus(ids::macro_tool_opt(0));
                }
                Some(_) => {
                    self.macro_modal = Some(idx);
                    self.nav.reset_base();
                    let is_key = matches!(
                        self.macro_store.get(mid).and_then(|m| m.actions.get(idx)),
                        Some(MacroAction::Key { .. })
                    );
                    self.nav.focus(if is_key { ids::macro_preset(0) } else { ids::macro_mouse_opt(0) });
                }
                None => {}
            }
            ctx.request_repaint();
            return true;
        }
        if let Some(idx) = ids::dyn_off(id, ids::MACRO_ACTION_DEL_BASE) {
            let mut removed = false;
            if let Some(m) = self.macro_store.get_mut(mid) {
                if idx < m.actions.len() {
                    m.actions.remove(idx);
                    removed = true;
                }
            }
            if removed {
                self.macro_modal = None;
                self.macro_delay_modal = None;
                self.macro_fps_modal = None;
                self.save_macros(ctx);
                let n = self.macro_store.get(mid).map(|m| m.actions.len()).unwrap_or(0);
                if n > 0 {
                    self.focus_action_row(idx.min(n - 1));
                }
            }
            return true;
        }
        false
    }

    // ============================================================ 页面入口

    pub fn page_macros(&mut self, ui: &mut Ui, ctx: &Context, area: Rect) {
        // 列表 <-> 编辑页切换：轻量横向滑入（16ms 帧，仅 ~0.16s）
        let editing_now = self
            .macro_editing
            .map(|mid| self.macro_store.get(mid).is_some())
            .unwrap_or(false);
        if editing_now != self.last_macro_editing {
            self.last_macro_editing = editing_now;
            self.macro_view_anim = if animations_enabled() {
                Some((Instant::now(), if editing_now { 1.0 } else { -1.0 }))
            } else {
                None
            };
        }
        let mut view_dx = 0.0;
        if let Some((start, dir)) = self.macro_view_anim {
            let t = (start.elapsed().as_secs_f32() / 0.14).min(1.0);
            if t >= 1.0 {
                self.macro_view_anim = None;
            } else {
                view_dx = dir * (1.0 - ease_out_cubic(t)) * 16.0;
                ctx.request_repaint_after(Duration::from_millis(15));
            }
        }
        let view_area = if view_dx.abs() > 0.05 {
            area.translate(egui::vec2(view_dx, 0.0))
        } else {
            area
        };
        if let Some(mid) = self.macro_editing {
            if self.macro_store.get(mid).is_some() {
                self.draw_macro_editor(ui, ctx, view_area, mid);
            } else {
                self.macro_editing = None;
                self.draw_macro_list(ui, ctx, view_area);
            }
        } else {
            self.draw_macro_list(ui, ctx, view_area);
        }
        // 弹窗使用未偏移的 area
        if self.vk_modal.is_some() {
            self.draw_vk_modal(ui, ctx, area);
        } else {
            if self.macro_modal.is_some() {
                self.draw_action_modal(ui, ctx, area);
            }
            if self.macro_delay_modal.is_some() {
                self.draw_delay_modal(ui, ctx, area);
            }
            if self.macro_fps_modal.is_some() {
                self.draw_fps_modal(ui, ctx, area);
            }
        }
    }

    // ============================================================ 列表视图

    fn draw_macro_list(&mut self, ui: &mut Ui, ctx: &Context, area: Rect) {
        let p = ui.painter().clone();
        // 不画顶部标题行：直接就是主体内容
        let body = area;
        let cw = body.width();

        // 顶部三个入口：添加操作磁贴 / 添加文件磁贴 / 添加文件夹磁贴
        let bw = (cw - 16.0) / 3.0;
        let add_rect = Rect::from_min_size(Pos2::new(body.left(), body.top()), egui::vec2(bw, 40.0));
        let add_file_rect = Rect::from_min_size(Pos2::new(add_rect.right() + 8.0, body.top()), egui::vec2(bw, 40.0));
        let add_folder_rect = Rect::from_min_size(Pos2::new(add_file_rect.right() + 8.0, body.top()), egui::vec2(bw, 40.0));
        if button(ui, &p, &mut self.nav, ids::MACRO_ADD, add_rect, true, BtnKind::Primary, Some("plus"), "添加磁贴") {
            self.pending_actions.push(ids::MACRO_ADD);
        }
        if button(ui, &p, &mut self.nav, ids::MACRO_ADD_FILE, add_file_rect, true, BtnKind::Purple, Some("play"), "添加文件") {
            self.pending_actions.push(ids::MACRO_ADD_FILE);
        }
        if button(ui, &p, &mut self.nav, ids::MACRO_ADD_FOLDER, add_folder_rect, true, BtnKind::Purple, Some("folder"), "添加文件夹") {
            self.pending_actions.push(ids::MACRO_ADD_FOLDER);
        }

        // 右侧「编辑 / 完成」入口（触摸/鼠标也能进入编辑模式；手柄 Y 同效）
        let edit_mode = self.macro_edit_mode;
        let mode_rect = Rect::from_min_size(Pos2::new(body.right() - 88.0, body.top() + 48.0), egui::vec2(88.0, 30.0));
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::MACRO_EDIT_MODE,
            mode_rect,
            !self.macro_store.macros.is_empty(),
            if edit_mode { BtnKind::Amber } else { BtnKind::Ghost },
            Some("tune"),
            if edit_mode { "完成" } else { "编辑" },
        ) {
            self.pending_actions.push(ids::MACRO_EDIT_MODE);
        }

        let tiles_top = body.top() + 88.0;
        let view_bottom = area.bottom();
        let view_h = (view_bottom - tiles_top).max(10.0);
        let gap = 10.0;
        let tile_h = 118.0;
        let stride = tile_h + gap;
        let cols = 2.0;
        let content_w = cw - 6.0;
        let tile_w = (content_w - gap) / cols;
        let n = self.macro_store.macros.len();
        let rows = ((n as f32) / cols).ceil();
        let total_h = (rows * stride - gap).max(0.0);
        let max_scroll = (total_h - view_h).max(0.0);

        let track = Rect::from_min_max(
            Pos2::new(area.right() - 6.0, tiles_top),
            Pos2::new(area.right(), view_bottom),
        );
        let viewport = Rect::from_min_max(
            Pos2::new(body.left(), tiles_top),
            Pos2::new(area.right(), view_bottom),
        );
        // 焦点磁贴仅在焦点变化时滚入可见区域
        if self.list_scroll.focus_changed(SCROLL_MACRO, self.nav.current()) {
            if let Some(cur) = self.nav.current() {
                for base in [ids::MACRO_TILE_BASE, ids::MACRO_DEL_BASE, ids::MACRO_EDIT_BASE] {
                    if let Some(mid) = ids::dyn_off(cur, base) {
                        if let Some(idx) = self.macro_store.macros.iter().position(|m| m.id == mid as u64) {
                            let row = (idx / 2) as f32;
                            let top = row * stride;
                            if top < self.scroll_macro {
                                self.scroll_macro = top;
                            }
                            if top + tile_h > self.scroll_macro + view_h {
                                self.scroll_macro = top + tile_h - view_h;
                            }
                        }
                    }
                }
            }
        }
        let scroll_enabled = self.macro_modal.is_none()
            && self.macro_delay_modal.is_none()
            && self.macro_fps_modal.is_none()
            && self.vk_modal.is_none()
            && self.args_modal.is_none()
            && self.recording.is_none();
        scroll_begin(
            ui,
            &mut self.list_scroll,
            SCROLL_MACRO,
            viewport,
            track,
            &mut self.scroll_macro,
            view_h,
            total_h,
            scroll_enabled,
        );
        self.scroll_macro = self.scroll_macro.clamp(0.0, max_scroll);
        let blocked = self.list_scroll.click_blocked(SCROLL_MACRO);
        let pointer = ui.ctx().pointer_hover_pos();

        if n == 0 {
            let empty = Rect::from_min_size(Pos2::new(body.left(), tiles_top), egui::vec2(content_w, 132.0));
            panel_card(&p, empty, CARD, BORDER);
            draw_icon(&p, "bolt", Pos2::new(empty.center().x, empty.top() + 42.0), 14.0, TEXT3, 1.9);
            p.text(Pos2::new(empty.center().x, empty.top() + 88.0), Align2::CENTER_CENTER, "还没有磁贴", bold(13.5), TEXT2);
        } else {
            let clip_rect = Rect::from_min_max(Pos2::new(area.left() - 2.0, tiles_top - 4.0), Pos2::new(area.right() + 2.0, view_bottom + 4.0));
            let clipped = p.with_clip_rect(clip_rect);
            let prev_clip = ui.clip_rect();
            ui.set_clip_rect(prev_clip.intersect(viewport));
            let snapshot = self.macro_store.macros.clone();
            for (i, m) in snapshot.iter().enumerate() {
                let col = (i % 2) as f32;
                let row = (i / 2) as f32;
                let top = tiles_top + row * stride - self.scroll_macro;
                let rr = Rect::from_min_size(Pos2::new(body.left() + col * (tile_w + gap), top), egui::vec2(tile_w, tile_h));
                if rr.bottom() < tiles_top - 8.0 || rr.top() > view_bottom + 8.0 {
                    continue;
                }
                let hover_in_view = pointer
                    .map(|pos| rr.contains(pos) && pos.y >= tiles_top && pos.y <= view_bottom)
                    .unwrap_or(false);

                let main_id = ids::macro_tile(m.id);
                let del_id = ids::macro_del(m.id);
                let edit_id = ids::macro_edit(m.id);
                let is_file = macros::is_file_macro(m);
                let file_icon = if m.file_is_dir { "folder" } else { "play" };
                let title = macros::macro_title(m);

                // 编辑模式：磁贴变成 上方「编辑」/ 下方「删除」两个大按钮，避免误触执行
                if edit_mode {
                    let child_focused = self
                        .nav
                        .current()
                        .map(|c| c == edit_id || c == del_id)
                        .unwrap_or(false);
                    let border = if child_focused {
                        FOCUS_BORDER
                    } else if hover_in_view {
                        BORDER_LIGHT
                    } else {
                        BORDER
                    };
                    clipped.rect(rr, Rounding::same(11.0), CARD2, Stroke::new(1.0_f32, border));

                    // 顶部小标题，标明这个磁贴是哪个
                    draw_icon(
                        &clipped,
                        if is_file { file_icon } else { "bolt" },
                        Pos2::new(rr.left() + 16.0, rr.top() + 13.5),
                        5.2,
                        if is_file { PURPLE } else { BLUE },
                        1.6,
                    );
                    text_elided(
                        &clipped,
                        Pos2::new(rr.left() + 27.0, rr.top() + 13.5),
                        Align2::LEFT_CENTER,
                        &title,
                        bold(10.3),
                        TEXT2,
                        (rr.width() - 39.0).max(30.0),
                    );

                    let bx = rr.left() + 6.0;
                    let bw_tile = rr.width() - 12.0;
                    let edit_rect = Rect::from_min_size(Pos2::new(bx, rr.top() + 25.0), egui::vec2(bw_tile, 40.0));
                    let del_rect = Rect::from_min_size(Pos2::new(bx, rr.top() + 69.0), egui::vec2(bw_tile, 40.0));
                    if button(
                        ui,
                        &clipped,
                        &mut self.nav,
                        edit_id,
                        edit_rect,
                        true,
                        BtnKind::Soft,
                        Some("tune"),
                        "编辑",
                    ) && !blocked
                    {
                        self.pending_actions.push(edit_id);
                    }
                    if button(
                        ui,
                        &clipped,
                        &mut self.nav,
                        del_id,
                        del_rect,
                        true,
                        BtnKind::Danger,
                        Some("minus"),
                        "删除",
                    ) && !blocked
                    {
                        self.pending_actions.push(del_id);
                    }
                    continue;
                }

                let resp = ui.interact(rr, Id::new(main_id), Sense::click());
                let focused = self.nav.register(main_id, rr);
                let hovered = hover_in_view && resp.hovered();
                if resp.clicked() && !blocked {
                    self.nav.focus(main_id);
                    self.pending_actions.push(main_id);
                }

                let fill = if hovered || focused { CARD_HOVER } else { CARD2 };
                let border = if focused {
                    FOCUS_BORDER
                } else if hovered {
                    BORDER_LIGHT
                } else {
                    BORDER
                };
                clipped.rect(rr, Rounding::same(11.0), fill, Stroke::new(1.0_f32, border));

                // 左上图标块 + 标题（文件磁贴显示文件名）
                let it = Rect::from_min_size(Pos2::new(rr.left() + 12.0, rr.top() + 12.0), egui::vec2(34.0, 34.0));
                clipped.rect_filled(it, Rounding::same(9.0), if is_file { PURPLE_BG } else { BLUE_BG });
                draw_icon(
                    &clipped,
                    if is_file { file_icon } else { "bolt" },
                    it.center(),
                    8.6,
                    if is_file { PURPLE } else { BLUE },
                    1.8,
                );
                text_elided(
                    &clipped,
                    Pos2::new(rr.left() + 54.0, rr.top() + 29.0),
                    Align2::LEFT_CENTER,
                    &title,
                    bold(13.0),
                    TEXT,
                    rr.width() - 54.0 - 12.0,
                );

                // 自定义名称时，副行展示默认组合 / 文件名；未命名时标题本身就是默认内容
                let has_custom = !m.name.trim().is_empty();
                if has_custom {
                    let sub = if is_file {
                        crate::native::file_name_of(&m.file_path)
                    } else {
                        let pick = m
                            .actions
                            .iter()
                            .find(|a| !matches!(a, MacroAction::Delay { .. }))
                            .or_else(|| m.actions.first());
                        pick.map(macros::action_text).unwrap_or_else(|| "点击执行".to_string())
                    };
                    if !sub.is_empty() {
                        text_elided(
                            &clipped,
                            Pos2::new(rr.left() + 13.0, rr.top() + 78.0),
                            Align2::LEFT_CENTER,
                            &sub,
                            prop(11.0),
                            TEXT2,
                            rr.width() - 26.0,
                        );
                    }
                }

                focus_ring(ui, &clipped, main_id, rr, 11.0, focused);
            }
            ui.set_clip_rect(prev_clip);
        }
        scroll_draw(
            &p,
            &self.list_scroll,
            SCROLL_MACRO,
            track,
            self.scroll_macro,
            view_h,
            total_h,
        );
        let _ = ctx;
    }

    // ============================================================ 编辑视图

    fn draw_macro_editor(&mut self, ui: &mut Ui, ctx: &Context, area: Rect, mid: u64) {
        let p = ui.painter().clone();
        let cw = area.width();
        let Some(m) = self.macro_store.get(mid).cloned() else { return };
        if macros::is_file_macro(&m) {
            self.draw_file_editor(ui, ctx, area, &m);
            return;
        }

        // ---- 顶部返回条 ----
        let back_rect = Rect::from_min_size(Pos2::new(area.left(), area.top() + 1.0), egui::vec2(82.0, 36.0));
        if button(ui, &p, &mut self.nav, ids::MACRO_EDIT_BACK, back_rect, true, BtnKind::Ghost, Some("chevron_left"), "返回") {
            self.pending_actions.push(ids::MACRO_EDIT_BACK);
        }
        p.text(Pos2::new(area.left() + 94.0, area.top() + 19.5), Align2::LEFT_CENTER, "编辑磁贴", bold(15.0), TEXT);

        // ---- 名称卡片（留空则默认显示组合键） ----
        let name_rect = Rect::from_min_size(Pos2::new(area.left(), area.top() + 46.0), egui::vec2(cw, 68.0));
        let name_bottom = self.draw_name_card(ui, &p, name_rect, &m);

        // ---- 执行操作 ----
        p.text(Pos2::new(area.left() + 2.0, name_bottom + 18.0), Align2::LEFT_CENTER, "执行操作", bold(12.0), TEXT2);
        let rows_top = name_bottom + 30.0;
        // 按可用高度自适应行距（720p 逻辑高度下用 56，矮屏自动收紧，避免底部按钮被挤出）
        let rows_avail = (area.bottom() - rows_top - 110.0).max(160.0);
        let stride = (rows_avail / MAX_ACTIONS as f32).clamp(40.0, 56.0);
        let row_h = stride - 6.0;
        for (i, a) in m.actions.iter().enumerate().take(MAX_ACTIONS) {
            let rr = Rect::from_min_size(Pos2::new(area.left(), rows_top + i as f32 * stride), egui::vec2(cw, row_h));
            let row_id = ids::macro_action_row(i);
            let del_id = ids::macro_action_del(i);
            let resp = ui.interact(rr, Id::new(row_id), Sense::click());
            let focused = self.nav.register(row_id, rr);
            let del_rect = Rect::from_center_size(Pos2::new(rr.right() - 24.0, rr.center().y), egui::vec2(32.0, 32.0));
            let pointer = ui.ctx().pointer_hover_pos();
            let hovered = resp.hovered();
            if resp.clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    if del_rect.contains(pos) {
                        self.nav.focus(del_id);
                        self.pending_actions.push(del_id);
                    } else {
                        self.nav.focus(row_id);
                        self.pending_actions.push(row_id);
                    }
                }
            }

            let hover_t = anim_bool(ui.ctx(), Id::new(("macro_row_hover", row_id)), hovered, 0.1);
            let fill = mix(CARD2, CARD_HOVER, hover_t);
            let border = if focused { FOCUS_BORDER } else { alpha(mix(BORDER, BORDER_LIGHT, hover_t), 255) };
            p.rect(rr, Rounding::same(10.0), fill, Stroke::new(1.0_f32, border));

            let (icon, color, bg) = action_visual(a);
            let it = Rect::from_center_size(Pos2::new(rr.left() + 26.0, rr.center().y), egui::vec2(34.0, 34.0));
            p.rect_filled(it, Rounding::same(9.0), bg);
            draw_icon(&p, icon, it.center(), 7.8, color, 1.75);

            let line = format!("{} · {}", macros::action_kind_label(a), macros::action_text(a));
            text_elided(
                &p,
                Pos2::new(rr.left() + 50.0, rr.center().y),
                Align2::LEFT_CENTER,
                &line,
                bold(13.0),
                TEXT,
                rr.width() - 50.0 - 46.0,
            );

            // 右侧「−」删除操作
            let dresp = ui.interact(del_rect, Id::new(del_id), Sense::click());
            let dfocus = self.nav.register(del_id, del_rect);
            let dhover = pointer.map(|pos| del_rect.contains(pos)).unwrap_or(false);
            if dhover || dfocus {
                p.rect_filled(del_rect, Rounding::same(8.0), if dhover { RED_BG } else { CARD3 });
            }
            draw_icon(&p, "minus", del_rect.center(), 6.6, if dhover || dfocus { RED } else { TEXT3 }, 2.1);
            if dresp.clicked() {
                self.nav.focus(del_id);
                self.pending_actions.push(del_id);
            }
            focus_ring(ui, &p, row_id, rr, 10.0, focused);
            focus_ring(ui, &p, del_id, del_rect, 8.0, dfocus);
        }

        // ---- 添加操作（4 个小按钮，固定在第 5 行下方） ----
        let add_y = rows_top + (MAX_ACTIONS as f32) * stride;
        let aw = (cw - 18.0) / 4.0;
        let full = m.actions.len() >= MAX_ACTIONS;
        let add_items: [(u64, &str, &str); 4] = [
            (ids::MACRO_ADD_ACTION_KEY, "plus", "键盘"),
            (ids::MACRO_ADD_ACTION_MOUSE, "plus", "鼠标"),
            (ids::MACRO_ADD_ACTION_DELAY, "plus", "延迟"),
            (ids::MACRO_ADD_ACTION_TOOL, "gear", "工具"),
        ];
        for (i, (aid, ic, label)) in add_items.iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(area.left() + i as f32 * (aw + 6.0), add_y), egui::vec2(aw, 40.0));
            if button(ui, &p, &mut self.nav, *aid, r, !full, BtnKind::Ghost, Some(ic), label) {
                self.pending_actions.push(*aid);
            }
        }

        // ---- 立即执行 ----
        let exec_y = add_y + 48.0;
        let exec_h = (area.bottom() - exec_y - 4.0).clamp(42.0, 48.0);
        let exec_rect = Rect::from_min_size(Pos2::new(area.left(), exec_y), egui::vec2(cw, exec_h));
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::MACRO_EXEC,
            exec_rect,
            !m.actions.is_empty(),
            BtnKind::Primary,
            Some("play"),
            "立即执行此磁贴",
        ) {
            self.pending_actions.push(ids::MACRO_EXEC);
        }
        let _ = ctx;
    }

    /// 名称卡片：点击整行弹出命名输入框；未填写时显示默认组合键 / 文件名。
    fn draw_name_card(&mut self, ui: &Ui, p: &egui::Painter, card: Rect, m: &crate::macros::Macro) -> f32 {
        panel_card(p, card, CARD2, BORDER);
        p.text(
            Pos2::new(card.left() + 14.0, card.center().y),
            Align2::LEFT_CENTER,
            "名称",
            bold(12.0),
            TEXT3,
        );
        let vr = Rect::from_min_size(
            Pos2::new(card.left() + 62.0, card.top() + 12.0),
            egui::vec2(card.width() - 62.0 - 12.0, 44.0),
        );
        let id = ids::MACRO_NAME_EDIT;
        let resp = ui.interact(vr, Id::new(id), Sense::click());
        let focused = self.nav.register(id, vr);
        let hovered = resp.hovered();
        let hover_t = anim_bool(ui.ctx(), Id::new(("name_edit_hover", id)), hovered, 0.10);
        let fill = mix(CARD3, CARD_HOVER, hover_t);
        let border = if focused {
            FOCUS_BORDER
        } else {
            mix(BORDER_LIGHT, FOCUS_BORDER, hover_t * 0.55)
        };
        p.rect(vr, Rounding::same(9.0), fill, Stroke::new(1.0_f32, border));
        let is_default = m.name.trim().is_empty();
        let txt = if is_default {
            format!("默认 · {}", macros::macro_title(m))
        } else {
            m.name.trim().to_string()
        };
        draw_icon(
            p,
            "tune",
            Pos2::new(vr.left() + 19.0, vr.center().y),
            7.4,
            if is_default { TEXT3 } else { BLUE },
            1.8,
        );
        text_elided(
            p,
            Pos2::new(vr.left() + 35.0, vr.center().y),
            Align2::LEFT_CENTER,
            &txt,
            if is_default { prop(12.4) } else { bold(13.4) },
            if is_default { TEXT2 } else { TEXT },
            vr.width() - 46.0,
        );
        if resp.clicked() {
            self.nav.focus(id);
            self.pending_actions.push(id);
        }
        focus_ring(ui, p, id, vr, 9.0, focused);
        card.bottom()
    }

    /// 文件 / 文件夹磁贴编辑页：名称 + 路径 + 启动参数（仅文件）+ 重新选择 / 立即打开。
    fn draw_file_editor(&mut self, ui: &mut Ui, ctx: &Context, area: Rect, m: &crate::macros::Macro) {
        let p = ui.painter().clone();
        let cw = area.width();
        let _ = ctx;
        let is_dir = m.file_is_dir;

        // ---- 顶部返回条 ----
        let back_rect = Rect::from_min_size(Pos2::new(area.left(), area.top() + 1.0), egui::vec2(82.0, 36.0));
        if button(ui, &p, &mut self.nav, ids::MACRO_EDIT_BACK, back_rect, true, BtnKind::Ghost, Some("chevron_left"), "返回") {
            self.pending_actions.push(ids::MACRO_EDIT_BACK);
        }
        p.text(
            Pos2::new(area.left() + 94.0, area.top() + 19.5),
            Align2::LEFT_CENTER,
            if is_dir { "编辑文件夹磁贴" } else { "编辑文件磁贴" },
            bold(15.0),
            TEXT,
        );

        let name_rect = Rect::from_min_size(Pos2::new(area.left(), area.top() + 46.0), egui::vec2(cw, 68.0));
        let name_bottom = self.draw_name_card(ui, &p, name_rect, m);

        // ---- 文件 / 文件夹卡片 ----
        let card_h = if is_dir { 218.0 } else { 276.0 };
        let card = Rect::from_min_size(Pos2::new(area.left(), name_bottom + 10.0), egui::vec2(cw, card_h));
        panel_card(&p, card, CARD2, alpha(PURPLE, 150));
        let it = Rect::from_min_size(Pos2::new(card.left() + 14.0, card.top() + 16.0), egui::vec2(52.0, 52.0));
        p.rect_filled(it, Rounding::same(12.0), PURPLE_BG);
        draw_icon(&p, if is_dir { "folder" } else { "play" }, it.center(), 13.0, PURPLE, 2.0);

        let title = macros::macro_title(m);
        text_elided(
            &p,
            Pos2::new(card.left() + 80.0, card.top() + 31.0),
            Align2::LEFT_CENTER,
            &title,
            bold(13.5),
            TEXT,
            cw - 80.0 - 16.0,
        );
        let file_name = crate::native::file_name_of(&m.file_path);
        text_elided(
            &p,
            Pos2::new(card.left() + 80.0, card.top() + 54.0),
            Align2::LEFT_CENTER,
            &file_name,
            prop(10.6),
            TEXT2,
            cw - 80.0 - 16.0,
        );
        let path_h = if is_dir { 62.0 } else { 52.0 };
        let path_box = Rect::from_min_size(Pos2::new(card.left() + 14.0, card.top() + 80.0), egui::vec2(cw - 28.0, path_h));
        p.rect(path_box, Rounding::same(8.0), CARD, Stroke::new(1.0_f32, BORDER));
        let path_painter = p.with_clip_rect(path_box.shrink(6.0));
        let galley = path_painter.layout(m.file_path.clone(), prop(10.5), TEXT2, path_box.width() - 16.0);
        path_painter.galley(path_box.left_top() + egui::vec2(8.0, 8.0), galley, TEXT2);

        let rep_top = card.bottom() - 54.0;
        if !is_dir {
            // ---- 启动参数（可选，点击弹出输入框） ----
            let args_rect = Rect::from_min_size(
                Pos2::new(card.left() + 14.0, card.top() + 140.0),
                egui::vec2(cw - 28.0, 44.0),
            );
            let args_id = ids::MACRO_ARGS_EDIT;
            let resp = ui.interact(args_rect, Id::new(args_id), Sense::click());
            let focused = self.nav.register(args_id, args_rect);
            let hovered = resp.hovered();
            let hover_t = anim_bool(ui.ctx(), Id::new("macro_args_hover"), hovered, 0.10);
            let fill = mix(CARD3, CARD_HOVER, hover_t);
            let border = if focused { FOCUS_BORDER } else { mix(BORDER_LIGHT, FOCUS_BORDER, hover_t * 0.5) };
            p.rect(args_rect, Rounding::same(8.0), fill, Stroke::new(1.0_f32, border));
            p.text(
                Pos2::new(args_rect.left() + 12.0, args_rect.center().y),
                Align2::LEFT_CENTER,
                "启动参数",
                bold(11.6),
                TEXT2,
            );
            let args_trim = m.file_args.trim();
            let (args_txt, args_col, args_font) = if args_trim.is_empty() {
                ("未设置（点击填写）".to_string(), TEXT3, prop(11.0))
            } else {
                (args_trim.to_string(), TEXT, prop(11.2))
            };
            text_elided(
                &p,
                Pos2::new(args_rect.left() + 76.0, args_rect.center().y),
                Align2::LEFT_CENTER,
                &args_txt,
                args_font,
                args_col,
                args_rect.width() - 76.0 - 30.0,
            );
            draw_icon(
                &p,
                "chevron_right",
                Pos2::new(args_rect.right() - 15.0, args_rect.center().y),
                5.4,
                TEXT3,
                1.8,
            );
            if resp.clicked() {
                self.nav.focus(args_id);
                self.pending_actions.push(args_id);
            }
            focus_ring(ui, &p, args_id, args_rect, 8.0, focused);
        }

        let rep_rect = Rect::from_min_size(Pos2::new(card.left() + 14.0, rep_top), egui::vec2(cw - 28.0, 42.0));
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::MACRO_FILE_REPLACE,
            rep_rect,
            true,
            BtnKind::Soft,
            Some("folder"),
            if is_dir { "重新选择文件夹" } else { "重新选择文件" },
        ) {
            self.pending_actions.push(ids::MACRO_FILE_REPLACE);
        }

        // ---- 立即打开 ----
        let exec_rect = Rect::from_min_size(Pos2::new(area.left(), area.bottom() - 48.0), egui::vec2(cw, 46.0));
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::MACRO_EXEC,
            exec_rect,
            true,
            BtnKind::Primary,
            Some("play"),
            if is_dir { "立即打开文件夹" } else { "立即打开文件" },
        ) {
            self.pending_actions.push(ids::MACRO_EXEC);
        }
    }

    // ============================================================ 磁贴命名弹窗

    pub(super) fn open_name_modal(&mut self, mid: u64, ctx: &Context) {
        let Some(m) = self.macro_store.get(mid) else { return };
        self.name_buf = m.name.clone();
        self.name_modal = Some(mid);
        self.name_focus_pending = true;
        ctx.memory_mut(|m| {
            m.request_focus(egui::Id::new("macro_name_edit"));
        });
        ctx.request_repaint();
    }

    pub(super) fn confirm_name_modal(&mut self, ctx: &Context) {
        self.native_input.blur();
        let Some(mid) = self.name_modal.take() else { return };
        self.name_focus_pending = false;
        ctx.memory_mut(|m| {
            m.surrender_focus(egui::Id::new("macro_name_edit"));
        });
        let name: String = self.name_buf.trim().chars().take(24).collect();
        self.name_buf.clear();
        if let Some(m) = self.macro_store.get_mut(mid) {
            m.name = name.clone();
        }
        self.save_macros(ctx);
        self.nav.reset_base();
        self.nav.focus(ids::MACRO_NAME_EDIT);
        if name.is_empty() {
            self.toast("已使用默认名称", false);
        } else {
            self.toast(format!("已命名为：{}", name), false);
        }
        ctx.request_repaint();
    }

    pub(super) fn cancel_name_modal(&mut self, ctx: &Context) {
        self.native_input.blur();
        if self.name_modal.take().is_none() {
            return;
        }
        self.name_focus_pending = false;
        self.name_buf.clear();
        ctx.memory_mut(|m| {
            m.surrender_focus(egui::Id::new("macro_name_edit"));
        });
        self.nav.reset_base();
        self.nav.focus(ids::MACRO_NAME_EDIT);
        ctx.request_repaint();
    }

    pub(super) fn draw_name_modal(&mut self, _ui: &mut Ui, ctx: &Context, area: Rect) {
        if self.name_modal.is_none() {
            return;
        }
        let cw = (area.width() - 24.0).max(260.0);
        let card_h = 196.0;
        let t = if animations_enabled() && self.modal_kind == 5 {
            ease_out_cubic((self.modal_open_at.elapsed().as_secs_f32() / 0.14).min(1.0))
        } else {
            1.0
        };
        if t < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        let card = Rect::from_center_size(
            area.center() + egui::vec2(0.0, (1.0 - t) * 16.0),
            egui::vec2(cw, card_h),
        );
        let mut buf = std::mem::take(&mut self.name_buf);
        self.name_focus_pending = false;
        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;
        let native = &mut self.native_input;
        egui::Area::new(Id::new("macro_name_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(area, Rounding::ZERO, Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8));
                let _ = ui.interact(area, Id::new(0x3AFF_FFF2u64), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(BLUE, 190)));

                p.text(
                    Pos2::new(card.left() + 18.0, card.top() + 29.0),
                    Align2::LEFT_CENTER,
                    "磁贴名称",
                    bold(15.5),
                    TEXT,
                );

                let edit_rect = Rect::from_min_size(
                    Pos2::new(card.left() + 18.0, card.top() + 52.0),
                    egui::vec2(cw - 36.0, 50.0),
                );
                p.rect(edit_rect, Rounding::same(10.0), CARD3, Stroke::new(1.0_f32, BORDER_LIGHT));
                let editing = native.field(
                    ui,
                    0x5F00_0010,
                    edit_rect,
                    &mut buf,
                    "留空：默认显示组合键",
                    super::native_input::FieldOpts::normal(24, 13.0),
                );
                if editing {
                    p.rect(edit_rect, Rounding::same(10.0), Color32::TRANSPARENT, Stroke::new(1.4_f32, BLUE));
                } else {
                    super::native_input::paint_field_text(
                        &p,
                        Rect::from_min_max(
                            Pos2::new(edit_rect.left() + 12.0, edit_rect.top() + 1.0),
                            Pos2::new(edit_rect.right() - 12.0, edit_rect.bottom() - 1.0),
                        ),
                        &buf,
                        "留空：默认显示组合键",
                        false,
                        prop(13.0),
                        TEXT,
                        TEXT3,
                    );
                }

                let bw = (cw - 36.0 - 8.0) / 2.0;
                let btn_y = card.top() + 124.0;
                let cancel = Rect::from_min_size(Pos2::new(card.left() + 18.0, btn_y), egui::vec2(bw, 46.0));
                let ok = Rect::from_min_size(Pos2::new(cancel.right() + 8.0, btn_y), egui::vec2(bw, 46.0));
                if button(ui, &p, nav, ids::MACRO_NAME_CANCEL, cancel, true, BtnKind::Ghost, None, "取消") {
                    clicks.push(ids::MACRO_NAME_CANCEL);
                }
                if button(ui, &p, nav, ids::MACRO_NAME_OK, ok, true, BtnKind::Primary, Some("check"), "保存") {
                    clicks.push(ids::MACRO_NAME_OK);
                }
            });
        self.name_buf = buf;
        for cid in clicks {
            self.handle_macro_action(cid, ctx);
        }
    }

    // ============================================================ 动作选择弹窗（键盘 / 鼠标）

    fn draw_action_modal(&mut self, ui: &mut Ui, ctx: &Context, area: Rect) {
        let Some(idx) = self.macro_modal else { return };
        let Some(mid) = self.macro_editing else { return };
        let Some(action) = self.macro_store.get(mid).and_then(|m| m.actions.get(idx)).cloned() else {
            self.macro_modal = None;
            return;
        };
        let is_key = matches!(action, MacroAction::Key { .. });
        let is_tool = matches!(action, MacroAction::Toolbox { .. });
        let cw = (area.width() - 24.0).max(260.0);
        let card_h = if is_key { 398.0 } else if is_tool { 356.0 } else { 312.0 };
        let t = if animations_enabled() && self.modal_kind == 1 {
            ease_out_cubic((self.modal_open_at.elapsed().as_secs_f32() / 0.14).min(1.0))
        } else {
            1.0
        };
        if t < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        let card = Rect::from_center_size(
            area.center() + egui::vec2(0.0, (1.0 - t) * 16.0),
            egui::vec2(cw, card_h),
        );

        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;
        Area::new(Id::new("macro_action_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(area, Rounding::ZERO, Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8));
                // 吃掉底层点击
                let _ = ui.interact(area, Id::new(0x3AFF_FFF0), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(BLUE, 190)));

                if is_key {
                    p.text(Pos2::new(card.left() + 18.0, card.top() + 30.0), Align2::LEFT_CENTER, "键盘操作", bold(15.0), TEXT);
                    let cols = 2.0;
                    let gap = 8.0;
                    let bw = (cw - 36.0 - gap) / cols;
                    let bh = 38.0;
                    let mut y = card.top() + 54.0;
                    for (i, (label, _, _)) in KEY_PRESETS.iter().enumerate() {
                        let col = (i % 2) as f32;
                        if i % 2 == 0 && i > 0 {
                            y += bh + 7.0;
                        }
                        let r = Rect::from_min_size(Pos2::new(card.left() + 18.0 + col * (bw + gap), y), egui::vec2(bw, bh));
                        if chip(ui, &p, nav, ids::macro_preset(i), r, label, false, BLUE) {
                            clicks.push(ids::macro_preset(i));
                        }
                    }
                    let half_w = (cw - 36.0 - 8.0) / 2.0;
                    let custom = Rect::from_min_size(Pos2::new(card.left() + 18.0, card.top() + 292.0), egui::vec2(half_w, 42.0));
                    let vk_btn = Rect::from_min_size(Pos2::new(custom.right() + 8.0, card.top() + 292.0), egui::vec2(half_w, 42.0));
                    if button(ui, &p, nav, ids::MACRO_MODAL_CUSTOM, custom, true, BtnKind::Soft, Some("bolt"), "录制") {
                        clicks.push(ids::MACRO_MODAL_CUSTOM);
                    }
                    if button(ui, &p, nav, ids::MACRO_MODAL_VK, vk_btn, true, BtnKind::Primary, Some("tune"), "虚拟键盘") {
                        clicks.push(ids::MACRO_MODAL_VK);
                    }
                    let cancel = Rect::from_min_size(Pos2::new(card.left() + 18.0, card.top() + 344.0), egui::vec2(cw - 36.0, 38.0));
                    if button(ui, &p, nav, ids::MACRO_MODAL_CANCEL, cancel, true, BtnKind::Ghost, None, "取消") {
                        clicks.push(ids::MACRO_MODAL_CANCEL);
                    }
                } else if is_tool {
                    p.text(Pos2::new(card.left() + 18.0, card.top() + 30.0), Align2::LEFT_CENTER, "工具箱动作", bold(15.0), TEXT);
                    let cols = 2.0;
                    let gap = 8.0;
                    let bw = (cw - 36.0 - gap) / cols;
                    let bh = 40.0;
                    let mut y = card.top() + 54.0;
                    for (i, (label, _)) in TOOL_OPS.iter().enumerate() {
                        let col = (i % 2) as f32;
                        if i % 2 == 0 && i > 0 {
                            y += bh + 7.0;
                        }
                        let r = Rect::from_min_size(Pos2::new(card.left() + 18.0 + col * (bw + gap), y), egui::vec2(bw, bh));
                        if chip(ui, &p, nav, ids::macro_tool_opt(i), r, label, false, GREEN) {
                            clicks.push(ids::macro_tool_opt(i));
                        }
                    }
                    let cancel = Rect::from_min_size(Pos2::new(card.left() + 18.0, card.top() + card_h - 52.0), egui::vec2(cw - 36.0, 38.0));
                    if button(ui, &p, nav, ids::MACRO_MODAL_CANCEL, cancel, true, BtnKind::Ghost, None, "取消") {
                        clicks.push(ids::MACRO_MODAL_CANCEL);
                    }
                } else {
                    p.text(Pos2::new(card.left() + 18.0, card.top() + 30.0), Align2::LEFT_CENTER, "鼠标操作", bold(15.0), TEXT);
                    let opts = ["鼠标左键", "鼠标右键", "鼠标中键", "滚轮向上", "滚轮向下", "侧键4（后退）", "侧键5（前进）"];
                    let cols = 2.0;
                    let gap = 8.0;
                    let bw = (cw - 36.0 - gap) / cols;
                    let bh = 40.0;
                    let mut y = card.top() + 54.0;
                    for (i, label) in opts.iter().enumerate() {
                        let col = (i % 2) as f32;
                        if i % 2 == 0 && i > 0 {
                            y += bh + 7.0;
                        }
                        let r = Rect::from_min_size(Pos2::new(card.left() + 18.0 + col * (bw + gap), y), egui::vec2(bw, bh));
                        if chip(ui, &p, nav, ids::macro_mouse_opt(i), r, label, false, PURPLE) {
                            clicks.push(ids::macro_mouse_opt(i));
                        }
                    }
                    let cancel = Rect::from_min_size(Pos2::new(card.left() + 18.0, card.top() + card_h - 56.0), egui::vec2(cw - 36.0, 38.0));
                    if button(ui, &p, nav, ids::MACRO_MODAL_CANCEL, cancel, true, BtnKind::Ghost, None, "取消") {
                        clicks.push(ids::MACRO_MODAL_CANCEL);
                    }
                }
            });
        for cid in clicks {
            self.handle_macro_action(cid, ctx);
        }
        let _ = ui;
    }

    // ============================================================ 虚拟键盘弹窗

    pub(super) fn draw_vk_modal(&mut self, _ui: &mut Ui, ctx: &Context, area: Rect) {
        if self.vk_modal.is_none() {
            return;
        }
        let cw = (area.width() - 24.0).max(300.0);
        let card_h = 494.0;
        let t = if animations_enabled() && self.modal_kind == 4 {
            ease_out_cubic((self.modal_open_at.elapsed().as_secs_f32() / 0.14).min(1.0))
        } else {
            1.0
        };
        if t < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        let card = Rect::from_center_size(
            area.center() + egui::vec2(0.0, (1.0 - t) * 16.0),
            egui::vec2(cw, card_h),
        );
        let mods = self.vk_mods;
        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;
        Area::new(Id::new("macro_vk_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(
                    area,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(4, 5, 7, (218.0 * t) as u8),
                );
                let _ = ui.interact(area, Id::new(0x3AFF_FFF2), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(BLUE, 190)));

                p.text(
                    Pos2::new(card.left() + 16.0, card.top() + 25.0),
                    Align2::LEFT_CENTER,
                    "虚拟键盘",
                    bold(15.0),
                    TEXT,
                );
                text_elided(
                    &p,
                    Pos2::new(card.right() - 16.0, card.top() + 25.0),
                    Align2::RIGHT_CENTER,
                    &vk_mods_preview(mods),
                    bold(12.5),
                    if mods != 0 { BLUE } else { TEXT3 },
                    cw - 130.0,
                );

                let inner = cw - 24.0;
                // 修饰键
                let mods_y = card.top() + 48.0;
                let mh = 40.0;
                let mgap = 6.0;
                let mw = (inner - mgap * 3.0) / 4.0;
                for (i, (label, bit)) in VK_MOD_LABELS.iter().enumerate() {
                    let r = Rect::from_min_size(
                        Pos2::new(card.left() + 12.0 + i as f32 * (mw + mgap), mods_y),
                        egui::vec2(mw, mh),
                    );
                    let id = ids::vk_mod(i);
                    if chip(ui, &p, nav, id, r, label, mods & *bit != 0, BLUE) {
                        clicks.push(id);
                    }
                }

                // 键位行
                let mut y = mods_y + mh + 6.0;
                let mut key_idx = 0usize;
                for (keys, kh) in VK_ROWS.iter() {
                    let n = keys.len() as f32;
                    let gap = if keys.len() > 8 { 4.0 } else { 6.0 };
                    let kw = (inner - gap * (n - 1.0)) / n;
                    let total = n * kw + gap * (n - 1.0);
                    let x0 = card.center().x - total / 2.0;
                    for (j, (label, _)) in keys.iter().enumerate() {
                        let r = Rect::from_min_size(
                            Pos2::new(x0 + j as f32 * (kw + gap), y),
                            egui::vec2(kw, *kh),
                        );
                        let id = ids::vk_key(key_idx);
                        if chip(ui, &p, nav, id, r, label, false, BLUE) {
                            clicks.push(id);
                        }
                        key_idx += 1;
                    }
                    y += *kh + 6.0;
                }

                let cancel = Rect::from_min_size(
                    Pos2::new(card.left() + 12.0, card.top() + card_h - 54.0),
                    egui::vec2(inner, 40.0),
                );
                if button(ui, &p, nav, ids::VK_CANCEL, cancel, true, BtnKind::Ghost, None, "取消") {
                    clicks.push(ids::VK_CANCEL);
                }
            });
        for cid in clicks {
            self.handle_macro_action(cid, ctx);
        }
    }

    // ============================================================ 延迟弹窗

    fn draw_delay_modal(&mut self, ui: &mut Ui, ctx: &Context, area: Rect) {
        let Some((idx, ms)) = self.macro_delay_modal else { return };
        let cw = (area.width() - 24.0).max(260.0);
        let card_h = 268.0;
        let t = if animations_enabled() && self.modal_kind == 2 {
            ease_out_cubic((self.modal_open_at.elapsed().as_secs_f32() / 0.14).min(1.0))
        } else {
            1.0
        };
        if t < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        let card = Rect::from_center_size(
            area.center() + egui::vec2(0.0, (1.0 - t) * 16.0),
            egui::vec2(cw, card_h),
        );
        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;
        Area::new(Id::new("macro_delay_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(area, Rounding::ZERO, Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8));
                let _ = ui.interact(area, Id::new(0x3AFF_FFF1), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(AMBER, 180)));

                p.text(Pos2::new(card.left() + 18.0, card.top() + 30.0), Align2::LEFT_CENTER, "延迟", bold(15.0), TEXT);

                let val = format!("{} ms", ms);
                p.text(Pos2::new(card.center().x, card.top() + 104.0), Align2::CENTER_CENTER, &val, bold(30.0), TEXT);
                let bsize = 48.0;
                let minus = Rect::from_min_size(Pos2::new(card.center().x - 142.0, card.top() + 81.0), egui::vec2(bsize, 46.0));
                let plus = Rect::from_min_size(Pos2::new(card.center().x + 142.0 - bsize, card.top() + 81.0), egui::vec2(bsize, 46.0));
                if button(ui, &p, nav, ids::MACRO_DELAY_MINUS, minus, ms > 0, BtnKind::Soft, Some("minus"), "") {
                    clicks.push(ids::MACRO_DELAY_MINUS);
                }
                if button(ui, &p, nav, ids::MACRO_DELAY_PLUS, plus, ms < 2000, BtnKind::Soft, Some("plus"), "") {
                    clicks.push(ids::MACRO_DELAY_PLUS);
                }

                let gap = 6.0;
                let pw = (cw - 36.0 - gap * 3.0) / 4.0;
                for (i, preset) in DELAY_PRESETS.iter().enumerate() {
                    let r = Rect::from_min_size(Pos2::new(card.left() + 18.0 + i as f32 * (pw + gap), card.top() + 148.0), egui::vec2(pw, 34.0));
                    if chip(ui, &p, nav, DELAY_PRESET_BASE + i as u64, r, &format!("{} ms", preset), ms == *preset, AMBER) {
                        clicks.push(DELAY_PRESET_BASE + i as u64);
                    }
                }
                let bw = (cw - 36.0 - 8.0) / 2.0;
                let cancel = Rect::from_min_size(Pos2::new(card.left() + 18.0, card.top() + 202.0), egui::vec2(bw, 42.0));
                let ok = Rect::from_min_size(Pos2::new(cancel.right() + 8.0, card.top() + 202.0), egui::vec2(bw, 42.0));
                if button(ui, &p, nav, ids::MACRO_MODAL_CANCEL, cancel, true, BtnKind::Ghost, None, "取消") {
                    clicks.push(ids::MACRO_MODAL_CANCEL);
                }
                if button(ui, &p, nav, ids::MACRO_DELAY_OK, ok, true, BtnKind::Primary, Some("check"), "确定") {
                    clicks.push(ids::MACRO_DELAY_OK);
                }
            });
        for cid in clicks {
            self.handle_macro_action(cid, ctx);
        }
        let _ = (idx, ui);
    }

    // ============================================================ 文件磁贴 · 启动参数弹窗

    pub(super) fn open_args_modal(&mut self, mid: u64, ctx: &Context) {
        let Some(m) = self.macro_store.get(mid) else { return };
        self.args_buf = m.file_args.clone();
        self.args_modal = Some(mid);
        self.args_focus_pending = true;
        ctx.memory_mut(|m| {
            m.request_focus(egui::Id::new("macro_args_edit"));
        });
        ctx.request_repaint();
    }

    pub(super) fn confirm_args_modal(&mut self, ctx: &Context) {
        self.native_input.blur();
        let Some(mid) = self.args_modal.take() else { return };
        self.args_focus_pending = false;
        ctx.memory_mut(|m| {
            m.surrender_focus(egui::Id::new("macro_args_edit"));
        });
        let args: String = self.args_buf.trim().chars().take(200).collect();
        self.args_buf.clear();
        if let Some(m) = self.macro_store.get_mut(mid) {
            if m.file_is_dir {
                m.file_args.clear();
            } else {
                m.file_args = args.clone();
            }
        }
        self.save_macros(ctx);
        self.nav.reset_base();
        self.nav.focus(ids::MACRO_ARGS_EDIT);
        self.toast(
            if args.is_empty() {
                "已清除启动参数"
            } else {
                "已保存启动参数"
            },
            false,
        );
        ctx.request_repaint();
    }

    pub(super) fn cancel_args_modal(&mut self, ctx: &Context) {
        self.native_input.blur();
        if self.args_modal.take().is_none() {
            return;
        }
        self.args_focus_pending = false;
        self.args_buf.clear();
        ctx.memory_mut(|m| {
            m.surrender_focus(egui::Id::new("macro_args_edit"));
        });
        self.nav.reset_base();
        self.nav.focus(ids::MACRO_ARGS_EDIT);
        ctx.request_repaint();
    }

    pub(super) fn draw_args_modal(&mut self, _ui: &mut Ui, ctx: &Context, area: Rect) {
        if self.args_modal.is_none() {
            return;
        }
        let cw = (area.width() - 24.0).max(260.0);
        let card_h = 196.0;
        let t = if animations_enabled() && self.modal_kind == 9 {
            ease_out_cubic((self.modal_open_at.elapsed().as_secs_f32() / 0.14).min(1.0))
        } else {
            1.0
        };
        if t < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        let card = Rect::from_center_size(
            area.center() + egui::vec2(0.0, (1.0 - t) * 16.0),
            egui::vec2(cw, card_h),
        );
        let mut buf = std::mem::take(&mut self.args_buf);
        self.args_focus_pending = false;
        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;
        let native = &mut self.native_input;
        egui::Area::new(Id::new("macro_args_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(area, Rounding::ZERO, Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8));
                let _ = ui.interact(area, Id::new(0x3AFF_FFF3u64), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(PURPLE, 190)));

                p.text(
                    Pos2::new(card.left() + 18.0, card.top() + 29.0),
                    Align2::LEFT_CENTER,
                    "启动参数",
                    bold(15.5),
                    TEXT,
                );

                let edit_rect = Rect::from_min_size(
                    Pos2::new(card.left() + 18.0, card.top() + 52.0),
                    egui::vec2(cw - 36.0, 50.0),
                );
                p.rect(edit_rect, Rounding::same(10.0), CARD3, Stroke::new(1.0_f32, BORDER_LIGHT));
                let editing = native.field(
                    ui,
                    0x5F00_0011,
                    edit_rect,
                    &mut buf,
                    "留空不带参数，如 -dx11 --windowed",
                    super::native_input::FieldOpts::normal(200, 12.5),
                );
                if editing {
                    p.rect(edit_rect, Rounding::same(10.0), Color32::TRANSPARENT, Stroke::new(1.4_f32, PURPLE));
                } else {
                    super::native_input::paint_field_text(
                        &p,
                        Rect::from_min_max(
                            Pos2::new(edit_rect.left() + 12.0, edit_rect.top() + 1.0),
                            Pos2::new(edit_rect.right() - 12.0, edit_rect.bottom() - 1.0),
                        ),
                        &buf,
                        "留空不带参数，如 -dx11 --windowed",
                        false,
                        prop(12.5),
                        TEXT,
                        TEXT3,
                    );
                }

                let bw = (cw - 36.0 - 8.0) / 2.0;
                let btn_y = card.top() + 124.0;
                let cancel = Rect::from_min_size(Pos2::new(card.left() + 18.0, btn_y), egui::vec2(bw, 46.0));
                let ok = Rect::from_min_size(Pos2::new(cancel.right() + 8.0, btn_y), egui::vec2(bw, 46.0));
                if button(ui, &p, nav, ids::MACRO_ARGS_CANCEL, cancel, true, BtnKind::Ghost, None, "取消") {
                    clicks.push(ids::MACRO_ARGS_CANCEL);
                }
                if button(ui, &p, nav, ids::MACRO_ARGS_OK, ok, true, BtnKind::Primary, Some("check"), "保存") {
                    clicks.push(ids::MACRO_ARGS_OK);
                }
            });
        self.args_buf = buf;
        for cid in clicks {
            self.handle_macro_action(cid, ctx);
        }
    }

    // ============================================================ 工具箱动作 · 帧率弹窗

    fn draw_fps_modal(&mut self, ui: &mut Ui, ctx: &Context, area: Rect) {
        let Some((idx, fps)) = self.macro_fps_modal else { return };
        let cw = (area.width() - 24.0).max(260.0);
        let card_h = 268.0;
        let t = if animations_enabled() && self.modal_kind == 8 {
            ease_out_cubic((self.modal_open_at.elapsed().as_secs_f32() / 0.14).min(1.0))
        } else {
            1.0
        };
        if t < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        let card = Rect::from_center_size(
            area.center() + egui::vec2(0.0, (1.0 - t) * 16.0),
            egui::vec2(cw, card_h),
        );
        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;
        let max_fps = crate::store::clamp_fps_to_refresh(crate::store::MAX_FPS, self.display_hz);
        Area::new(Id::new("macro_fps_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(area, Rounding::ZERO, Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8));
                let _ = ui.interact(area, Id::new(0x3AFF_FFF4u64), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(GREEN, 180)));

                p.text(Pos2::new(card.left() + 18.0, card.top() + 30.0), Align2::LEFT_CENTER, "锁帧帧率", bold(15.0), TEXT);

                let val = format!("{} FPS", fps);
                p.text(Pos2::new(card.center().x, card.top() + 104.0), Align2::CENTER_CENTER, &val, bold(30.0), TEXT);
                let bsize = 48.0;
                let minus = Rect::from_min_size(Pos2::new(card.center().x - 142.0, card.top() + 81.0), egui::vec2(bsize, 46.0));
                let plus = Rect::from_min_size(Pos2::new(card.center().x + 142.0 - bsize, card.top() + 81.0), egui::vec2(bsize, 46.0));
                if button(ui, &p, nav, ids::MACRO_FPS_MINUS, minus, fps > 30, BtnKind::Soft, Some("minus"), "") {
                    clicks.push(ids::MACRO_FPS_MINUS);
                }
                if button(ui, &p, nav, ids::MACRO_FPS_PLUS, plus, fps < max_fps, BtnKind::Soft, Some("plus"), "") {
                    clicks.push(ids::MACRO_FPS_PLUS);
                }

                let gap = 6.0;
                let presets = macro_fps_presets(self.display_hz);
                let n = presets.len().max(1) as f32;
                let pw = ((cw - 36.0 - gap * (n - 1.0)) / n).clamp(24.0, 92.0);
                let total_w = pw * n + gap * (n - 1.0);
                let start_x = card.center().x - total_w * 0.5;
                for (i, preset) in presets.iter().enumerate() {
                    let pv = clamp_fps_to_refresh(*preset, self.display_hz);
                    let r = Rect::from_min_size(Pos2::new(start_x + i as f32 * (pw + gap), card.top() + 148.0), egui::vec2(pw, 34.0));
                    if chip(ui, &p, nav, ids::macro_fps_preset(i), r, &format!("{} FPS", pv), fps == pv, GREEN) {
                        clicks.push(ids::macro_fps_preset(i));
                    }
                }
                let bw = (cw - 36.0 - 8.0) / 2.0;
                let cancel = Rect::from_min_size(Pos2::new(card.left() + 18.0, card.top() + 202.0), egui::vec2(bw, 42.0));
                let ok = Rect::from_min_size(Pos2::new(cancel.right() + 8.0, card.top() + 202.0), egui::vec2(bw, 42.0));
                if button(ui, &p, nav, ids::MACRO_MODAL_CANCEL, cancel, true, BtnKind::Ghost, None, "取消") {
                    clicks.push(ids::MACRO_MODAL_CANCEL);
                }
                if button(ui, &p, nav, ids::MACRO_FPS_OK, ok, true, BtnKind::Primary, Some("check"), "确定") {
                    clicks.push(ids::MACRO_FPS_OK);
                }
            });
        for cid in clicks {
            self.handle_macro_action(cid, ctx);
        }
        let _ = (idx, ui);
    }
}
