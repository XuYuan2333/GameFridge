//! 游戏进程扫描 + 当前目标选择（供总览 / 冰箱 / 锁帧页共用同一份「当前目标」）。
use crate::fridge;
use crate::native::{self, WindowEntry};
use crate::store::{FrozenRecord, Settings};
use std::collections::HashSet;

pub struct Monitor {
    pub entries: Vec<WindowEntry>,
    pub frozen: Option<FrozenRecord>,
    pub manual_pid: u32,
    pub target_pid: u32,
    hidden: HashSet<String>,
    last_sig: String,
}

impl Monitor {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            frozen: None,
            manual_pid: 0,
            target_pid: 0,
            hidden: native::hidden_window_names(),
            last_sig: String::new(),
        }
    }

    fn non_game(name: &str) -> bool {
        const NON_GAME: &[&str] = &[
            "chrome", "msedge", "firefox", "opera", "brave", "vivaldi", "iexplore",
            "360chrome", "qqbrowser", "steam", "steamwebhelper", "epicgameslauncher",
            "eadesktop", "origin", "ubisoftconnect", "upc", "battlenet", "weixin", "wechat",
            "qq", "telegram", "discord", "kook", "yy", "dingtalk", "wemeet", "feishu", "lark",
            "notepad", "wordpad", "winword", "excel", "powerpnt", "wps", "et", "wpp", "code",
            "devenv", "notepad++", "everything", "7zfm", "winrar", "thunder", "baidunetdisk",
            "gamefridge", "gametoolbox", "halodeck", "armourycrate", "armourycratese", "acse",
            "myasus", "xbox", "xboxapp",
        ];
        let lower = name.to_lowercase();
        NON_GAME.contains(&lower.as_str())
    }

    pub fn is_likely_game(e: &WindowEntry) -> bool {
        if e.fullscreen {
            return true;
        }
        if Self::non_game(&e.name) {
            return false;
        }
        e.ws >= 200 * 1024 * 1024
    }

    fn find_last_target<'a>(&self, entries: &'a [WindowEntry], settings: &Settings) -> Option<&'a WindowEntry> {
        let last_name = settings.last_target_name.as_str();
        let last_path = settings.last_target_path.as_str();
        if last_name.is_empty() && last_path.is_empty() {
            return None;
        }
        let mut fallback = None;
        for e in entries {
            if !last_path.is_empty() && e.exe_path.eq_ignore_ascii_case(last_path) {
                return Some(e);
            }
            if !last_name.is_empty()
                && e.name.eq_ignore_ascii_case(last_name)
                && fallback.is_none()
            {
                fallback = Some(e);
            }
        }
        fallback
    }

    /// 重新扫描窗口与冻结记录。返回「目标/列表有变化」。
    pub fn refresh(&mut self, settings: &Settings, force: bool) -> bool {
        self.entries = native::scan_game_windows(&self.hidden);
        self.frozen = fridge::load_valid_frozen();

        if self.manual_pid > 0 && !self.entries.iter().any(|e| e.pid == self.manual_pid) {
            self.manual_pid = 0;
        }

        if let Some(f) = &self.frozen {
            self.target_pid = f.pid;
        } else if self.manual_pid > 0 {
            self.target_pid = self.manual_pid;
        } else if let Some(fg) = self.entries.iter().find(|e| e.is_foreground && Self::is_likely_game(e)) {
            self.target_pid = fg.pid;
        } else if let Some(last) = self.find_last_target(&self.entries, settings) {
            self.target_pid = last.pid;
        } else {
            let likely = self
                .entries
                .iter()
                .find(|e| Self::is_likely_game(e))
                .or_else(|| self.entries.first());
            self.target_pid = likely.map(|e| e.pid).unwrap_or(0);
        }

        // 冻结中的进程不在窗口列表里也能当目标（显示冻结卡片用）
        let sig = self.compute_signature();
        if force || sig != self.last_sig {
            self.last_sig = sig;
            true
        } else {
            false
        }
    }

    fn compute_signature(&self) -> String {
        let mut s = String::new();
        s.push_str(&format!(
            "{}|{}|{}|",
            self.target_pid,
            self.manual_pid,
            self.frozen
                .as_ref()
                .map(|f| format!("{}:{}", f.pid, f.released_ram_mb))
                .unwrap_or_else(|| "-".into())
        ));
        for e in &self.entries {
            s.push_str(&format!(
                "{},{},{},{},{},{:x};",
                e.pid,
                e.name,
                e.title,
                e.ws / (8 * 1024 * 1024),
                e.fullscreen as u8,
                e.is_foreground as u8
            ));
        }
        s
    }

    pub fn target(&self) -> Option<&WindowEntry> {
        self.entries.iter().find(|e| e.pid == self.target_pid)
    }

    pub fn select_manual(&mut self, pid: u32, settings: &Settings) {
        if pid == 0 || self.manual_pid == pid {
            return;
        }
        self.manual_pid = pid;
        self.refresh(settings, true);
    }

    pub fn clear_manual(&mut self, settings: &Settings) {
        if self.manual_pid == 0 {
            return;
        }
        self.manual_pid = 0;
        self.refresh(settings, true);
    }

    pub fn matches(e: &WindowEntry, filter: &str) -> bool {
        if filter.is_empty() {
            return true;
        }
        let f = filter.to_lowercase();
        e.name.to_lowercase().contains(&f)
            || e.title.to_lowercase().contains(&f)
            || e.pid.to_string().contains(&f)
    }
}