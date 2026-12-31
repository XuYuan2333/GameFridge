//! 纯 winit 0.30 + egui-winit 0.29 事件循环（v5.0）：不再使用 eframe / glow。
//!
//! 负责：创建无边框工具窗口、把窗口事件喂给 egui-winit、按需调用 App::update、
//! 把 egui 输出交给自研 CPU 光栅渲染器 `render.rs`，并复刻 eframe 的 `request_repaint_after`
//! 定时唤醒语义（隐藏时也能按 250/900ms 轮询热键/锁帧心跳，而不是空转）。

use crate::appicon;
use crate::native;
use crate::render::Renderer;
use crate::ui::App;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

#[cfg(windows)]
use winit::platform::windows::WindowAttributesExtWindows;

pub enum UserEvent {
    /// egui 通过 `set_request_repaint_callback` 请求在 delay 后重绘。
    Repaint(Duration),
}

pub fn run() -> Result<(), String> {
    let event_loop: EventLoop<UserEvent> = EventLoop::with_user_event().build().map_err(|e| e.to_string())?;
    event_loop.set_control_flow(ControlFlow::Wait);

    let ctx = egui::Context::default();
    let proxy = event_loop.create_proxy();
    // EventLoopProxy 是 Send 但不是 Sync；回调要求 Send + Sync，用 Mutex 包一层。
    let proxy = Arc::new(Mutex::new(proxy));
    ctx.set_request_repaint_callback(move |info| {
        if let Ok(p) = proxy.lock() {
            let _ = p.send_event(UserEvent::Repaint(info.delay));
        }
    });

    let mut runner = Runner::new(ctx);
    event_loop.run_app(&mut runner).map_err(|e| e.to_string())
}

struct Runner {
    ctx: egui::Context,
    egui_state: Option<egui_winit::State>,
    window: Option<Arc<Window>>,
    app: Option<App>,
    renderer: Renderer,
    hwnd: isize,
    /// 下一次定时重绘时刻（由 UserEvent::Repaint(delay>0) 或窗口事件设置）。
    next_repaint: Option<Instant>,
}

impl Runner {
    fn new(ctx: egui::Context) -> Self {
        Self {
            ctx,
            egui_state: None,
            window: None,
            app: None,
            renderer: Renderer::new(),
            hwnd: 0,
            next_repaint: None,
        }
    }

    fn schedule_after(&mut self, delay: Duration) {
        if delay.is_zero() {
            if let Some(w) = &self.window {
                w.request_redraw();
            }
            return;
        }
        let t = Instant::now() + delay;
        self.next_repaint = Some(match self.next_repaint {
            Some(cur) if cur <= t => cur,
            _ => t,
        });
    }

    fn draw_frame(&mut self, event_loop: &ActiveEventLoop) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let raw_input = match self.egui_state.as_mut() {
            Some(state) => state.take_egui_input(&window),
            None => return,
        };
        let Some(app) = self.app.as_mut() else {
            return;
        };
        let full_output = self.ctx.run(raw_input, |ctx| app.update(ctx));
        if let Some(state) = self.egui_state.as_mut() {
            state.handle_platform_output(&window, full_output.platform_output);
        }

        let ppp = full_output.pixels_per_point;
        let primitives = self.ctx.tessellate(full_output.shapes, ppp);
        self.renderer.apply_deltas(&full_output.textures_delta);
        // 动态背景：取最新一帧交给渲染器铺底（Arc 克隆，不长时间持锁）
        let bg_frame = self.app.as_ref().and_then(|a| a.bg_frame());
        if !primitives.is_empty() {
            let size = window.inner_size();
            if size.width > 0 && size.height > 0 {
                self.renderer
                    .paint(self.hwnd, size.width, size.height, &primitives, ppp, bg_frame.as_deref());
            }
        }
        self.renderer.free_textures(&full_output.textures_delta.free);

        let mut close = false;
        for vp in full_output.viewport_output.values() {
            for cmd in &vp.commands {
                if matches!(cmd, egui::ViewportCommand::Close) {
                    close = true;
                }
            }
        }
        if close {
            event_loop.exit();
        }
    }
}

impl ApplicationHandler<UserEvent> for Runner {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let icon = {
            let d = appicon::icon_data();
            winit::window::Icon::from_rgba(d.rgba, d.width, d.height).ok()
        };
        let mut attrs = Window::default_attributes()
            .with_title("GameToolboxPanel")
            .with_inner_size(LogicalSize::new(400.0, 700.0))
            .with_position(PhysicalPosition::new(-32000, -32000))
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(true)
            .with_active(false)
            .with_window_icon(icon);
        #[cfg(windows)]
        {
            attrs = attrs.with_skip_taskbar(true);
        }

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                native::message_box(&format!("创建窗口失败：{}", e), "掌机拓展工具箱");
                event_loop.exit();
                return;
            }
        };
        let state = egui_winit::State::new(
            self.ctx.clone(),
            egui::ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            None,
            // 2048 而非显卡常见的 8192：字模图集按 2 倍高度扩容时，
            // 2048 宽能把 1–2M 像素的字模控制在 2048×1024（f32 8MB + u8 2MB），
            // 8192 宽会直接跳到 8192×512（f32 16MB + u8 4MB）。
            Some(2048),
        );
        let hwnd = hwnd_of(&window);
        let app = App::new(&self.ctx, hwnd);

        self.egui_state = Some(state);
        self.hwnd = hwnd;
        self.app = Some(app);
        self.window = Some(window);
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::RedrawRequested => {
                self.draw_frame(event_loop);
            }
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Destroyed => {
                event_loop.exit();
            }
            other => {
                let Some(window) = self.window.clone() else {
                    return;
                };
                let Some(state) = self.egui_state.as_mut() else {
                    return;
                };
                let resp = state.on_window_event(&window, &other);
                if resp.repaint {
                    window.request_redraw();
                }
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Repaint(delay) => self.schedule_after(delay),
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        match self.next_repaint {
            Some(t) if t <= now => {
                self.next_repaint = None;
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
                event_loop.set_control_flow(ControlFlow::Wait);
            }
            Some(t) => {
                event_loop.set_control_flow(ControlFlow::WaitUntil(t));
            }
            None => {
                event_loop.set_control_flow(ControlFlow::Wait);
            }
        }
    }
}

#[cfg(windows)]
fn hwnd_of(window: &Window) -> isize {
    match window.window_handle() {
        Ok(h) => match h.as_raw() {
            RawWindowHandle::Win32(w) => w.hwnd.get() as isize,
            _ => 0,
        },
        Err(_) => 0,
    }
}

#[cfg(not(windows))]
fn hwnd_of(_window: &Window) -> isize {
    0
}