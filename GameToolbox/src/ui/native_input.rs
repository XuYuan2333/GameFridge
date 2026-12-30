//! 原生 Windows 输入框浮层：点击自绘输入区域时，在面板窗口上覆盖一个原生 Win32 EDIT 子控件。
//! 键盘 / 输入法 / 系统触摸键盘 / 密码掩码都由系统原生处理，避免自绘 TextEdit 在掌机上收不到输入。
//! 非编辑状态下仍由 egui 绘制统一的深色外观；只有当前获得焦点的输入框显示原生 EDIT。

use egui::{Align2, Color32, Context, Id, Painter, Pos2, Rect, Sense, Ui};
use super::theme::text_elided;

#[derive(Clone, Copy, Debug)]
pub struct FieldOpts {
    pub password: bool,
    pub max_chars: usize,
    pub font_size: f32,
}

impl FieldOpts {
    pub fn normal(max_chars: usize, font_size: f32) -> Self {
        Self {
            password: false,
            max_chars,
            font_size,
        }
    }
    pub fn password(max_chars: usize, font_size: f32) -> Self {
        Self {
            password: true,
            max_chars,
            font_size,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Enter,
    Escape,
}

pub struct NativeInput {
    inner: imp::Inner,
}

impl NativeInput {
    pub fn new(parent_hwnd: isize) -> Self {
        Self {
            inner: imp::Inner::new(parent_hwnd),
        }
    }

    /// 每帧绘制前调用：重置本帧可见输入框登记。
    pub fn begin_frame(&mut self) {
        self.inner.begin_frame();
    }

    /// 登记一个文本输入区域；若被点击则切到原生 EDIT 输入并返回 true（当前处于编辑状态）。
    /// `value` 会实时同步为原生输入框里的文本。
    #[allow(clippy::too_many_arguments)]
    pub fn field(
        &mut self,
        ui: &Ui,
        id: u64,
        rect: Rect,
        value: &mut String,
        hint: &str,
        opts: FieldOpts,
    ) -> bool {
        let resp = ui.interact(rect, Id::new(("native_input_field", id)), Sense::click());
        let ppp = ui.ctx().pixels_per_point();
        if resp.clicked() {
            self.inner.focus(id, rect, value, hint, opts, ppp);
            ui.ctx().request_repaint();
        }
        self.inner.field(id, rect, value, hint, opts, ppp)
    }

    /// 主动结束当前编辑（例如打开系统文件框 / 提交表单 / 关闭弹窗）。
    pub fn blur(&mut self) {
        self.inner.blur();
    }

    pub fn is_active(&self) -> bool {
        self.inner.is_active()
    }

    pub fn active_id(&self) -> Option<u64> {
        self.inner.active_id()
    }

    /// 当前正在编辑的字段 ID 与原生 EDIT 里的最新文本（不结束编辑），
    /// 用于面板失去焦点 / 收起前把最后一个字符也写回业务状态。
    pub fn active_text(&self) -> Option<(u64, String)> {
        self.inner.active_text()
    }

    /// 每帧绘制完成后调用：跟随后台文字变化、处理点击外部失焦与窗口隐藏。
    pub fn end_frame(&mut self, ctx: &Context, panel_visible: bool, ppp: f32) {
        self.inner.end_frame(ctx, panel_visible, ppp);
    }

    /// 取出原生 EDIT 捕获的 Enter / Esc（由 App 分发给当前弹窗）。
    pub fn take_keys(&mut self) -> Vec<EditKey> {
        self.inner.take_keys()
    }

    /// 程序直接改写输入框内容（例如点击虚拟键盘按键后），同步到原生控件。
    pub fn set_text(&mut self, value: &str) {
        self.inner.set_text(value);
    }
}

/// 在自绘输入框内部绘制当前文本 / 占位提示（密码框显示圆点）。
pub fn paint_field_text(
    p: &Painter,
    inner: Rect,
    value: &str,
    hint: &str,
    password: bool,
    font: egui::FontId,
    color: Color32,
    hint_color: Color32,
) {
    let shown: String = if password {
        let n = value.chars().count().min(64);
        "•".repeat(n)
    } else {
        value.to_string()
    };
    if !value.is_empty() {
        text_elided(
            p,
            Pos2::new(inner.left(), inner.center().y),
            Align2::LEFT_CENTER,
            &shown,
            font,
            color,
            inner.width().max(10.0),
        );
    } else if !hint.is_empty() {
        text_elided(
            p,
            Pos2::new(inner.left(), inner.center().y),
            Align2::LEFT_CENTER,
            hint,
            font,
            hint_color,
            inner.width().max(10.0),
        );
    }
}

#[cfg(windows)]
mod imp {
    use super::{EditKey, FieldOpts};
    use crate::native::{self, BOOL, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
    use egui::{Context, Rect};
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    type HDC = *mut c_void;
    type HFONT = *mut c_void;
    type HBRUSH = *mut c_void;
    type SubclassProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM, usize, usize) -> LRESULT;

    const GWL_STYLE: i32 = -16;
    const WS_CLIPCHILDREN: isize = 0x0200_0000;
    const WS_CHILD: u32 = 0x4000_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
    const ES_LEFT: u32 = 0x0000;
    const ES_AUTOHSCROLL: u32 = 0x0080;
    const ES_PASSWORD: u32 = 0x0020;
    const SW_HIDE: i32 = 0;
    const SW_SHOW: i32 = 5;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const WM_SETTEXT: u32 = 0x000C;
    const WM_KEYDOWN: u32 = 0x0100;
    const WM_CHAR: u32 = 0x0102;
    const WM_CTLCOLOREDIT: u32 = 0x0133;
    const WM_CTLCOLORSTATIC: u32 = 0x0138;
    const EM_SETSEL: u32 = 0x00B1;
    const EM_SETCUEBANNER: u32 = 0x1501;
    const EM_SETLIMITTEXT: u32 = 0x00C5;
    const VK_RETURN: usize = 0x0D;
    const VK_ESCAPE: usize = 0x1B;
    const FW_NORMAL: i32 = 400;
    const DEFAULT_CHARSET: u32 = 1;
    const CLEARTYPE_QUALITY: u32 = 5;

    #[link(name = "user32")]
    extern "system" {
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: HWND,
            menu: HANDLE,
            instance: HANDLE,
            param: *mut c_void,
        ) -> HWND;
        fn DestroyWindow(h: HWND) -> BOOL;
        fn ShowWindow(h: HWND, cmd: i32) -> BOOL;
        fn SetWindowPos(
            h: HWND,
            after: HWND,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> BOOL;
        fn SetFocus(h: HWND) -> HWND;
        fn GetFocus() -> HWND;
        fn SendMessageW(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
        fn GetWindowTextW(h: HWND, buf: *mut u16, max: i32) -> i32;
        fn GetWindowTextLengthW(h: HWND) -> i32;
        fn SetWindowTextW(h: HWND, text: *const u16) -> BOOL;
        fn GetWindowLongPtrW(h: HWND, idx: i32) -> isize;
        fn SetWindowLongPtrW(h: HWND, idx: i32, val: isize) -> isize;
        fn GetModuleHandleW(name: *const u16) -> HANDLE;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateFontW(
            height: i32,
            width: i32,
            escapement: i32,
            orientation: i32,
            weight: i32,
            italic: u32,
            underline: u32,
            strike_out: u32,
            charset: u32,
            out_precision: u32,
            clip_precision: u32,
            quality: u32,
            pitch_and_family: u32,
            face: *const u16,
        ) -> HFONT;
        fn DeleteObject(obj: HANDLE) -> BOOL;
        fn CreateSolidBrush(color: u32) -> HBRUSH;
        fn SetTextColor(hdc: HDC, color: u32) -> u32;
        fn SetBkColor(hdc: HDC, color: u32) -> u32;
        fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    }

    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(h: HWND, f: SubclassProc, id: usize, data: usize) -> BOOL;
        fn RemoveWindowSubclass(h: HWND, f: SubclassProc, id: usize) -> BOOL;
        fn DefSubclassProc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    }

    fn colorref(r: u8, g: u8, b: u8) -> u32 {
        r as u32 | ((g as u32) << 8) | ((b as u32) << 16)
    }

    struct ColorCtx {
        brush: HBRUSH,
        bg: u32,
        fg: u32,
    }

    struct Active {
        id: u64,
        rect: Rect,
        max_chars: usize,
        password: bool,
        font_size: f32,
    }

    static EDIT_KEYS: OnceLock<Mutex<VecDeque<EditKey>>> = OnceLock::new();

    fn push_key(k: EditKey) {
        if let Ok(mut q) = EDIT_KEYS.get_or_init(|| Mutex::new(VecDeque::new())).lock() {
            if q.len() < 16 {
                q.push_back(k);
            }
        }
    }

    unsafe extern "system" fn edit_subclass(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        if msg == WM_KEYDOWN {
            if wp == VK_RETURN {
                push_key(EditKey::Enter);
                return 0;
            }
            if wp == VK_ESCAPE {
                push_key(EditKey::Escape);
                return 0;
            }
        }
        if msg == WM_CHAR && (wp == 13 || wp == 27) {
            return 0;
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }

    unsafe extern "system" fn parent_subclass(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _id: usize,
        data: usize,
    ) -> LRESULT {
        if (msg == WM_CTLCOLOREDIT || msg == WM_CTLCOLORSTATIC) && data != 0 {
            let ctx = &*(data as *const ColorCtx);
            let hdc = wp as HDC;
            SetTextColor(hdc, ctx.fg);
            SetBkColor(hdc, ctx.bg);
            SetBkMode(hdc, 2); // OPAQUE
            return ctx.brush as LRESULT;
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }

    pub(super) struct Inner {
        parent: HWND,
        edit: HWND,
        font: HFONT,
        color_ctx: *mut ColorCtx,
        password_mode: bool,
        font_px: f32,
        active: Option<Active>,
        seen: bool,
    }

    impl Inner {
        pub fn new(parent_hwnd: isize) -> Self {
            let parent = parent_hwnd as HWND;
            let mut me = Self {
                parent,
                edit: std::ptr::null_mut(),
                font: std::ptr::null_mut(),
                color_ctx: std::ptr::null_mut(),
                password_mode: false,
                font_px: 0.0,
                active: None,
                seen: false,
            };
            if !parent.is_null() {
                unsafe {
                    // 父窗口裁剪掉子控件区域，避免自研 CPU 光栅每帧把原生输入框盖住
                    let style = GetWindowLongPtrW(parent, GWL_STYLE);
                    if style & WS_CLIPCHILDREN == 0 {
                        SetWindowLongPtrW(parent, GWL_STYLE, style | WS_CLIPCHILDREN);
                        SetWindowPos(
                            parent,
                            std::ptr::null_mut(),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                        );
                    }
                    let c = Box::new(ColorCtx {
                        brush: CreateSolidBrush(colorref(0x25, 0x2A, 0x34)),
                        bg: colorref(0x25, 0x2A, 0x34),
                        fg: colorref(0xF2, 0xF5, 0xF9),
                    });
                    me.color_ctx = Box::into_raw(c);
                    SetWindowSubclass(parent, parent_subclass, 1, me.color_ctx as usize);
                    me.create_edit(false);
                }
            }
            me
        }

        unsafe fn destroy_edit(&mut self) {
            if !self.edit.is_null() {
                RemoveWindowSubclass(self.edit, edit_subclass, 1);
                DestroyWindow(self.edit);
                self.edit = std::ptr::null_mut();
            }
        }

        unsafe fn create_edit(&mut self, password: bool) {
            self.destroy_edit();
            if self.parent.is_null() {
                return;
            }
            let mut style = WS_CHILD | ES_LEFT | ES_AUTOHSCROLL | 0x0004; // ES_NOHIDESEL
            if password {
                style |= ES_PASSWORD;
            }
            let inst = GetModuleHandleW(std::ptr::null());
            let edit = CreateWindowExW(
                0,
                native::wide("EDIT").as_ptr(),
                std::ptr::null(),
                style,
                0,
                0,
                40,
                24,
                self.parent,
                std::ptr::null_mut(),
                inst,
                std::ptr::null_mut(),
            );
            if edit.is_null() {
                return;
            }
            self.edit = edit;
            self.password_mode = password;
            SetWindowSubclass(edit, edit_subclass, 1, 0);
            if !self.font.is_null() {
                SendMessageW(edit, 0x0030, self.font as WPARAM, 1); // WM_SETFONT
            }
            // 始终闭合输入框的额外边框
            let ex = GetWindowLongPtrW(edit, -20);
            if ex & 0x0000_0200 != 0 {
                SetWindowLongPtrW(edit, -20, ex & !0x0000_0200); // WS_EX_CLIENTEDGE
            }
        }

        unsafe fn ensure_font(&mut self, fs: f32, ppp: f32) {
            let px = (fs * ppp).round().clamp(11.0, 40.0);
            if (px - self.font_px).abs() < 0.6 && !self.font.is_null() {
                return;
            }
            if !self.font.is_null() {
                DeleteObject(self.font as HANDLE);
            }
            self.font_px = px;
            self.font = CreateFontW(
                -(px as i32),
                0,
                0,
                0,
                FW_NORMAL,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                0,
                0,
                CLEARTYPE_QUALITY,
                0,
                native::wide("Microsoft YaHei UI").as_ptr(),
            );
            if !self.edit.is_null() && !self.font.is_null() {
                SendMessageW(self.edit, 0x0030, self.font as WPARAM, 1);
            }
        }

        unsafe fn place(&mut self, rect: Rect, ppp: f32) {
            if self.edit.is_null() {
                return;
            }
            let x = (rect.left() * ppp).round() as i32;
            let y = (rect.top() * ppp).round() as i32;
            let w = (rect.width() * ppp).round().max(24.0) as i32;
            let h = (rect.height() * ppp).round().max(18.0) as i32;
            SetWindowPos(
                self.edit,
                std::ptr::null_mut(),
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }

        unsafe fn read_edit(&self) -> String {
            if self.edit.is_null() {
                return String::new();
            }
            let len = GetWindowTextLengthW(self.edit).max(0) as usize;
            let mut buf = vec![0u16; len + 2];
            let n = GetWindowTextW(self.edit, buf.as_mut_ptr(), buf.len() as i32);
            if n <= 0 {
                String::new()
            } else {
                String::from_utf16_lossy(&buf[..n as usize])
            }
        }

        pub fn begin_frame(&mut self) {
            self.seen = false;
        }

        pub fn focus(
            &mut self,
            id: u64,
            rect: Rect,
            value: &str,
            hint: &str,
            opts: FieldOpts,
            ppp: f32,
        ) {
            unsafe {
                if self.parent.is_null() {
                    return;
                }
                if self.edit.is_null() || self.password_mode != opts.password {
                    self.create_edit(opts.password);
                }
                if self.edit.is_null() {
                    return;
                }
                self.ensure_font(opts.font_size, ppp);
                self.active = Some(Active {
                    id,
                    rect,
                    max_chars: opts.max_chars,
                    password: opts.password,
                    font_size: opts.font_size,
                });
                self.seen = true;
                SendMessageW(
                    self.edit,
                    EM_SETLIMITTEXT,
                    opts.max_chars.max(1),
                    0,
                );
                let w = native::wide(value);
                SendMessageW(self.edit, WM_SETTEXT, 0, w.as_ptr() as LPARAM);
                let cue = native::wide(hint);
                SendMessageW(
                    self.edit,
                    EM_SETCUEBANNER,
                    1,
                    if hint.is_empty() { 0 } else { cue.as_ptr() as LPARAM },
                );
                self.place(rect, ppp);
                ShowWindow(self.edit, SW_SHOW);
                SetFocus(self.edit);
                SendMessageW(self.edit, EM_SETSEL, 0, -1);
            }
        }

        pub fn field(
            &mut self,
            id: u64,
            rect: Rect,
            value: &mut String,
            hint: &str,
            opts: FieldOpts,
            ppp: f32,
        ) -> bool {
            let is_active = self.active.as_ref().map(|a| a.id == id).unwrap_or(false);
            if !is_active {
                return false;
            }
            self.seen = true;
            unsafe {
                if self.edit.is_null() {
                    return false;
                }
                if self.password_mode != opts.password {
                    // 极少数情况下同一字段切换密码模式：重建并恢复文本
                    self.create_edit(opts.password);
                    self.ensure_font(opts.font_size, ppp);
                    let w = native::wide(value);
                    SendMessageW(self.edit, WM_SETTEXT, 0, w.as_ptr() as LPARAM);
                    let cue = native::wide(hint);
                    SendMessageW(
                        self.edit,
                        EM_SETCUEBANNER,
                        1,
                        if hint.is_empty() { 0 } else { cue.as_ptr() as LPARAM },
                    );
                    self.place(rect, ppp);
                    ShowWindow(self.edit, SW_SHOW);
                    SetFocus(self.edit);
                }
                if let Some(a) = self.active.as_mut() {
                    if (a.rect.left() - rect.left()).abs() > 0.5
                        || (a.rect.top() - rect.top()).abs() > 0.5
                        || (a.rect.width() - rect.width()).abs() > 0.5
                        || (a.rect.height() - rect.height()).abs() > 0.5
                    {
                        a.rect = rect;
                        self.place(rect, ppp);
                    }
                }
                self.ensure_font(opts.font_size, ppp);
                let s = self.read_edit();
                if *value != s {
                    *value = s;
                }
            }
            true
        }

        pub fn is_active(&self) -> bool {
            self.active.is_some()
        }

        pub fn active_id(&self) -> Option<u64> {
            self.active.as_ref().map(|a| a.id)
        }

        pub fn active_text(&self) -> Option<(u64, String)> {
            let a = self.active.as_ref()?;
            Some((a.id, unsafe { self.read_edit() }))
        }

        pub fn blur(&mut self) {
            if self.active.is_some() {
                unsafe {
                    if !self.edit.is_null() {
                        ShowWindow(self.edit, SW_HIDE);
                        // 把键盘焦点还给父窗口（仅当面板仍在前台时），避免焦点留在隐藏的 EDIT 上
                        if crate::native::foreground_window() == self.parent as isize {
                            SetFocus(self.parent);
                        }
                    }
                }
                self.active = None;
            }
            self.seen = false;
        }

        pub fn end_frame(&mut self, ctx: &Context, panel_visible: bool, ppp: f32) {
            let Some(active) = self.active.as_ref() else {
                return;
            };
            if !panel_visible || !self.seen {
                self.blur();
                return;
            }
            let clicked_outside = ctx.input(|i| {
                i.pointer.any_click()
                    && i.pointer
                        .interact_pos()
                        .map(|p| !active.rect.contains(p))
                        .unwrap_or(false)
            });
            if clicked_outside {
                self.blur();
                return;
            }
            let rect = active.rect;
            unsafe { self.place(rect, ppp); }
            unsafe {
                if !self.edit.is_null() && GetFocus() != self.edit {
                    // 点击父窗口空白 / 其它控件后，鼠标事件同样会触发上面的 clicked_outside；这里只兜底 Tab 等焦点切换
                    // 不主动抢回焦点，避免和系统文件对话框冲突。
                }
            }
            ctx.request_repaint_after(Duration::from_millis(30));
        }

        pub fn take_keys(&mut self) -> Vec<EditKey> {
            let mut out = Vec::new();
            if let Ok(mut q) = EDIT_KEYS.get_or_init(|| Mutex::new(VecDeque::new())).lock() {
                while let Some(k) = q.pop_front() {
                    out.push(k);
                }
            }
            out
        }

        pub fn set_text(&mut self, value: &str) {
            if self.active.is_none() || self.edit.is_null() {
                return;
            }
            unsafe {
                let w = native::wide(value);
                SendMessageW(self.edit, WM_SETTEXT, 0, w.as_ptr() as LPARAM);
                let n = value.encode_utf16().count() as isize;
                SendMessageW(self.edit, EM_SETSEL, n as WPARAM, n);
            }
        }
    }

    impl Drop for Inner {
        fn drop(&mut self) {
            unsafe {
                self.destroy_edit();
                if !self.parent.is_null() && !self.color_ctx.is_null() {
                    RemoveWindowSubclass(self.parent, parent_subclass, 1);
                }
                if !self.font.is_null() {
                    DeleteObject(self.font as HANDLE);
                }
                if !self.color_ctx.is_null() {
                    let c = Box::from_raw(self.color_ctx);
                    if !c.brush.is_null() {
                        DeleteObject(c.brush as HANDLE);
                    }
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{EditKey, FieldOpts};
    use egui::{Context, Rect};

    pub(super) struct Inner;
    impl Inner {
        pub fn new(_parent_hwnd: isize) -> Self {
            Self
        }
        pub fn begin_frame(&mut self) {}
        pub fn focus(&mut self, _id: u64, _rect: Rect, _value: &str, _hint: &str, _opts: FieldOpts, _ppp: f32) {}
        pub fn field(&mut self, _id: u64, _rect: Rect, _value: &mut String, _hint: &str, _opts: FieldOpts, _ppp: f32) -> bool {
            false
        }
        pub fn is_active(&self) -> bool { false }
        pub fn active_id(&self) -> Option<u64> { None }
        pub fn active_text(&self) -> Option<(u64, String)> { None }
        pub fn blur(&mut self) {}
        pub fn end_frame(&mut self, _ctx: &Context, _panel_visible: bool, _ppp: f32) {}
        pub fn take_keys(&mut self) -> Vec<EditKey> { Vec::new() }
        pub fn set_text(&mut self, _value: &str) {}
    }
}
