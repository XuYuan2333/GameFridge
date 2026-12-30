//! 「进程」页：全量进程列表 + 搜索 + 按 exe 记忆的 CPU 核心规则控制（N→1 物理核）。
use super::pages::{choice_tile, panel_card};
use super::theme::*;
use super::widgets::*;
use super::*;
use crate::cpu_tune::{ProcessRow, RuleRow};
use egui::{Align2, Color32, Id, Pos2, Rect, Rounding, Sense, Stroke, Ui};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcessFilter {
    All,
    Memorized,
}

impl Default for ProcessFilter {
    fn default() -> Self {
        ProcessFilter::All
    }
}

/// 进程列表排序方式（点击排序按钮在 内存 → CPU → 名称 间循环）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ProcessSort {
    Memory,
    Cpu,
    Name,
}

impl ProcessSort {
    pub fn label(self) -> &'static str {
        match self {
            ProcessSort::Memory => "按内存",
            ProcessSort::Cpu => "按CPU",
            ProcessSort::Name => "按名称",
        }
    }
    pub fn next(self) -> Self {
        match self {
            ProcessSort::Memory => ProcessSort::Cpu,
            ProcessSort::Cpu => ProcessSort::Name,
            ProcessSort::Name => ProcessSort::Memory,
        }
    }
}

fn cmp_name_ci(a: &str, b: &str) -> std::cmp::Ordering {
    a.bytes()
        .map(|c| c.to_ascii_lowercase())
        .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
}

/// 进程详情弹窗的目标（运行中的 PID 或仅记忆的 exe 规则）。
#[derive(Clone, Debug)]
pub struct ProcessDetail {
    pub pid: u32,
    pub name: String,
    pub exe_path: String,
    pub protected: bool,
    pub rule_only: bool,
}

const KEY_ROWS: &[&str] = &["1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm._"];

fn key_count() -> usize {
    KEY_ROWS.iter().map(|r| r.chars().count()).sum()
}

fn key_char(idx: usize) -> Option<char> {
    let mut base = 0usize;
    for row in KEY_ROWS {
        let n = row.chars().count();
        if idx < base + n {
            return row.chars().nth(idx - base);
        }
        base += n;
    }
    None
}

fn key_label(ch: char) -> String {
    ch.to_ascii_uppercase().to_string()
}

fn fmt_mem(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
    } else if bytes >= 10 * 1024 * 1024 {
        format!("{:.0} MB", bytes as f64 / 1024.0 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
    }
}

fn display_from_path(path: &str) -> String {
    let s = path.trim().trim_end_matches(['\\', '/']);
    s.rsplit(['\\', '/']).next().unwrap_or(s).to_string()
}

fn matches_query(name: &str, pid: u32, path: &str, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    if name.to_lowercase().contains(&q) {
        return true;
    }
    if pid != 0 && pid.to_string().contains(&q) {
        return true;
    }
    !path.is_empty() && path.to_lowercase().contains(&q)
}

fn is_search_modal_item(id: u64) -> bool {
    ids::is_proc_key(id)
        || matches!(
            id,
            ids::PROC_SEARCH_OK
                | ids::PROC_SEARCH_CANCEL
                | ids::PROC_SEARCH_CLEARBUF
                | ids::PROC_SEARCH_BACKSPACE
        )
}

fn is_detail_modal_item(id: u64) -> bool {
    ids::is_proc_core(id) || matches!(id, ids::PROC_DETAIL_CLOSE | ids::PROC_DETAIL_CLEAR)
}

impl App {
    // ============================================================ 页面绘制

    pub fn page_process(&mut self, ui: &mut Ui, area: Rect) {
        let p = ui.painter().clone();
        let body = area;
        let cw = body.width();

        // ---------- 顶部：搜索框 + 刷新 ----------
        let search_h = 44.0;
        let refresh_w = 78.0;
        let bar = Rect::from_min_size(body.min, egui::vec2(cw - refresh_w - 8.0, search_h));
        let refresh_rect = Rect::from_min_size(
            Pos2::new(bar.right() + 8.0, body.top()),
            egui::vec2(refresh_w, search_h),
        );
        let has_query = !self.process_query.trim().is_empty();
        let clear_w = if has_query { 30.0 } else { 0.0 };
        let main_rect = Rect::from_min_max(
            bar.min,
            Pos2::new(bar.right() - clear_w, bar.bottom()),
        );
        let resp_search = ui.interact(main_rect, Id::new(ids::PROC_SEARCH), Sense::click());
        let focused_search = self.nav.register(ids::PROC_SEARCH, main_rect);
        let hover_search = resp_search.hovered();
        let hov_t = anim_bool(ui.ctx(), Id::new("proc_search_hover"), hover_search, 0.10);
        let search_fill = mix(CARD2, CARD_HOVER, hov_t);
        let search_border = if focused_search {
            FOCUS_BORDER
        } else if hover_search {
            BORDER_LIGHT
        } else {
            BORDER
        };
        p.rect(bar, Rounding::same(10.0), search_fill, Stroke::new(1.0_f32, search_border));
        draw_icon(
            &p,
            "search",
            Pos2::new(bar.left() + 18.0, bar.center().y),
            7.2,
            if focused_search || hover_search { TEXT } else { TEXT2 },
            1.9,
        );
        let text_left = bar.left() + 34.0;
        let text_right = bar.right() - clear_w - 8.0;
        if has_query {
            text_elided(
                &p,
                Pos2::new(text_left, bar.center().y + 0.5),
                Align2::LEFT_CENTER,
                &self.process_query,
                prop(13.0),
                TEXT,
                (text_right - text_left).max(40.0),
            );
        } else {
            p.text(
                Pos2::new(text_left, bar.center().y + 0.5),
                Align2::LEFT_CENTER,
                "搜索进程",
                prop(13.0),
                TEXT3,
            );
        }
        if resp_search.clicked() {
            self.nav.focus(ids::PROC_SEARCH);
            self.pending_actions.push(ids::PROC_SEARCH);
        }
        focus_ring(ui, &p, ids::PROC_SEARCH, main_rect, 10.0, focused_search);
        if has_query {
            let clear_rect = Rect::from_min_size(
                Pos2::new(bar.right() - 30.0, bar.top() + 6.0),
                egui::vec2(24.0, search_h - 12.0),
            );
            let resp_clear = ui.interact(clear_rect, Id::new(ids::PROC_SEARCH_CLEAR), Sense::click());
            let focused_clear = self.nav.register(ids::PROC_SEARCH_CLEAR, clear_rect);
            let hovered_clear = resp_clear.hovered();
            if hovered_clear || focused_clear {
                p.rect_filled(clear_rect, Rounding::same(7.0), CARD_HOVER);
            }
            draw_icon(
                &p,
                "close",
                clear_rect.center(),
                5.2,
                if hovered_clear || focused_clear { TEXT } else { TEXT2 },
                1.9,
            );
            if resp_clear.clicked() {
                self.nav.focus(ids::PROC_SEARCH_CLEAR);
                self.pending_actions.push(ids::PROC_SEARCH_CLEAR);
            }
            focus_ring(ui, &p, ids::PROC_SEARCH_CLEAR, clear_rect, 7.0, focused_clear);
        }
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::PROC_REFRESH,
            refresh_rect,
            true,
            BtnKind::Ghost,
            Some("refresh"),
            "刷新",
        ) {
            self.pending_actions.push(ids::PROC_REFRESH);
        }

        // ---------- 筛选：全部 / 已记忆 + 数量 ----------
        let filters_y = body.top() + search_h + 8.0;
        let chip_w = 92.0;
        let chip_h = 34.0;
        let all_rect = Rect::from_min_size(Pos2::new(body.left(), filters_y), egui::vec2(chip_w, chip_h));
        let mem_rect = Rect::from_min_size(
            Pos2::new(all_rect.right() + 8.0, filters_y),
            egui::vec2(chip_w, chip_h),
        );
        if choice_tile(
            ui,
            &p,
            &mut self.nav,
            ids::PROC_FILTER_ALL,
            all_rect,
            "全部",
            self.process_filter == ProcessFilter::All,
            true,
            BLUE,
        ) {
            self.pending_actions.push(ids::PROC_FILTER_ALL);
        }
        if choice_tile(
            ui,
            &p,
            &mut self.nav,
            ids::PROC_FILTER_MEM,
            mem_rect,
            "已记忆",
            self.process_filter == ProcessFilter::Memorized,
            true,
            BLUE,
        ) {
            self.pending_actions.push(ids::PROC_FILTER_MEM);
        }
        // 排序按钮（内存 → CPU → 名称循环）
        let sort_rect = Rect::from_min_size(
            Pos2::new(body.right() - 88.0, filters_y + 1.0),
            egui::vec2(88.0, chip_h - 2.0),
        );
        if button(
            ui,
            &p,
            &mut self.nav,
            ids::PROC_SORT,
            sort_rect,
            self.process_filter == ProcessFilter::All,
            BtnKind::Ghost,
            Some("tune"),
            self.process_sort.label(),
        ) {
            self.pending_actions.push(ids::PROC_SORT);
        }

        // 过滤后的数据（克隆轻量展示行，避免绘制期间与 self 可变借用冲突）
        let query = self.process_query.clone();
        let mut rows: Vec<ProcessRow> = Vec::new();
        let mut rules: Vec<(usize, RuleRow)> = Vec::new();
        match self.process_filter {
            ProcessFilter::All => {
                rows = self
                    .cpu_tune
                    .rows()
                    .iter()
                    .filter(|r| matches_query(&r.name, r.pid, &r.exe_path, &query))
                    .cloned()
                    .collect();
                match self.process_sort {
                    ProcessSort::Memory => rows.sort_by(|a, b| {
                        b.memory
                            .cmp(&a.memory)
                            .then_with(|| cmp_name_ci(&a.name, &b.name))
                            .then_with(|| a.pid.cmp(&b.pid))
                    }),
                    ProcessSort::Cpu => rows.sort_by(|a, b| {
                        b.cpu_pct
                            .total_cmp(&a.cpu_pct)
                            .then_with(|| b.memory.cmp(&a.memory))
                            .then_with(|| cmp_name_ci(&a.name, &b.name))
                            .then_with(|| a.pid.cmp(&b.pid))
                    }),
                    ProcessSort::Name => rows.sort_by(|a, b| {
                        cmp_name_ci(&a.name, &b.name)
                            .then_with(|| b.memory.cmp(&a.memory))
                            .then_with(|| a.pid.cmp(&b.pid))
                    }),
                }
                let cnt = if query.trim().is_empty() {
                    format!("{} 个进程", rows.len())
                } else {
                    format!("找到 {} 个", rows.len())
                };
                text_elided(
                    &p,
                    Pos2::new(sort_rect.left() - 8.0, filters_y + chip_h / 2.0),
                    Align2::RIGHT_CENTER,
                    &cnt,
                    prop(10.2),
                    TEXT3,
                    (sort_rect.left() - 8.0 - mem_rect.right() - 6.0).max(20.0),
                );
            }
            ProcessFilter::Memorized => {
                rules = self
                    .cpu_tune
                    .rules()
                    .into_iter()
                    .enumerate()
                    .filter(|(_, r)| matches_query(&r.name, 0, &r.exe_path, &query))
                    .collect();
                let cnt = format!("{} 条记忆", rules.len());
                text_elided(
                    &p,
                    Pos2::new(sort_rect.left() - 8.0, filters_y + chip_h / 2.0),
                    Align2::RIGHT_CENTER,
                    &cnt,
                    prop(10.2),
                    TEXT3,
                    (sort_rect.left() - 8.0 - mem_rect.right() - 6.0).max(20.0),
                );
            }
        }

        // ---------- 列表 ----------
        let list_top = filters_y + chip_h + 10.0;
        let list_rect = Rect::from_min_max(Pos2::new(body.left(), list_top), body.max);
        panel_card(&p, list_rect, CARD, BORDER);
        let view = list_rect.shrink(8.0);
        let view_h = view.height();
        let row_h = 58.0f32;
        let gap = 6.0f32;
        let stride = row_h + gap;
        let count = match self.process_filter {
            ProcessFilter::All => rows.len(),
            ProcessFilter::Memorized => rules.len(),
        };
        let total_h = (count as f32 * stride - gap).max(0.0);
        let max_scroll = (total_h - view_h).max(0.0);

        let track = Rect::from_min_max(
            Pos2::new(list_rect.right() - 9.0, list_rect.top() + 8.0),
            Pos2::new(list_rect.right(), list_rect.bottom() - 8.0),
        );
        // 焦点行仅在焦点变化（键盘 / 手柄移动）时滚入可见区域，避免与手动拖动打架
        if self.list_scroll.focus_changed(SCROLL_PROCESS, self.nav.current()) {
            if let Some(cur) = self.nav.current() {
                let focus_idx = match self.process_filter {
                    ProcessFilter::All if ids::is_proc_row(cur) => {
                        let pid = ids::proc_row_pid(cur);
                        rows.iter().position(|r| r.pid == pid)
                    }
                    ProcessFilter::Memorized if ids::is_proc_rule(cur) => {
                        let ridx = ids::proc_rule_idx(cur);
                        rules.iter().position(|(i, _)| *i == ridx)
                    }
                    _ => None,
                };
                if let Some(idx) = focus_idx {
                    let top = idx as f32 * stride;
                    if top < self.process_scroll {
                        self.process_scroll = top;
                    }
                    if top + row_h > self.process_scroll + view_h {
                        self.process_scroll = top + row_h - view_h;
                    }
                }
            }
        }
        let scroll_enabled = self.process_detail.is_none() && !self.process_search_modal;
        scroll_begin(
            ui,
            &mut self.list_scroll,
            SCROLL_PROCESS,
            view,
            track,
            &mut self.process_scroll,
            view_h,
            total_h,
            scroll_enabled,
        );
        self.process_scroll = self.process_scroll.clamp(0.0, max_scroll);
        let pointer_pos = ui.ctx().pointer_hover_pos();
        // 交互裁切到列表视口，避免半截滚出视口的行抢到上方控件的点击
        let prev_clip = ui.clip_rect();
        ui.set_clip_rect(prev_clip.intersect(view));

        if count == 0 {
            let empty = match self.process_filter {
                ProcessFilter::All => {
                    if !query.trim().is_empty() {
                        "没有匹配的进程".to_string()
                    } else if self.cpu_tune.rows().is_empty() {
                        "正在读取进程…".to_string()
                    } else {
                        "没有进程".to_string()
                    }
                }
                ProcessFilter::Memorized => {
                    if !query.trim().is_empty() {
                        "没有匹配的规则".to_string()
                    } else {
                        "还没有记忆的核心规则".to_string()
                    }
                }
            };
            p.text(
                Pos2::new(list_rect.center().x, list_rect.center().y),
                Align2::CENTER_CENTER,
                &empty,
                bold(13.0),
                TEXT2,
            );
        } else {
            let clipped = p.with_clip_rect(list_rect.shrink(2.0));
            for i in 0..count {
                let top = view.top() + i as f32 * stride - self.process_scroll;
                let rr = Rect::from_min_max(
                    Pos2::new(view.left(), top),
                    Pos2::new(view.right() - 6.0, top + row_h),
                );
                if rr.bottom() < view.top() - 4.0 || rr.top() > view.bottom() + 4.0 {
                    continue;
                }
                let (rid, name, path, pid, memory, cpu_pct, right_badge, icon_name, icon_color, is_protected) =
                    match self.process_filter {
                        ProcessFilter::All => {
                            let r = &rows[i];
                            let rid = ids::proc_row(r.pid);
                            let badge: Option<(String, Color32, Color32)> = if r.protected {
                                Some(("系统".to_string(), CARD3, TEXT3))
                            } else if let Some(n) = r.live_cores {
                                Some((format!("生效 {} 核", n), GREEN_BG, GREEN))
                            } else if let Some(n) = r.rule_cores {
                                Some((format!("记忆 {} 核", n), BLUE_BG, BLUE))
                            } else {
                                None
                            };
                            let ic = if r.rule_cores.is_some() || r.live_cores.is_some() {
                                "cpu"
                            } else {
                                "window"
                            };
                            (
                                rid,
                                r.name.clone(),
                                r.exe_path.clone(),
                                r.pid,
                                r.memory,
                                r.cpu_pct,
                                badge,
                                ic,
                                if r.rule_cores.is_some() || r.live_cores.is_some() { BLUE } else { TEXT2 },
                                r.protected,
                            )
                        }
                        ProcessFilter::Memorized => {
                            let (orig_idx, r) = &rules[i];
                            let rid = ids::proc_rule(*orig_idx);
                            let badge = (
                                format!("{} 核", r.cores),
                                BLUE_BG,
                                BLUE,
                            );
                            let path_line = r.exe_path.clone();
                            (
                                rid,
                                r.name.clone(),
                                path_line,
                                0,
                                0,
                                0.0,
                                Some(badge),
                                "cpu",
                                BLUE,
                                false,
                            )
                        }
                    };
                let resp = ui.interact(rr, Id::new(rid), Sense::click());
                let focused = self.nav.register(rid, rr);
                let hovered = pointer_pos
                    .map(|pos| rr.contains(pos) && view.contains(pos))
                    .unwrap_or(false);
                if resp.clicked()
                    && !self.list_scroll.click_blocked(SCROLL_PROCESS)
                    && pointer_pos.map(|pos| view.contains(pos)).unwrap_or(false)
                {
                    self.nav.focus(rid);
                    self.pending_actions.push(rid);
                }
                let fill = if hovered || focused { CARD_HOVER } else { CARD2 };
                let border = if focused {
                    FOCUS_BORDER
                } else if hovered {
                    BORDER_LIGHT
                } else {
                    alpha(BORDER, 190)
                };
                clipped.rect(rr, Rounding::same(10.0), fill, Stroke::new(1.0_f32, border));

                let icon_rect = Rect::from_min_size(
                    Pos2::new(rr.left() + 9.0, rr.top() + 11.0),
                    egui::vec2(36.0, 36.0),
                );
                clipped.rect_filled(icon_rect, Rounding::same(9.0), CARD3);
                draw_icon(&clipped, icon_name, icon_rect.center(), 8.8, icon_color, 1.8);

                let mut badge_w = 0.0;
                let line2 = match self.process_filter {
                    ProcessFilter::All => {
                        let mut s = format!("CPU {:.1}% · PID {} · {}", cpu_pct, pid, fmt_mem(memory));
                        if is_protected {
                            s.push_str(" · 系统关键进程");
                        } else if !path.is_empty() {
                            s.push_str(" · ");
                            s.push_str(&path);
                        }
                        s
                    }
                    ProcessFilter::Memorized => {
                        let running = rules[i].1.running;
                        let state = if running > 0 {
                            format!("运行中 {} 个", running)
                        } else {
                            "未运行".to_string()
                        };
                        format!("{} · {}", state, path)
                    }
                };
                if let Some((text, bg, fg)) = right_badge {
                    let w = pill(
                        &clipped,
                        Pos2::new(rr.right() - 8.0, rr.top() + 21.0),
                        Align2::RIGHT_CENTER,
                        &text,
                        bg,
                        fg,
                        9.2,
                    );
                    badge_w = w + 6.0;
                }
                let text_w = (rr.width() - 54.0 - badge_w - 8.0).max(52.0);
                text_elided(
                    &clipped,
                    Pos2::new(rr.left() + 53.0, rr.top() + 20.0),
                    Align2::LEFT_CENTER,
                    &name,
                    bold(12.2),
                    TEXT,
                    text_w,
                );
                text_elided(
                    &clipped,
                    Pos2::new(rr.left() + 53.0, rr.top() + 41.0),
                    Align2::LEFT_CENTER,
                    &line2,
                    prop(10.0),
                    TEXT2,
                    rr.width() - 62.0,
                );
                focus_ring(ui, &clipped, rid, rr, 10.0, focused);
            }
        }
        ui.set_clip_rect(prev_clip);
        scroll_draw(
            &p,
            &self.list_scroll,
            SCROLL_PROCESS,
            track,
            self.process_scroll,
            view_h,
            total_h,
        );

        let ctx = ui.ctx().clone();
        if self.process_detail.is_some() {
            self.draw_process_detail(&ctx, body);
        }
        if self.process_search_modal {
            self.draw_process_search(&ctx, body);
        }
    }

    // ============================================================ 搜索弹窗（可触屏点按 / 手柄选择 / 实体键盘）

    pub(super) fn open_process_search(&mut self, ctx: &Context) {
        self.native_input.blur();
        self.process_search_buf = self.process_query.clone();
        self.process_search_modal = true;
        self.modal_open_at = Instant::now();
        self.process_focus_pending = true;
        self.nav.reset_base();
        self.nav.focus(ids::PROC_SEARCH_OK);
        ctx.request_repaint();
    }

    pub(super) fn confirm_process_search(&mut self, ctx: &Context) {
        self.native_input.blur();
        self.process_query = self.process_search_buf.trim().to_string();
        self.process_search_buf.clear();
        self.process_search_modal = false;
        self.process_scroll = 0.0;
        self.nav.reset_base();
        self.nav.focus(ids::PROC_SEARCH);
        ctx.request_repaint();
    }

    pub(super) fn cancel_process_search(&mut self, ctx: &Context) {
        self.native_input.blur();
        self.process_search_buf.clear();
        self.process_search_modal = false;
        self.nav.reset_base();
        self.nav.focus(ids::PROC_SEARCH);
        ctx.request_repaint();
    }

    pub(super) fn handle_process_search_action(&mut self, id: u64, ctx: &Context) {
        match id {
            ids::PROC_SEARCH_OK => self.confirm_process_search(ctx),
            ids::PROC_SEARCH_CANCEL => self.cancel_process_search(ctx),
            ids::PROC_SEARCH_BACKSPACE => {
                self.process_search_buf.pop();
                self.process_focus_pending = true;
                ctx.request_repaint();
            }
            ids::PROC_SEARCH_CLEARBUF => {
                self.process_search_buf.clear();
                self.process_focus_pending = true;
                ctx.request_repaint();
            }
            ids::PANEL_HIDE => self.hide_panel(ctx),
            _ if ids::is_proc_key(id) => {
                if let Some(ch) = key_char(ids::proc_key_idx(id)) {
                    if self.process_search_buf.len() < 120 {
                        self.process_search_buf.push(ch);
                    }
                    self.process_focus_pending = true;
                }
                ctx.request_repaint();
            }
            _ => {}
        }
    }

    fn draw_process_search(&mut self, ctx: &Context, area: Rect) {
        let cw = (area.width() - 8.0).max(300.0);
        let inner_w = cw - 28.0;
        let kb_gap = 4.0f32;
        let key_rows_n = KEY_ROWS.len();
        let key_h = 34.0f32;
        let kb_h = key_rows_n as f32 * key_h + (key_rows_n as f32 - 1.0) * kb_gap;
        let header_h = 86.0f32;
        let btn_y_off = header_h + kb_h + 12.0;
        let card_h = btn_y_off + 42.0 + 14.0;
        let t = if animations_enabled() && self.modal_kind == 7 {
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
        let mut buf = std::mem::take(&mut self.process_search_buf);
        self.process_focus_pending = false;
        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;
        let native = &mut self.native_input;
        let key_total = key_count();
        egui::Area::new(Id::new("process_search_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(
                    area,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8),
                );
                let _ = ui.interact(area, Id::new(0x2CFF_FFF1u64), Sense::click());
                p.rect(card, Rounding::same(12.0), CARD, Stroke::new(1.0_f32, alpha(BLUE, 190)));

                p.text(
                    Pos2::new(card.left() + 14.0, card.top() + 24.0),
                    Align2::LEFT_CENTER,
                    "搜索进程",
                    bold(15.5),
                    TEXT,
                );

                let edit_rect = Rect::from_min_size(
                    Pos2::new(card.left() + 14.0, card.top() + 40.0),
                    egui::vec2(inner_w, 40.0),
                );
                p.rect(edit_rect, Rounding::same(9.0), CARD3, Stroke::new(1.0_f32, BORDER_LIGHT));
                let editing = native.field(
                    ui,
                    0x5F00_0020,
                    edit_rect,
                    &mut buf,
                    "进程名 / PID / 路径",
                    super::native_input::FieldOpts::normal(120, 13.0),
                );
                if editing {
                    p.rect(edit_rect, Rounding::same(9.0), Color32::TRANSPARENT, Stroke::new(1.4_f32, BLUE));
                } else {
                    super::native_input::paint_field_text(
                        &p,
                        Rect::from_min_max(
                            Pos2::new(edit_rect.left() + 12.0, edit_rect.top() + 1.0),
                            Pos2::new(edit_rect.right() - 12.0, edit_rect.bottom() - 1.0),
                        ),
                        &buf,
                        "进程名 / PID / 路径",
                        false,
                        prop(13.0),
                        TEXT,
                        TEXT3,
                    );
                }

                // 屏幕键盘：10 列等宽按键
                let kcols = 10.0f32;
                let kw = ((inner_w - kb_gap * (kcols - 1.0)) / kcols).max(22.0);
                let kb_top = card.top() + header_h;
                let mut idx_base = 0usize;
                for (ri, row) in KEY_ROWS.iter().enumerate() {
                    let chars: Vec<char> = row.chars().collect();
                    let row_w = chars.len() as f32 * kw + (chars.len() as f32 - 1.0) * kb_gap;
                    let start_x = card.left() + 14.0 + ((inner_w - row_w) / 2.0).max(0.0);
                    let y = kb_top + ri as f32 * (key_h + kb_gap);
                    for (ci, ch) in chars.iter().enumerate() {
                        let idx = idx_base + ci;
                        if idx >= key_total {
                            break;
                        }
                        let kr = Rect::from_min_size(
                            Pos2::new(start_x + ci as f32 * (kw + kb_gap), y),
                            egui::vec2(kw, key_h),
                        );
                        let kid = ids::proc_key(idx);
                        if choice_tile(ui, &p, nav, kid, kr, &key_label(*ch), false, true, BLUE) {
                            clicks.push(kid);
                        }
                    }
                    idx_base += chars.len();
                }

                // 底部按钮：清空 / 删除 / 取消 / 搜索
                let bgap = 6.0f32;
                let bw = (inner_w - bgap * 3.0) / 4.0;
                let by = card.top() + btn_y_off;
                let b1 = Rect::from_min_size(Pos2::new(card.left() + 14.0, by), egui::vec2(bw, 42.0));
                let b2 = Rect::from_min_size(Pos2::new(b1.right() + bgap, by), egui::vec2(bw, 42.0));
                let b3 = Rect::from_min_size(Pos2::new(b2.right() + bgap, by), egui::vec2(bw, 42.0));
                let b4 = Rect::from_min_size(Pos2::new(b3.right() + bgap, by), egui::vec2(bw, 42.0));
                if button(ui, &p, nav, ids::PROC_SEARCH_CLEARBUF, b1, true, BtnKind::Ghost, None, "清空") {
                    clicks.push(ids::PROC_SEARCH_CLEARBUF);
                }
                if button(ui, &p, nav, ids::PROC_SEARCH_BACKSPACE, b2, true, BtnKind::Soft, None, "删除") {
                    clicks.push(ids::PROC_SEARCH_BACKSPACE);
                }
                if button(ui, &p, nav, ids::PROC_SEARCH_CANCEL, b3, true, BtnKind::Ghost, None, "取消") {
                    clicks.push(ids::PROC_SEARCH_CANCEL);
                }
                if button(ui, &p, nav, ids::PROC_SEARCH_OK, b4, true, BtnKind::Primary, None, "搜索") {
                    clicks.push(ids::PROC_SEARCH_OK);
                }
            });
        self.process_search_buf = buf;
        for cid in clicks {
            self.pending_actions.push(cid);
        }
    }

    // ============================================================ 进程详情弹窗（N→1 核心选择 / 清除记忆）

    fn open_process_detail(&mut self, d: ProcessDetail, ctx: &Context) {
        let all = self.cpu_tune.all_cores().max(1);
        let can_set = !d.protected && !d.exe_path.trim().is_empty();
        let sel = if can_set {
            self.cpu_tune
                .rule_for_exe(&d.exe_path)
                .unwrap_or(all)
        } else {
            all
        };
        self.process_detail = Some(d);
        self.modal_open_at = Instant::now();
        self.nav.reset_base();
        if can_set {
            self.nav.focus(ids::proc_core(sel));
        } else {
            self.nav.focus(ids::PROC_DETAIL_CLOSE);
        }
        ctx.request_repaint();
    }

    pub(super) fn close_process_detail(&mut self, ctx: &Context) {
        self.process_detail = None;
        self.nav.reset_base();
        self.nav.focus(ids::PROC_SEARCH);
        ctx.request_repaint();
    }

    pub(super) fn handle_process_detail_action(&mut self, id: u64, ctx: &Context) {
        match id {
            ids::PANEL_HIDE => self.hide_panel(ctx),
            ids::PROC_DETAIL_CLOSE => self.close_process_detail(ctx),
            ids::PROC_DETAIL_CLEAR => {
                let Some(d) = self.process_detail.clone() else {
                    return;
                };
                self.process_detail = None;
                self.cpu_tune.clear_rule(&d.exe_path);
                self.drain_cpu_toasts();
                self.cpu_tune.request_scan();
                self.nav.reset_base();
                self.nav.focus(ids::PROC_SEARCH);
                ctx.request_repaint();
            }
            _ if ids::is_proc_core(id) => {
                let Some(d) = self.process_detail.clone() else {
                    return;
                };
                if d.protected || d.exe_path.trim().is_empty() {
                    return;
                }
                let cores = ids::proc_core_n(id);
                self.process_detail = None;
                self.cpu_tune.set_rule(&d.exe_path, cores);
                self.drain_cpu_toasts();
                self.cpu_tune.request_scan();
                self.nav.reset_base();
                self.nav.focus(ids::PROC_SEARCH);
                ctx.request_repaint();
            }
            _ => {}
        }
    }

    fn draw_process_detail(&mut self, ctx: &Context, area: Rect) {
        let Some(d) = self.process_detail.clone() else {
            return;
        };
        let cw = (area.width() - 24.0).max(300.0);
        let all = self.cpu_tune.all_cores().max(1);
        let rule = self.cpu_tune.rule_for_exe(&d.exe_path);
        let sel = rule.unwrap_or(all);
        let can_set = !d.protected && !d.exe_path.trim().is_empty();
        let core_count = all as usize;
        let cols = core_count.min(8).max(1);
        let rows = (core_count + cols - 1) / cols;
        let grid_top_off = 132.0f32;
        let tile_h = 38.0f32;
        let rgap = 4.0f32;
        let grid_h = if can_set {
            rows as f32 * tile_h + (rows as f32 - 1.0).max(0.0) * rgap
        } else {
            0.0
        };
        let bottom_off = if can_set { grid_top_off + grid_h + 14.0 } else { 132.0 };
        let card_h = bottom_off + 44.0 + 14.0;
        let t = if animations_enabled() && self.modal_kind == 6 {
            ease_out_cubic((self.modal_open_at.elapsed().as_secs_f32() / 0.14).min(1.0))
        } else {
            1.0
        };
        if t < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        let card = Rect::from_center_size(
            area.center() + egui::vec2(0.0, (1.0 - t) * 16.0),
            egui::vec2(cw, card_h.min(area.height() - 8.0)),
        );
        let name = if !d.exe_path.trim().is_empty() {
            display_from_path(&d.exe_path)
        } else if !d.name.trim().is_empty() {
            d.name.clone()
        } else {
            "未知进程".to_string()
        };
        let mut clicks: Vec<u64> = Vec::new();
        let nav = &mut self.nav;
        egui::Area::new(Id::new("process_detail_modal"))
            .order(Order::Foreground)
            .fixed_pos(area.min)
            .show(ctx, |ui| {
                ui.set_min_size(area.size());
                let p = ui.painter().clone();
                p.rect_filled(
                    area,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(4, 5, 7, (214.0 * t) as u8),
                );
                let _ = ui.interact(area, Id::new(0x2CFF_FFF2u64), Sense::click());
                p.rect(
                    card,
                    Rounding::same(12.0),
                    CARD,
                    Stroke::new(
                        1.0_f32,
                        if d.protected {
                            alpha(AMBER, 190)
                        } else {
                            alpha(BLUE, 190)
                        },
                    ),
                );

                let it = Rect::from_min_size(
                    Pos2::new(card.left() + 16.0, card.top() + 16.0),
                    egui::vec2(42.0, 42.0),
                );
                p.rect_filled(
                    it,
                    Rounding::same(10.0),
                    if d.protected { AMBER_BG } else { BLUE_BG },
                );
                draw_icon(
                    &p,
                    if d.protected { "lock" } else { "cpu" },
                    it.center(),
                    10.2,
                    if d.protected { AMBER } else { BLUE },
                    1.9,
                );
                let title_w = cw - 82.0 - 70.0;
                text_elided(
                    &p,
                    Pos2::new(card.left() + 68.0, card.top() + 28.0),
                    Align2::LEFT_CENTER,
                    &name,
                    bold(14.5),
                    TEXT,
                    title_w.max(60.0),
                );
                let sub = if d.rule_only {
                    "已记忆规则".to_string()
                } else {
                    format!("PID {}", d.pid)
                };
                p.text(
                    Pos2::new(card.left() + 68.0, card.top() + 48.0),
                    Align2::LEFT_CENTER,
                    &sub,
                    prop(10.4),
                    TEXT2,
                );
                if d.protected {
                    pill(
                        &p,
                        Pos2::new(card.right() - 16.0, card.top() + 31.0),
                        Align2::RIGHT_CENTER,
                        "系统保护",
                        AMBER_BG,
                        AMBER,
                        9.6,
                    );
                } else if rule.is_some() {
                    pill(
                        &p,
                        Pos2::new(card.right() - 16.0, card.top() + 31.0),
                        Align2::RIGHT_CENTER,
                        "已记忆",
                        BLUE_BG,
                        BLUE,
                        9.6,
                    );
                }

                let info = Rect::from_min_size(
                    Pos2::new(card.left() + 14.0, card.top() + 68.0),
                    egui::vec2(cw - 28.0, 46.0),
                );
                p.rect(info, Rounding::same(9.0), CARD2, Stroke::new(1.0_f32, BORDER));
                let path_line = if d.exe_path.trim().is_empty() {
                    "无法读取程序路径".to_string()
                } else {
                    d.exe_path.clone()
                };
                text_elided(
                    &p,
                    Pos2::new(info.left() + 10.0, info.top() + 15.0),
                    Align2::LEFT_CENTER,
                    &path_line,
                    prop(10.2),
                    if d.exe_path.trim().is_empty() { AMBER } else { TEXT2 },
                    info.width() - 20.0,
                );
                let state_line = if d.protected {
                    "系统关键进程，禁止限制核心".to_string()
                } else if d.exe_path.trim().is_empty() {
                    "无路径，无法按程序记忆".to_string()
                } else if d.rule_only {
                    "未运行 · 启动时自动应用".to_string()
                } else {
                    format!("本机 {} 个物理核", all)
                };
                text_elided(
                    &p,
                    Pos2::new(info.left() + 10.0, info.top() + 32.0),
                    Align2::LEFT_CENTER,
                    &state_line,
                    prop(10.0),
                    if d.protected { AMBER } else { TEXT3 },
                    info.width() - 20.0,
                );

                if can_set {
                    let gcols = cols as f32;
                    let cgap = 4.0f32;
                    let tw = (cw - 28.0 - cgap * (gcols - 1.0)) / gcols;
                    let opts: Vec<u8> = (1..=all).rev().collect();
                    for (i, c) in opts.iter().enumerate() {
                        let r = i / cols;
                        let col = i % cols;
                        let tr = Rect::from_min_size(
                            Pos2::new(
                                card.left() + 14.0 + col as f32 * (tw + cgap),
                                card.top() + grid_top_off + r as f32 * (tile_h + rgap),
                            ),
                            egui::vec2(tw, tile_h),
                        );
                        let cid = ids::proc_core(*c);
                        if choice_tile(
                            ui,
                            &p,
                            nav,
                            cid,
                            tr,
                            &format!("{}", c),
                            sel == *c,
                            true,
                            BLUE,
                        ) {
                            clicks.push(cid);
                        }
                    }
                }

                let by = card.top() + bottom_off;
                if can_set && rule.is_some() {
                    let bw = (cw - 28.0 - 8.0) / 2.0;
                    let clear_rect = Rect::from_min_size(Pos2::new(card.left() + 14.0, by), egui::vec2(bw, 44.0));
                    let close_rect = Rect::from_min_size(Pos2::new(clear_rect.right() + 8.0, by), egui::vec2(bw, 44.0));
                    if button(ui, &p, nav, ids::PROC_DETAIL_CLEAR, clear_rect, true, BtnKind::Danger, None, "清除记忆") {
                        clicks.push(ids::PROC_DETAIL_CLEAR);
                    }
                    if button(ui, &p, nav, ids::PROC_DETAIL_CLOSE, close_rect, true, BtnKind::Ghost, None, "关闭") {
                        clicks.push(ids::PROC_DETAIL_CLOSE);
                    }
                } else {
                    let close_rect = Rect::from_min_size(Pos2::new(card.left() + 14.0, by), egui::vec2(cw - 28.0, 44.0));
                    if button(ui, &p, nav, ids::PROC_DETAIL_CLOSE, close_rect, true, BtnKind::Ghost, None, "关闭") {
                        clicks.push(ids::PROC_DETAIL_CLOSE);
                    }
                }
            });
        for cid in clicks {
            self.pending_actions.push(cid);
        }
    }

    // ============================================================ 页面动作分发

    pub(super) fn handle_process_action(&mut self, id: u64, ctx: &Context) -> bool {
        match id {
            ids::PROC_SEARCH => {
                self.open_process_search(ctx);
                true
            }
            ids::PROC_SEARCH_CLEAR => {
                if self.process_query.is_empty() {
                    return false;
                }
                self.process_query.clear();
                self.process_scroll = 0.0;
                self.nav.reset_base();
                self.nav.focus(ids::PROC_SEARCH);
                ctx.request_repaint();
                true
            }
            ids::PROC_REFRESH => {
                self.cpu_tune.request_scan();
                ctx.request_repaint();
                true
            }
            ids::PROC_FILTER_ALL => {
                if self.process_filter != ProcessFilter::All {
                    self.process_filter = ProcessFilter::All;
                    self.list_scroll.cancel_for(SCROLL_PROCESS);
                    self.process_scroll = 0.0;
                    self.nav.reset_base();
                    self.nav.focus(ids::PROC_FILTER_ALL);
                    ctx.request_repaint();
                }
                true
            }
            ids::PROC_FILTER_MEM => {
                if self.process_filter != ProcessFilter::Memorized {
                    self.process_filter = ProcessFilter::Memorized;
                    self.list_scroll.cancel_for(SCROLL_PROCESS);
                    self.process_scroll = 0.0;
                    self.nav.reset_base();
                    self.nav.focus(ids::PROC_FILTER_MEM);
                    ctx.request_repaint();
                }
                true
            }
            ids::PROC_SORT => {
                if self.process_filter == ProcessFilter::All {
                    self.process_sort = self.process_sort.next();
                    self.process_scroll = 0.0;
                    self.list_scroll.cancel_for(SCROLL_PROCESS);
                    self.nav.focus(ids::PROC_SORT);
                    ctx.request_repaint();
                }
                true
            }
            _ if ids::is_proc_row(id) => {
                let pid = ids::proc_row_pid(id);
                if let Some(r) = self.cpu_tune.rows().iter().find(|r| r.pid == pid).cloned() {
                    self.open_process_detail(
                        ProcessDetail {
                            pid: r.pid,
                            name: r.name,
                            exe_path: r.exe_path,
                            protected: r.protected,
                            rule_only: false,
                        },
                        ctx,
                    );
                    true
                } else {
                    false
                }
            }
            _ if ids::is_proc_rule(id) => {
                let idx = ids::proc_rule_idx(id);
                let rules = self.cpu_tune.rules();
                if let Some(r) = rules.get(idx).cloned() {
                    self.open_process_detail(
                        ProcessDetail {
                            pid: 0,
                            name: r.name,
                            exe_path: r.exe_path,
                            protected: false,
                            rule_only: true,
                        },
                        ctx,
                    );
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

/// 供 mod.rs 的模态输入分发约束焦点使用。
pub(super) fn modal_item(id: u64, search_open: bool) -> bool {
    if search_open {
        is_search_modal_item(id)
    } else {
        is_detail_modal_item(id)
    }
}