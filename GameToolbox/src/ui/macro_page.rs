//! 「磁贴」页：自定义宏磁贴列表 + 编辑（触发方式：键盘 / 鼠标 / 手柄组合键；执行操作：键盘 / 鼠标 / 延迟），
//! 以及文件磁贴（点击即用系统默认程序打开，相当于双击文件）。
use super::pages::panel_card;
use super::theme::*;
use super::widgets::*;
use super::*;
use crate::macros::{self, MacroAction, MouseButton, Trigger, KEY_PRESETS, MAX_ACTIONS, PAD_CHOICES};
use crate::store::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use egui::{Align2, Area, Color32, Id, Order, Pos2, Rect, Rounding, Sense, Stroke, Ui};
use std::time::{Duration, Instant};

const DELAY_PRESETS: [u32; 4] = [100, 200, 300, 500];
const DELAY_PRESET_BASE: u64 = 0x3A00_0100;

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
const VK_ASDF: [(&str, u32); 11] = [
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
];
const VK_ZXCV: [(&str, u32); 10] = [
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

fn macro_kind_idx(t: &Trigger) -> usize {
    match t {
        Trigger::Key { .. } => 0,
        Trigger::Mouse { .. } => 1,
        Trigger::Gamepad { .. } => 2,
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
    }
}

fn is_action_modal(id: u64) -> bool {
    id == ids::MACRO_MODAL_CANCEL
        || id == ids::MACRO_MODAL_CUSTOM
        || id == ids::MACRO_MODAL_VK
        || id == ids::MACRO_DELAY_MINUS
        || id == ids::MACRO_DELAY_PLUS
        || id == ids::MACRO_DELAY_OK
        || ids::dyn_off(id, ids::MACRO_PRESET_BASE).is_some()
        || ids::dyn_off(id, ids::MACRO_MOUSE_OPT_BASE).is_some()
        || ids::dyn_off(id, DELAY_PRESET_BASE).is_some()
}

impl App {
    // ============================================================ 数据与动作

    fn open_vk_modal(&mut self, target: RecordTarget, ctx: &Context) {
        let prefill = match target {
            RecordTarget::MacroKey(idx) => self
                .macro_editing
                .and_then(|mid| self.macro_store.get(mid))
                .and_then(|m| m.actions.get(idx))
                .and_then(|a| match a {
                    MacroAction::Key { mods, .. } => Some(*mods),
                    _ => None,
                }),
            RecordTarget::MacroTrigger => self
                .macro_editing
                .and_then(|mid| self.macro_store.get(mid))
                .and_then(|m| match m.trigger {
                    Trigger::Key { mods, .. } => Some(mods),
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
            RecordTarget::MacroTrigger => {
                if !macros::key_trigger_valid(mods, vk) {
                    self.toast("快捷键需含 Ctrl / Alt / Shift / Win，或使用 F1–F12", true);
                    ctx.request_repaint();
                    return;
                }
                self.vk_modal = None;
                self.vk_mods = 0;
                self.apply_recording(RecordTarget::MacroTrigger, mods, vk, ctx);
            }
            RecordTarget::PanelKey => {
                if !macros::key_trigger_valid(mods, vk) {
                    self.toast("快捷键需含 Ctrl / Alt / Shift / Win，或使用 F1–F12", true);
                    ctx.request_repaint();
                    return;
                }
                self.vk_modal = None;
                self.vk_mods = 0;
                self.apply_recording(RecordTarget::PanelKey, mods, vk, ctx);
            }
            RecordTarget::PanelPad => {}
        }
    }

    pub fn save_macros(&mut self, ctx: &Context) {
        self.macro_store.save();
        macros::sync_runtime(&self.macro_store.macros);
        if let Ok(mut cfg) = self.hotkey_cfg.lock() {
            cfg.macros = self
                .macro_store
                .macros
                .iter()
                .filter_map(|m| match m.trigger {
                    Trigger::Key { mods, vk } if vk != 0 => Some((m.id, mods, vk)),
                    _ => None,
                })
                .collect();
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
        self.scroll_macro = 0.0;
        self.save_macros(ctx);
        self.nav.reset_base();
        self.nav.focus(ids::macro_trig_type(0));
        self.toast("已添加磁贴：录制快捷键或选择手柄 / 鼠标组合", false);
        ctx.request_repaint();
    }

    /// 在磁贴列表页切换「编辑模式」：每个磁贴变成上方编辑 / 下方删除两个大按钮。
    pub fn macro_toggle_edit_mode(&mut self, ctx: &Context) {
        if self.macro_editing.is_some()
            || self.macro_modal.is_some()
            || self.macro_delay_modal.is_some()
            || self.recording.is_some()
        {
            return;
        }
        if self.macro_edit_mode {
            self.macro_exit_edit_mode(ctx);
            return;
        }
        if self.macro_store.macros.is_empty() {
            self.toast("还没有磁贴，请先点「添加快捷键」或「添加文件」", false);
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
        self.macro_editing = None;
        self.macro_modal = None;
        self.macro_delay_modal = None;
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
        self.toast(format!("已添加文件磁贴：{}（点击即打开）", title), false);
        ctx.request_repaint();
    }

    /// 点击磁贴 / 编辑器「立即打开」：文件磁贴直接 ShellExecute 打开，快捷键磁贴执行动作。
    pub fn execute_macro_now(&mut self, mid: u64) {
        let Some(m) = self.macro_store.get(mid).cloned() else {
            return;
        };
        let title = macros::macro_title(&m);
        if macros::is_file_macro(&m) {
            let ok = macros::open_file(&m.file_path);
            self.toast(
                if ok {
                    format!("已打开：{}", title)
                } else {
                    format!("打开失败：{}（文件不存在或没有关联程序）", title)
                },
                !ok,
            );
        } else if m.actions.is_empty() {
            self.toast("这个磁贴还没有配置操作", true);
        } else {
            macros::run_by_id(&self.macro_store.macros, mid);
            self.toast(format!("已执行：{}", title), false);
        }
    }

    pub(super) fn focus_action_row(&mut self, idx: usize) {
        self.nav.reset_base();
        self.nav.focus(ids::macro_action_row(idx));
    }

    /// 返回 true 表示 id 属于磁贴页（已处理或已忽略）。
    pub fn handle_macro_action(&mut self, id: u64, ctx: &Context) -> bool {
        // ---- 虚拟键盘弹窗优先处理 ----
        if id == ids::VK_CANCEL {
            if self.vk_modal.is_some() {
                self.vk_modal = None;
                self.vk_mods = 0;
                self.nav.reset_base();
                self.nav.focus(if self.macro_modal.is_some() {
                    ids::MACRO_MODAL_VK
                } else {
                    ids::MACRO_TRIG_VK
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
        if id == ids::MACRO_TRIG_VK {
            if self.macro_editing.is_some() {
                self.open_vk_modal(RecordTarget::MacroTrigger, ctx);
            }
            return true;
        }

        let modal_open = self.macro_modal.is_some() || self.macro_delay_modal.is_some();
        if self.vk_modal.is_some() {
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
        if id == ids::MACRO_FILE_REPLACE {
            if let Some(mid) = self.macro_editing {
                if self
                    .macro_store
                    .get(mid)
                    .map(macros::is_file_macro)
                    .unwrap_or(false)
                {
                    if let Some(path) = self.pick_file_guarded() {
                        if let Some(m) = self.macro_store.get_mut(mid) {
                            m.file_path = path;
                        }
                        self.save_macros(ctx);
                        self.nav.focus(ids::MACRO_FILE_REPLACE);
                        let title = self
                            .macro_store
                            .get(mid)
                            .map(macros::macro_title)
                            .unwrap_or_default();
                        self.toast(format!("已更换文件：{}", title), false);
                    }
                }
            }
            return true;
        }
        if id == ids::MACRO_EDIT_BACK {
            let prev_mid = self.macro_editing.take();
            self.macro_modal = None;
            self.macro_delay_modal = None;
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
        if id == ids::MACRO_TRIG_RECORD {
            if self.macro_editing.is_some() {
                self.start_recording(RecordTarget::MacroTrigger, ctx);
            }
            return true;
        }
        if id == ids::MACRO_ADD_ACTION_KEY || id == ids::MACRO_ADD_ACTION_MOUSE || id == ids::MACRO_ADD_ACTION_DELAY {
            let mut new_idx = None;
            if let Some(mid) = self.macro_editing {
                if let Some(m) = self.macro_store.get_mut(mid) {
                    if m.actions.len() < MAX_ACTIONS {
                        let a = if id == ids::MACRO_ADD_ACTION_KEY {
                            MacroAction::Key { mods: MOD_ALT, vk: 0x09 }
                        } else if id == ids::MACRO_ADD_ACTION_MOUSE {
                            MacroAction::Mouse { button: MouseButton::Left }
                        } else {
                            MacroAction::Delay { ms: 120 }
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
                    } else {
                        ids::macro_mouse_opt(0)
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
                self.scroll_macro = 0.0;
                self.nav.reset_base();
                self.nav.focus(ids::macro_trig_type(macro_kind_idx(&self.macro_store.get(mid).unwrap().trigger)));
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
                self.save_macros(ctx);
                let n = self.macro_store.get(mid).map(|m| m.actions.len()).unwrap_or(0);
                if n > 0 {
                    self.focus_action_row(idx.min(n - 1));
                }
            }
            return true;
        }
        if let Some(kind) = ids::dyn_off(id, ids::MACRO_TRIG_TYPE_BASE) {
            if let Some(m) = self.macro_store.get_mut(mid) {
                let new_t = match kind {
                    0 => Trigger::Key { mods: 0, vk: 0 },
                    1 => Trigger::Mouse { button: MouseButton::X1, mods: 0 },
                    _ => Trigger::Gamepad { mask: macros::PAD_LB | macros::PAD_RB },
                };
                if macro_kind_idx(&m.trigger) != kind {
                    m.trigger = new_t;
                }
            }
            self.save_macros(ctx);
            self.nav.focus(ids::macro_trig_type(kind));
            return true;
        }
        if let Some(bi) = ids::dyn_off(id, ids::MACRO_MOUSE_BTN_BASE) {
            if let Some(button) = MouseButton::ALL.get(bi).copied() {
                if let Some(m) = self.macro_store.get_mut(mid) {
                    if let Trigger::Mouse { button: cur, .. } = &mut m.trigger {
                        *cur = button;
                    }
                }
                self.save_macros(ctx);
            }
            return true;
        }
        if let Some(mi) = ids::dyn_off(id, ids::MACRO_MOUSE_MOD_BASE) {
            let bits = [MOD_CONTROL, MOD_ALT, MOD_SHIFT, MOD_WIN];
            if let Some(bit) = bits.get(mi) {
                if let Some(m) = self.macro_store.get_mut(mid) {
                    if let Trigger::Mouse { mods, .. } = &mut m.trigger {
                        *mods ^= *bit;
                    }
                }
                self.save_macros(ctx);
            }
            return true;
        }
        if let Some(pi) = ids::dyn_off(id, ids::MACRO_PAD_CHIP_BASE) {
            if let Some((_, bit)) = PAD_CHOICES.get(pi) {
                if let Some(m) = self.macro_store.get_mut(mid) {
                    match &mut m.trigger {
                        Trigger::Gamepad { mask } => *mask ^= *bit,
                        _ => m.trigger = Trigger::Gamepad { mask: *bit },
                    }
                }
                self.save_macros(ctx);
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
            let t = (start.elapsed().as_secs_f32() / 0.16).min(1.0);
            if t >= 1.0 {
                self.macro_view_anim = None;
            } else {
                view_dx = dir * (1.0 - ease_out_cubic(t)) * 22.0;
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
        }
    }

    // ============================================================ 列表视图

    fn draw_macro_list(&mut self, ui: &mut Ui, ctx: &Context, area: Rect) {
        let p = ui.painter().clone();
        // 不画顶部标题行：直接就是主体内容
        let body = area;
        let cw = body.width();

        // 顶部两个入口：添加快捷键磁贴 / 添加文件磁贴
        let bw = (cw - 8.0) / 2.0;
        let add_rect = Rect::from_min_size(Pos2::new(body.left(), body.top()), egui::vec2(bw, 40.0));
        let add_file_rect = Rect::from_min_size(Pos2::new(add_rect.right() + 8.0, body.top()), egui::vec2(bw, 40.0));
        if button(ui, &p, &mut self.nav, ids::MACRO_ADD, add_rect, true, BtnKind::Primary, Some("plus"), "添加快捷键") {
            self.pending_actions.push(ids::MACRO_ADD);
        }
        if button(ui, &p, &mut self.nav, ids::MACRO_ADD_FILE, add_file_rect, true, BtnKind::Purple, Some("folder"), "添加文件") {
            self.pending_actions.push(ids::MACRO_ADD_FILE);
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
        let pointer = ui.ctx().pointer_hover_pos();

        // 焦点磁贴滚入可见区域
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
        if let Some(pos) = pointer {
            if pos.y >= tiles_top && pos.y <= view_bottom && pos.x >= area.left() && pos.x <= area.right() {
                let delta = ui.ctx().input(|i| i.smooth_scroll_delta.y);
                if delta.abs() > 0.01 {
                    self.scroll_macro -= delta;
                }
            }
        }
        self.scroll_macro = self.scroll_macro.clamp(0.0, max_scroll);

        if n == 0 {
            let empty = Rect::from_min_size(Pos2::new(body.left(), tiles_top), egui::vec2(content_w, 132.0));
            panel_card(&p, empty, CARD, BORDER);
            draw_icon(&p, "bolt", Pos2::new(empty.center().x, empty.top() + 42.0), 14.0, TEXT3, 1.9);
            p.text(Pos2::new(empty.center().x, empty.top() + 88.0), Align2::CENTER_CENTER, "还没有磁贴", bold(13.5), TEXT2);
        } else {
            let clip_rect = Rect::from_min_max(Pos2::new(area.left() - 2.0, tiles_top - 4.0), Pos2::new(area.right() + 2.0, view_bottom + 4.0));
            let clipped = p.with_clip_rect(clip_rect);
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
                        if is_file { "folder" } else { "bolt" },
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
                    ) {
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
                    ) {
                        self.pending_actions.push(del_id);
                    }
                    continue;
                }

                let resp = ui.interact(rr, Id::new(main_id), Sense::click());
                let focused = self.nav.register(main_id, rr);
                let hovered = hover_in_view && resp.hovered();
                if resp.clicked() {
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
                    if is_file { "folder" } else { "bolt" },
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

                // 触发方式（文件磁贴不占副行，标题已显示文件名）
                if !is_file {
                    let trig_color = match &m.trigger {
                        Trigger::Key { vk, .. } if *vk == 0 => AMBER,
                        Trigger::Gamepad { mask } if !macros::pad_combo_valid(*mask) => AMBER,
                        _ => TEXT2,
                    };
                    let trig = macros::trigger_line(&m.trigger);
                    if !trig.is_empty() {
                        text_elided(
                            &clipped,
                            Pos2::new(rr.left() + 13.0, rr.top() + 78.0),
                            Align2::LEFT_CENTER,
                            &trig,
                            prop(11.0),
                            trig_color,
                            rr.width() - 26.0,
                        );
                    }
                }

                focus_ring(ui, &clipped, main_id, rr, 11.0, focused);
            }
            if max_scroll > 0.5 {
                let track = Rect::from_min_max(
                    Pos2::new(area.right() - 4.0, tiles_top),
                    Pos2::new(area.right(), view_bottom),
                );
                scrollbar(&p, track, self.scroll_macro, view_h, total_h);
            }
        }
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
        let back_rect = Rect::from_min_size(Pos2::new(area.left(), area.top() + 1.0), egui::vec2(82.0, 34.0));
        if button(ui, &p, &mut self.nav, ids::MACRO_EDIT_BACK, back_rect, true, BtnKind::Ghost, Some("chevron_left"), "返回") {
            self.pending_actions.push(ids::MACRO_EDIT_BACK);
        }
        p.text(Pos2::new(area.left() + 94.0, area.top() + 18.5), Align2::LEFT_CENTER, "编辑磁贴", bold(15.0), TEXT);

        // ---- 触发方式卡片 ----
        let trig_card = Rect::from_min_size(Pos2::new(area.left(), area.top() + 42.0), egui::vec2(cw, 156.0));
        panel_card(&p, trig_card, CARD2, BORDER);
        p.text(Pos2::new(trig_card.left() + 14.0, trig_card.top() + 19.0), Align2::LEFT_CENTER, "触发方式", bold(12.0), TEXT3);

        let tabs_y = trig_card.top() + 33.0;
        let tab_w = (cw - 28.0 - 8.0) / 3.0;
        let cur_kind = macro_kind_idx(&m.trigger);
        for (i, label) in ["键盘", "鼠标", "手柄"].iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(trig_card.left() + 14.0 + i as f32 * (tab_w + 4.0), tabs_y), egui::vec2(tab_w, 32.0));
            if chip(ui, &p, &mut self.nav, ids::macro_trig_type(i), r, label, cur_kind == i, BLUE) {
                self.pending_actions.push(ids::macro_trig_type(i));
            }
        }

        let y0 = tabs_y + 44.0;
        match &m.trigger {
            Trigger::Key { mods: _, vk } => {
                let vk_rect = Rect::from_min_size(Pos2::new(trig_card.right() - 14.0 - 96.0, y0), egui::vec2(96.0, 44.0));
                let rec_rect = Rect::from_min_size(Pos2::new(vk_rect.left() - 8.0 - 84.0, y0), egui::vec2(84.0, 44.0));
                let chip_w = (rec_rect.left() - 8.0 - (trig_card.left() + 14.0)).max(80.0);
                let chip_rect = Rect::from_min_size(Pos2::new(trig_card.left() + 14.0, y0 + 1.0), egui::vec2(chip_w, 42.0));
                p.rect(chip_rect, Rounding::same(10.0), CARD3, Stroke::new(1.0_f32, if *vk == 0 { BORDER } else { BORDER_LIGHT }));
                let txt = macros::trigger_combo_text(&m.trigger);
                text_elided(
                    &p,
                    chip_rect.center(),
                    Align2::CENTER_CENTER,
                    &txt,
                    if *vk == 0 { prop(11.5) } else { bold(14.0) },
                    if *vk == 0 { TEXT3 } else { TEXT },
                    chip_rect.width() - 12.0,
                );
                let kind = if *vk == 0 { BtnKind::Primary } else { BtnKind::Soft };
                if button(ui, &p, &mut self.nav, ids::MACRO_TRIG_RECORD, rec_rect, true, kind, Some("bolt"), if *vk == 0 { "录制" } else { "重录" }) {
                    self.pending_actions.push(ids::MACRO_TRIG_RECORD);
                }
                if button(ui, &p, &mut self.nav, ids::MACRO_TRIG_VK, vk_rect, true, BtnKind::Soft, Some("tune"), "虚拟键盘") {
                    self.pending_actions.push(ids::MACRO_TRIG_VK);
                }
            }
            Trigger::Mouse { button: cur_btn, mods } => {
                let n = MouseButton::ALL.len() as f32;
                let gap = 6.0;
                let bw = (cw - 28.0 - gap * (n - 1.0)) / n;
                for (i, b) in MouseButton::ALL.iter().enumerate() {
                    let r = Rect::from_min_size(
                        Pos2::new(trig_card.left() + 14.0 + i as f32 * (bw + gap), y0),
                        egui::vec2(bw, 32.0),
                    );
                    if chip(ui, &p, &mut self.nav, ids::macro_mouse_btn(i), r, b.label(), *b == *cur_btn, BLUE) {
                        self.pending_actions.push(ids::macro_mouse_btn(i));
                    }
                }
                let mods_list = [("Ctrl", MOD_CONTROL), ("Alt", MOD_ALT), ("Shift", MOD_SHIFT), ("Win", MOD_WIN)];
                let mw = (cw - 28.0 - gap * 3.0) / 4.0;
                for (i, (label, bit)) in mods_list.iter().enumerate() {
                    let r = Rect::from_min_size(
                        Pos2::new(trig_card.left() + 14.0 + i as f32 * (mw + gap), y0 + 38.0),
                        egui::vec2(mw, 32.0),
                    );
                    if chip(ui, &p, &mut self.nav, ids::macro_mouse_mod(i), r, label, mods & *bit != 0, PURPLE) {
                        self.pending_actions.push(ids::macro_mouse_mod(i));
                    }
                }
            }
            Trigger::Gamepad { mask } => {
                let n = 6.0;
                let gap = 6.0;
                let bw = (cw - 28.0 - gap * (n - 1.0)) / n;
                let bh = 32.0;
                for (i, (label, bit)) in PAD_CHOICES.iter().enumerate() {
                    let col = (i % 6) as f32;
                    let row = (i / 6) as f32;
                    let r = Rect::from_min_size(
                        Pos2::new(trig_card.left() + 14.0 + col * (bw + gap), y0 + row * (bh + 6.0)),
                        egui::vec2(bw, bh),
                    );
                    if chip(ui, &p, &mut self.nav, ids::macro_pad_chip(i), r, label, mask & *bit != 0, BLUE) {
                        self.pending_actions.push(ids::macro_pad_chip(i));
                    }
                }
                if !macros::pad_combo_valid(*mask) {
                    text_elided(
                        &p,
                        Pos2::new(trig_card.right() - 14.0, trig_card.top() + 19.0),
                        Align2::RIGHT_CENTER,
                        "至少 2 键（L3/R3 可单键）",
                        prop(10.0),
                        AMBER,
                        cw - 90.0,
                    );
                }
            }
        }

        // ---- 执行操作 ----
        let ah_y = trig_card.bottom() + 16.0;
        p.text(Pos2::new(area.left() + 2.0, ah_y), Align2::LEFT_CENTER, "执行操作", bold(12.0), TEXT2);

        let rows_top = ah_y + 16.0;
        let row_h = 40.0;
        let stride = 44.0;
        for (i, a) in m.actions.iter().enumerate().take(MAX_ACTIONS) {
            let rr = Rect::from_min_size(Pos2::new(area.left(), rows_top + i as f32 * stride), egui::vec2(cw, row_h));
            let row_id = ids::macro_action_row(i);
            let del_id = ids::macro_action_del(i);
            let resp = ui.interact(rr, Id::new(row_id), Sense::click());
            let focused = self.nav.register(row_id, rr);
            let del_rect = Rect::from_min_size(Pos2::new(rr.right() - 34.0, rr.top() + 6.0), egui::vec2(28.0, 28.0));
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

            let fill = if hovered || focused { CARD_HOVER } else { CARD2 };
            let border = if focused { FOCUS_BORDER } else { BORDER };
            p.rect(rr, Rounding::same(10.0), fill, Stroke::new(1.0_f32, border));

            let (icon, color, bg) = action_visual(a);
            let it = Rect::from_min_size(Pos2::new(rr.left() + 8.0, rr.top() + 6.0), egui::vec2(28.0, 28.0));
            p.rect_filled(it, Rounding::same(8.0), bg);
            draw_icon(&p, icon, it.center(), 6.8, color, 1.7);

            let line = format!("{} · {}", macros::action_kind_label(a), macros::action_text(a));
            text_elided(
                &p,
                Pos2::new(rr.left() + 44.0, rr.top() + 20.0),
                Align2::LEFT_CENTER,
                &line,
                bold(11.8),
                TEXT,
                rr.width() - 44.0 - 36.0,
            );

            // 右侧「−」删除操作
            let dresp = ui.interact(del_rect, Id::new(del_id), Sense::click());
            let dfocus = self.nav.register(del_id, del_rect);
            let dhover = pointer.map(|pos| del_rect.contains(pos)).unwrap_or(false);
            if dhover || dfocus {
                p.rect_filled(del_rect, Rounding::same(8.0), if dhover { RED_BG } else { CARD3 });
            }
            draw_icon(&p, "minus", del_rect.center(), 6.0, if dhover || dfocus { RED } else { TEXT3 }, 2.1);
            if dresp.clicked() {
                self.nav.focus(del_id);
                self.pending_actions.push(del_id);
            }
            focus_ring(ui, &p, row_id, rr, 10.0, focused);
            focus_ring(ui, &p, del_id, del_rect, 8.0, dfocus);
        }

        // ---- 添加操作（3 个小按钮，固定在第 5 行下方） ----
        let add_y = rows_top + (MAX_ACTIONS as f32) * stride;
        let aw = (cw - 12.0) / 3.0;
        let full = m.actions.len() >= MAX_ACTIONS;
        let add_items: [(u64, &str, &str); 3] = [
            (ids::MACRO_ADD_ACTION_KEY, "plus", "键盘"),
            (ids::MACRO_ADD_ACTION_MOUSE, "plus", "鼠标"),
            (ids::MACRO_ADD_ACTION_DELAY, "plus", "延迟"),
        ];
        for (i, (aid, ic, label)) in add_items.iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(area.left() + i as f32 * (aw + 6.0), add_y), egui::vec2(aw, 32.0));
            if button(ui, &p, &mut self.nav, *aid, r, !full, BtnKind::Ghost, Some(ic), label) {
                self.pending_actions.push(*aid);
            }
        }

        // ---- 立即执行 ----
        let exec_y = add_y + 38.0;
        let exec_h = (area.bottom() - exec_y - 4.0).clamp(38.0, 44.0);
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

    /// 文件磁贴编辑页：显示文件名 / 路径，可重新选择文件；点击「立即打开文件」等价于双击。
    fn draw_file_editor(&mut self, ui: &mut Ui, ctx: &Context, area: Rect, m: &crate::macros::Macro) {
        let p = ui.painter().clone();
        let cw = area.width();
        let _ = ctx;

        // ---- 顶部返回条 ----
        let back_rect = Rect::from_min_size(Pos2::new(area.left(), area.top() + 1.0), egui::vec2(82.0, 34.0));
        if button(ui, &p, &mut self.nav, ids::MACRO_EDIT_BACK, back_rect, true, BtnKind::Ghost, Some("chevron_left"), "返回") {
            self.pending_actions.push(ids::MACRO_EDIT_BACK);
        }
        p.text(Pos2::new(area.left() + 94.0, area.top() + 18.5), Align2::LEFT_CENTER, "编辑文件磁贴", bold(15.0), TEXT);

        // ---- 文件卡片 ----
        let card = Rect::from_min_size(Pos2::new(area.left(), area.top() + 42.0), egui::vec2(cw, 216.0));
        panel_card(&p, card, CARD2, alpha(PURPLE, 150));
        let it = Rect::from_min_size(Pos2::new(card.left() + 14.0, card.top() + 16.0), egui::vec2(52.0, 52.0));
        p.rect_filled(it, Rounding::same(12.0), PURPLE_BG);
        draw_icon(&p, "folder", it.center(), 13.0, PURPLE, 2.0);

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
        let path_box = Rect::from_min_size(Pos2::new(card.left() + 14.0, card.top() + 80.0), egui::vec2(cw - 28.0, 62.0));
        p.rect(path_box, Rounding::same(8.0), CARD, Stroke::new(1.0_f32, BORDER));
        let path_painter = p.with_clip_rect(path_box.shrink(6.0));
        let galley = path_painter.layout(m.file_path.clone(), prop(10.5), TEXT2, path_box.width() - 16.0);
        path_painter.galley(path_box.left_top() + egui::vec2(8.0, 8.0), galley, TEXT2);

        let rep_rect = Rect::from_min_size(Pos2::new(card.left() + 14.0, card.bottom() - 54.0), egui::vec2(cw - 28.0, 42.0));
        if button(ui, &p, &mut self.nav, ids::MACRO_FILE_REPLACE, rep_rect, true, BtnKind::Soft, Some("folder"), "重新选择文件") {
            self.pending_actions.push(ids::MACRO_FILE_REPLACE);
        }

        // ---- 立即打开 ----
        let exec_rect = Rect::from_min_size(Pos2::new(area.left(), area.bottom() - 44.0), egui::vec2(cw, 44.0));
        if button(ui, &p, &mut self.nav, ids::MACRO_EXEC, exec_rect, true, BtnKind::Primary, Some("play"), "立即打开文件") {
            self.pending_actions.push(ids::MACRO_EXEC);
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
        let cw = (area.width() - 24.0).max(260.0);
        let card_h = if is_key { 398.0 } else { 312.0 };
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

    fn draw_vk_modal(&mut self, _ui: &mut Ui, ctx: &Context, area: Rect) {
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
}
