//! 游戏进程扫描 + 当前目标选择（供总览 / 冰箱 / 锁帧页共用同一份「当前目标」）。
//!
//! 识别策略参考社区开源项目：
//! - HaloDeck RunningGameTracker：优先匹配已安装游戏库；前景切到桌面 / 启动器 / 工具箱时
//!   只要上一个游戏进程还活着就保持目标（不丢目标）；忽略浏览器、启动器、系统外壳与开发工具；
//! - Handheld Companion ProcessManager：严格过滤受限进程 / 壳层，ApplicationFrameHost 托管的
//!   UWP 窗口解析成真正的应用进程（在 native.rs 中完成）。
//!
//! 在以上基础上彻底去掉了旧实现「全屏就一定是游戏」和「找不到目标就随便抓列表第一个」的兜底，
//! 避免 Steam 大屏、浏览器全屏、Xbox 全屏体验首页等被当成游戏。
use crate::fridge;
use crate::gamelib::{self, GameLibrary};
use crate::native::{self, WindowEntry};
use crate::store::{FrozenRecord, Settings};
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const LIBRARY_RESCAN_INTERVAL: Duration = Duration::from_secs(600);
const LIKELY_GAME_WS: u64 = 200 * 1024 * 1024;
/// 前景进程（用户正在操作的那个）额外放宽到 64 MB：参考 HaloDeck / Handheld Companion，
/// 小体量独立游戏、模拟器常常不到 200 MB。呼出面板前会先抓一次前景快照。
const FOREGROUND_GAME_WS: u64 = 64 * 1024 * 1024;

pub struct Monitor {
    pub entries: Vec<WindowEntry>,
    pub frozen: Option<FrozenRecord>,
    pub manual_pid: u32,
    pub target_pid: u32,
    hidden: HashSet<String>,
    last_sig: String,
    /// 自动追踪到的当前游戏 PID（不包含手动指定 / 冻结覆盖）
    active_pid: u32,
    /// 当前自动目标的快照：窗口暂时消失（例如未知游戏被最小化）时凭 PID 存活继续保留
    active_cache: Option<WindowEntry>,
    library: GameLibrary,
    lib_rx: Option<Receiver<GameLibrary>>,
    lib_started: Instant,
}

impl Monitor {
    pub fn new() -> Self {
        let mut monitor = Self {
            entries: Vec::new(),
            frozen: None,
            manual_pid: 0,
            target_pid: 0,
            hidden: native::hidden_window_names(),
            last_sig: String::new(),
            active_pid: 0,
            active_cache: None,
            library: GameLibrary::default(),
            lib_rx: None,
            lib_started: Instant::now(),
        };
        monitor.start_library_scan();
        monitor
    }

    fn start_library_scan(&mut self) {
        if self.lib_rx.is_some() {
            return;
        }
        self.lib_started = Instant::now();
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("gamelib-scan".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let lib = gamelib::scan_library();
                let _ = tx.send(lib);
            });
        self.lib_rx = if spawned.is_ok() { Some(rx) } else { None };
    }

    /// 外部主动请求重新扫描游戏库（冰箱页「刷新」/ 首页「刷新识别」）。
    pub fn rescan_library(&mut self) {
        if self.lib_rx.is_none() {
            self.start_library_scan();
        }
    }

    fn poll_library(&mut self) {
        let mut finished = false;
        if let Some(rx) = &self.lib_rx {
            match rx.try_recv() {
                Ok(lib) => {
                    self.library = lib;
                    finished = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                }
            }
        }
        if finished {
            self.lib_rx = None;
            self.lib_started = Instant::now();
        }
        if self.lib_rx.is_none() && self.lib_started.elapsed() >= LIBRARY_RESCAN_INTERVAL {
            self.start_library_scan();
        }
    }

    fn annotate_library(&mut self) {
        if self.library.games.is_empty() {
            return;
        }
        for e in &mut self.entries {
            if let Some(g) = self.library.match_exe(&e.exe_path) {
                e.known_game = true;
                e.platform = g.platform.to_string();
            }
        }
    }

    fn non_game(name: &str) -> bool {
        const NON_GAME: &[&str] = &[
            // 浏览器 / WebView
            "chrome", "msedge", "msedgewebview2", "firefox", "opera", "opera_gx", "brave",
            "vivaldi", "iexplore", "360chrome", "360se", "qqbrowser", "sogouexplorer",
            "waterfox",
            // 游戏平台 / 启动器 / 商店 / 第三方前端
            "steam", "steamwebhelper", "steamservice", "gameoverlayui", "gameoverlayui64",
            "epicgameslauncher", "epicwebhelper", "eadesktop", "ealauncher",
            "eabackgroundservice", "origin", "ubisoftconnect", "upc", "ubisoftgamelauncher",
            "battlenet", "blizzardbrowser", "galaxyclient", "gogalaxy",
            "gog galaxy notifications renderer", "xbox", "xboxapp", "xboxpcapp", "xboxpcappft",
            "xboxgamebar", "xboxgamebarwidgets", "gamebar", "gamebarftserver",
            "gamebarpresencewriter", "xboxgameoverlay", "gamingservices", "gamingservicesui",
            "playnite", "playnite.fullscreenapp", "playnite.desktopapp", "wegame",
            "wegameapp", "tgp", "riotclient", "riotclientux", "rockstargameslauncher",
            "rockstarsocialclub", "socialclubhelper", "rockstarservice",
            "bethesdalanetlauncher", "paradoxlauncher", "dmmgameplayer", "itch", "itchio",
            "minecraftlauncher", "hmcl", "amazon games", "desktopapplauncher",
            // 系统外壳 / 系统工具
            "explorer", "shellhost", "shellexperiencehost", "searchapp", "searchhost",
            "startmenuexperiencehost", "textinputhost", "applicationframehost",
            "systemsettings", "lockapp", "taskmgr", "mmc", "control", "cmd", "powershell",
            "pwsh", "windowsterminal", "openconsole", "conhost", "regedit", "registry",
            "taskhostw", "dwm", "csrss", "winlogon", "svchost", "sihost", "ctfmon",
            "runtimebroker", "todesk", "sunlogin", "rustdesk", "anydesk", "teamviewer",
            // 通讯 / 办公 / 影音 / 下载
            "weixin", "wechat", "qq", "qqnt", "telegram", "discord", "kook", "yy",
            "dingtalk", "wemeet", "feishu", "lark", "teams", "ms-teams", "zoom", "skype",
            "slack", "whatsapp", "signal", "notepad", "notepad++", "wordpad", "winword",
            "excel", "powerpnt", "onenote", "outlook", "wps", "et", "wpp", "acrobat",
            "acrord32", "foxitreader", "everything", "7zfm", "winrar", "bandizip",
            "thunder", "baidunetdisk", "aliyundrive", "cloudmusic", "qqmusic", "kuwo",
            "kugou", "spotify", "potplayer", "potplayermini", "potplayermini64", "vlc",
            "mpv", "bilibili", "iqiyi", "youku", "obs", "obs32", "obs64", "streamlabs",
            "voicemeeter", "voicemeeterpro", "voicemeeter8", "audiorelay", "notion",
            "obsidian", "typora",
            // 开发工具 / 游戏工具 / 监控软件 / 自家进程
            "code", "code - insiders", "cursor", "devenv", "idea64", "pycharm64",
            "webstorm64", "goland64", "rider64", "antigravity", "python", "pythonw", "node",
            "java", "javaw", "ffmpeg", "ffprobe", "rtss", "rtsscli", "msiafterburner",
            "afterburner", "hwinfo64", "hwinfo32", "hwmonitor", "cpuz", "gpuz",
            "armourycrate", "armourycratese", "acse", "asusosd", "myasus", "ghelper",
            "handheldcompanion", "halodeck", "losslessscaling", "magpie", "gamefridge",
            "gametoolbox",
        ];
        let lower = name.trim().to_lowercase();
        let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
        NON_GAME.contains(&stem)
    }

    /// 参考 HaloDeck：Windows 目录、Microsoft Store 系统应用、Edge、每用户安装的桌面程序
    /// 都不按“即兴游戏”处理（已安装游戏库命中的除外，在 is_likely_game 里最先放行）。
    fn non_game_path(path: &str) -> bool {
        if path.is_empty() {
            return false;
        }
        let lower = path.to_ascii_lowercase().replace('/', "\\");
        lower.contains("\\windows\\")
            || lower.contains("\\windowsapps\\microsoft.")
            || lower.contains("\\microsoft\\edge\\")
            || lower.contains("\\appdata\\local\\programs\\")
    }

    pub fn is_likely_game(e: &WindowEntry) -> bool {
        if e.known_game {
            return true;
        }
        if e.minimized {
            return false;
        }
        if Self::non_game(&e.name) || Self::non_game_path(&e.exe_path) {
            return false;
        }
        // 用户正在操作的前景窗口（呼出工具箱前抓取）放宽到 64 MB，覆盖小型窗口化游戏 / 模拟器
        if e.is_foreground && e.ws >= FOREGROUND_GAME_WS {
            return true;
        }
        e.fullscreen || e.ws >= LIKELY_GAME_WS
    }

    fn game_rank(e: &WindowEntry) -> (u8, u8, u8, u64) {
        (
            e.known_game as u8,
            e.fullscreen as u8,
            (!e.minimized) as u8,
            e.ws,
        )
    }

    fn find_last_target<'a>(
        &self,
        entries: &'a [WindowEntry],
        settings: &Settings,
    ) -> Option<&'a WindowEntry> {
        let last_name = settings.last_target_name.as_str();
        let last_path = settings.last_target_path.as_str();
        if last_name.is_empty() && last_path.is_empty() {
            return None;
        }
        let mut fallback = None;
        for e in entries {
            // 上次保存的目标也必须是“游戏”，避免把以前手动冻结的浏览器 / 记事本捡回来
            if !Self::is_likely_game(e) {
                continue;
            }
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

    /// 更新自动追踪的当前游戏：
    /// 1. 前景是游戏（游戏库命中或满足兜底规则）→ 立刻切过去；
    /// 2. 前景是桌面 / 工具箱自己 / 启动器 / 浏览器等非游戏 → 只要上一个游戏还活着就保持不变；
    /// 3. 上一个游戏退出了 → 先找记住的上次目标，再找仍在后台运行的游戏；
    /// 4. 都没有 → 0（界面显示「未检测到游戏」，不再随便把列表第一项当目标）。
    fn update_active(&mut self, settings: &Settings) {
        if let Some(fg) = self
            .entries
            .iter()
            .find(|e| e.is_foreground && Self::is_likely_game(e))
            .cloned()
        {
            self.active_pid = fg.pid;
            self.active_cache = Some(fg);
            return;
        }
        if self.active_pid != 0 {
            if let Some(cur) = self.entries.iter().find(|e| e.pid == self.active_pid).cloned() {
                self.active_cache = Some(cur);
                return;
            }
        }
        self.active_pid = 0;
        self.active_cache = None;
        if let Some(last) = self.find_last_target(&self.entries, settings).cloned() {
            self.active_pid = last.pid;
            self.active_cache = Some(last);
            return;
        }
        if let Some(best) = self
            .entries
            .iter()
            .filter(|e| Self::is_likely_game(e))
            .max_by_key(|e| Self::game_rank(e))
            .cloned()
        {
            self.active_pid = best.pid;
            self.active_cache = Some(best);
        }
    }

    /// 重新扫描窗口与冻结记录。返回「目标/列表有变化」。
    pub fn refresh(&mut self, settings: &Settings, force: bool) -> bool {
        self.poll_library();
        self.entries = native::scan_game_windows(&self.hidden);
        self.annotate_library();
        // 最小化窗口只保留游戏库命中的游戏，避免把最小化的桌面程序塞进列表
        self.entries.retain(|e| !e.minimized || e.known_game);
        // 上一个自动目标仍在运行、但窗口暂时不在列表里（未知游戏被最小化 / 隐藏到后台）：
        // 参考 HaloDeck「PID 仍存活就保留当前游戏」，用上次快照把它补回候选，避免目标瞬间丢失。
        if self.active_pid != 0 && !self.entries.iter().any(|e| e.pid == self.active_pid) {
            let recover = self
                .active_cache
                .clone()
                .filter(|c| c.pid == self.active_pid && native::is_process_alive(c.pid, &c.name));
            if let Some(mut cached) = recover {
                cached.minimized = true;
                cached.is_foreground = false;
                cached.fullscreen = false;
                cached.area = 0;
                cached.ws = native::process_working_set(cached.pid);
                if let Some(g) = self.library.match_exe(&cached.exe_path) {
                    cached.known_game = true;
                    cached.platform = g.platform.to_string();
                }
                self.entries.push(cached);
            }
        }
        self.frozen = fridge::load_valid_frozen();

        if self.manual_pid > 0 && !self.entries.iter().any(|e| e.pid == self.manual_pid) {
            self.manual_pid = 0;
        }

        self.update_active(settings);

        if let Some(f) = &self.frozen {
            self.target_pid = f.pid;
        } else if self.manual_pid != 0 {
            self.target_pid = self.manual_pid;
        } else if self.active_pid != 0 && self.entries.iter().any(|e| e.pid == self.active_pid) {
            self.target_pid = self.active_pid;
        } else {
            self.target_pid = 0;
        }

        let sig = self.compute_signature();
        if force || sig != self.last_sig {
            self.last_sig = sig;
            true
        } else {
            false
        }
    }

    fn compute_signature(&self) -> String {
        let mut s = format!(
            "{}|{}|{}|",
            self.target_pid,
            self.manual_pid,
            self.frozen
                .as_ref()
                .map(|f| format!("{}:{}", f.pid, f.released_ram_mb))
                .unwrap_or_else(|| "-".into())
        );
        for e in &self.entries {
            s.push_str(&format!(
                "{},{},{},{},{},{},{},{},{};",
                e.pid,
                e.name,
                e.title,
                e.ws / (8 * 1024 * 1024),
                e.fullscreen as u8,
                e.is_foreground as u8,
                e.minimized as u8,
                e.known_game as u8,
                e.platform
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