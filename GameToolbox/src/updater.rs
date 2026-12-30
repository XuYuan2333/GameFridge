//! 自动更新：读取仓库 latest.json（多线路回退）→ 下载 Release 中的 GameToolbox.exe
//! → SHA-256 校验 → 「重启更新」时通过临时批处理替换自身并重新启动。
use crate::native;
use crate::store::{data_dir, APP_VERSION};
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const REPO: &str = "XuYuan2333/GameFridge";
const BRANCH: &str = "main";
const AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 3600);
const UPDATE_EXE_NAME: &str = "GameToolbox-update.exe";
const MAX_MANIFEST_BYTES: usize = 128 * 1024;
const MAX_EXE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
struct Manifest {
    version: String,
    asset: String,
    sha256: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    tag: String,
}

impl Manifest {
    fn normalized(&self) -> Result<Self, String> {
        let mut m = self.clone();
        m.version = m.version.trim().trim_start_matches(['v', 'V']).to_string();
        m.tag = m.tag.trim().to_string();
        m.asset = m.asset.trim().to_string();
        m.sha256 = m.sha256.trim().to_ascii_lowercase();
        if parse_version(&m.version).is_none() {
            return Err("清单版本号无效".into());
        }
        if m.version.chars().any(|c| !(c.is_ascii_digit() || c == '.')) {
            return Err("清单版本号无效".into());
        }
        if m.asset.is_empty()
            || m.asset.contains('/')
            || m.asset.contains('\\')
            || m.asset.contains("..")
            || !m.asset.to_ascii_lowercase().ends_with(".exe")
        {
            return Err("清单文件名无效".into());
        }
        if m.sha256.len() != 64 || !m.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("清单校验值无效".into());
        }
        if m.size > MAX_EXE_BYTES {
            return Err("清单文件过大".into());
        }
        Ok(m)
    }

    fn asset_url(&self) -> String {
        let tag = if self.tag.is_empty() {
            format!("v{}", self.version)
        } else {
            self.tag.clone()
        };
        format!("https://github.com/{REPO}/releases/download/{tag}/{}", self.asset)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    /// 已发现新版本，等待用户点击「下载更新」（未开启自动更新时）
    Available(String),
    Downloading(String),
    /// 新版本已下载并通过校验，等待「重启更新」
    Ready(String),
    Failed,
}

pub enum ClickOutcome {
    None,
    Toast(String, bool),
    /// 已启动替换脚本：调用方需立刻关闭窗口退出当前进程
    ExitNow,
}

enum Msg {
    Checked(Result<Manifest, String>),
    Progress {
        downloaded: u64,
        total: u64,
        verifying: bool,
    },
    Downloaded(Result<Manifest, String>),
}

pub struct Updater {
    state: UpdateState,
    pending: Option<Manifest>,
    rx: Option<Receiver<Msg>>,
    /// 当前操作是否由用户手动触发（手动失败时弹提示；自动检查失败保持安静）
    manual: bool,
    next_auto_check: Instant,
    /// 下载进度：(已下载字节, 总字节)
    progress: Option<(u64, u64)>,
    /// 下载完成后的 SHA-256 校验阶段
    verifying: bool,
}

impl Updater {
    pub fn new() -> Self {
        Self {
            state: UpdateState::Idle,
            pending: None,
            rx: None,
            manual: false,
            // 启动后稍等片刻再静默检查，不抢启动资源
            next_auto_check: Instant::now() + Duration::from_secs(4),
            progress: None,
            verifying: false,
        }
    }

    pub fn state(&self) -> &UpdateState {
        &self.state
    }

    /// 开启「自动更新」后尽快安排一次检查
    pub fn trigger_auto_soon(&mut self) {
        if self.rx.is_none() {
            self.next_auto_check = Instant::now() + Duration::from_secs(1);
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.state, UpdateState::Checking | UpdateState::Downloading(_))
    }

    pub fn button_label(&self) -> &'static str {
        match self.state {
            UpdateState::Idle => "检查更新",
            UpdateState::Checking => "检查中",
            UpdateState::UpToDate => "检查更新",
            UpdateState::Available(_) => "下载更新",
            UpdateState::Downloading(_) => "下载中",
            UpdateState::Ready(_) => "重启更新",
            UpdateState::Failed => "重试",
        }
    }

    pub fn status_text(&self) -> String {
        match &self.state {
            UpdateState::Idle => format!("当前 v{}", APP_VERSION),
            UpdateState::Checking => "正在检查…".into(),
            UpdateState::UpToDate => format!("已是最新 v{}", APP_VERSION),
            UpdateState::Available(v) => format!("发现新版本 v{}", v),
            UpdateState::Downloading(v) => {
                if self.verifying {
                    format!("正在校验 v{}…", v)
                } else if let Some((done, total)) = self.progress {
                    if total > 0 {
                        format!("正在下载 v{}… {}", v, pct_text(done, total))
                    } else if done > 0 {
                        format!("正在下载 v{}… {}", v, mb_text(done))
                    } else {
                        format!("正在下载 v{}…", v)
                    }
                } else {
                    format!("正在下载 v{}…", v)
                }
            }
            UpdateState::Ready(v) => format!("v{} 已就绪", v),
            UpdateState::Failed => "更新失败，点击重试".into(),
        }
    }

    /// 下载进度比例（0..=1）；仅在下载中 / 校验中返回 Some。
    pub fn progress(&self) -> Option<f32> {
        if !matches!(self.state, UpdateState::Downloading(_)) {
            return None;
        }
        if self.verifying {
            return Some(1.0);
        }
        let (done, total) = self.progress.unwrap_or((0, 0));
        if total > 0 {
            Some((done as f32 / total as f32).clamp(0.0, 1.0))
        } else {
            Some(0.0)
        }
    }

    /// 进度条旁的小字，例如「62% · 2.8/4.6 MB」或「校验中…」。
    pub fn progress_text(&self) -> String {
        if self.verifying {
            return "校验中…".to_string();
        }
        let (done, total) = self.progress.unwrap_or((0, 0));
        if total > 0 {
            format!("{} · {}/{}", pct_text(done, total), mb_text(done), mb_text(total))
        } else if done > 0 {
            mb_text(done)
        } else {
            String::new()
        }
    }

    /// 每帧轮询后台结果并安排自动检查；返回需要弹出的 toast（文案, 是否错误）。
    pub fn tick(&mut self, ctx: &egui::Context, auto_update: bool) -> Vec<(String, bool)> {
        let mut toasts = Vec::new();
        loop {
            let msg = match self.rx.as_ref() {
                Some(rx) => match rx.try_recv() {
                    Ok(m) => Some(m),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => {
                        Some(Msg::Checked(Err("更新线程意外退出".into())))
                    }
                },
                None => None,
            };
            let Some(msg) = msg else { break };
            let manual = self.manual;
            match msg {
                Msg::Progress {
                    downloaded,
                    total,
                    verifying,
                } => {
                    self.progress = Some((downloaded, total));
                    self.verifying = verifying;
                    ctx.request_repaint();
                }
                Msg::Checked(res) => {
                    self.rx = None;
                    self.progress = None;
                    self.verifying = false;
                    match res {
                        Ok(m) => {
                            if version_newer(&m.version, APP_VERSION) {
                                if auto_update {
                                    if manual {
                                        let v = m.version.clone();
                                        toasts.push((format!("发现新版本 v{}，开始下载", v), false));
                                    }
                                    self.begin_download(ctx, m, manual);
                                } else {
                                    let v = m.version.clone();
                                    self.state = UpdateState::Available(v.clone());
                                    self.pending = Some(m);
                                    if manual {
                                        toasts.push((format!("发现新版本 v{}", v), false));
                                    }
                                }
                            } else {
                                self.pending = None;
                                self.state = UpdateState::UpToDate;
                                if manual {
                                    toasts.push(("已是最新版本".into(), false));
                                }
                            }
                        }
                        Err(e) => {
                            self.state = UpdateState::Failed;
                            if manual {
                                toasts.push((format!("检查更新失败：{}", short_err(&e)), true));
                            }
                        }
                    }
                    break;
                }
                Msg::Downloaded(res) => {
                    self.rx = None;
                    self.progress = None;
                    self.verifying = false;
                    match res {
                        Ok(m) => {
                            let v = m.version.clone();
                            self.pending = Some(m);
                            self.state = UpdateState::Ready(v.clone());
                            toasts.push((
                                format!("新版本 v{} 已下载，可在设置页「重启更新」", v),
                                false,
                            ));
                        }
                        Err(e) => {
                            self.pending = None;
                            self.state = UpdateState::Failed;
                            if manual {
                                toasts.push((format!("下载更新失败：{}", short_err(&e)), true));
                            }
                        }
                    }
                    break;
                }
            }
        }

        // 关闭自动更新时已发现新版本，随后重新开启：直接开始下载已发现的版本
        if auto_update && self.rx.is_none() && matches!(self.state, UpdateState::Available(_)) {
            if let Some(m) = self.pending.clone() {
                self.begin_download(ctx, m, false);
            }
        }
        if auto_update
            && self.rx.is_none()
            && !matches!(
                self.state,
                UpdateState::Checking
                    | UpdateState::Available(_)
                    | UpdateState::Downloading(_)
                    | UpdateState::Ready(_)
            )
            && Instant::now() >= self.next_auto_check
        {
            self.start_check(ctx, false);
        }
        toasts
    }

    /// 设置页「检查更新 / 下载更新 / 重启更新」按钮。
    pub fn click(&mut self, ctx: &egui::Context, _auto_update: bool) -> ClickOutcome {
        if self.is_busy() {
            return ClickOutcome::None;
        }
        match &self.state {
            UpdateState::Idle | UpdateState::UpToDate | UpdateState::Failed => {
                self.start_check(ctx, true);
                ClickOutcome::None
            }
            UpdateState::Available(_) => {
                if let Some(m) = self.pending.clone() {
                    self.begin_download(ctx, m, true);
                }
                ClickOutcome::None
            }
            UpdateState::Ready(_) => match launch_installer() {
                Ok(()) => ClickOutcome::ExitNow,
                Err(e) => ClickOutcome::Toast(format!("更新失败：{}", short_err(&e)), true),
            },
            UpdateState::Checking | UpdateState::Downloading(_) => ClickOutcome::None,
        }
    }

    fn start_check(&mut self, ctx: &egui::Context, manual: bool) {
        self.manual = manual;
        self.state = UpdateState::Checking;
        self.progress = None;
        self.verifying = false;
        self.next_auto_check = Instant::now() + AUTO_CHECK_INTERVAL;
        let (tx, rx) = mpsc::channel::<Msg>();
        let ctx = ctx.clone();
        let spawned = thread::Builder::new()
            .name("gt-update-check".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let res = fetch_manifest();
                let _ = tx.send(Msg::Checked(res));
                ctx.request_repaint();
            });
        match spawned {
            Ok(_) => self.rx = Some(rx),
            Err(_) => {
                self.state = UpdateState::Failed;
                self.pending = None;
            }
        }
    }

    fn begin_download(&mut self, ctx: &egui::Context, manifest: Manifest, manual: bool) {
        self.manual = manual;
        self.pending = Some(manifest.clone());
        self.state = UpdateState::Downloading(manifest.version.clone());
        self.progress = Some((0, manifest.size));
        self.verifying = false;
        let (tx, rx) = mpsc::channel::<Msg>();
        let ctx = ctx.clone();
        let spawned = thread::Builder::new()
            .name("gt-update-download".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let tx_progress = tx.clone();
                let ctx_progress = ctx.clone();
                let total_hint = manifest.size;
                let res = download_and_verify(
                    &manifest,
                    move |done, total| {
                        let _ = tx_progress.send(Msg::Progress {
                            downloaded: done,
                            total: if total > 0 { total } else { total_hint },
                            verifying: false,
                        });
                        ctx_progress.request_repaint();
                    },
                    {
                        let tx_verify = tx.clone();
                        let ctx_verify = ctx.clone();
                        move || {
                            let _ = tx_verify.send(Msg::Progress {
                                downloaded: total_hint,
                                total: total_hint,
                                verifying: true,
                            });
                            ctx_verify.request_repaint();
                        }
                    },
                )
                .map(|_| manifest);
                let _ = tx.send(Msg::Downloaded(res));
                ctx.request_repaint();
            });
        match spawned {
            Ok(_) => self.rx = Some(rx),
            Err(_) => {
                self.state = UpdateState::Failed;
                self.pending = None;
            }
        }
    }
}

fn pct_text(done: u64, total: u64) -> String {
    if total == 0 {
        return "0%".into();
    }
    let p = ((done as f64 / total as f64) * 100.0).clamp(0.0, 100.0).round() as u32;
    format!("{}%", p)
}

fn mb_text(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn short_err(e: &str) -> String {
    let mut s: String = e.chars().take(40).collect();
    if e.chars().count() > 40 {
        s.push('…');
    }
    s
}

fn manifest_urls() -> Vec<String> {
    let raw = format!("https://raw.githubusercontent.com/{REPO}/{BRANCH}/latest.json");
    // 时间戳参数绕开加速线路 / CDN 对 latest.json 的旧缓存
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let bust = format!("?t={}", ts);
    vec![
        format!("https://gh-proxy.com/{raw}{bust}"),
        format!("https://gh-proxy.org/{raw}{bust}"),
        format!("https://cdn.jsdelivr.net/gh/{REPO}@{BRANCH}/latest.json{bust}"),
        format!("{raw}{bust}"),
    ]
}

fn asset_urls(m: &Manifest) -> Vec<String> {
    let base = m.asset_url();
    vec![
        format!("https://gh-proxy.com/{base}"),
        format!("https://gh-proxy.org/{base}"),
        format!("https://fastgit.cc/{base}"),
        base,
    ]
}

fn fetch_manifest() -> Result<Manifest, String> {
    let mut last_err = String::from("网络不可用");
    for url in manifest_urls() {
        let bytes = match native::http_get_bytes(&url, MAX_MANIFEST_BYTES, 6000) {
            Ok(b) => b,
            Err(e) => {
                last_err = e;
                continue;
            }
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            last_err = "清单编码无效".into();
            continue;
        };
        let Ok(m) = serde_json::from_str::<Manifest>(text) else {
            last_err = "清单格式无效".into();
            continue;
        };
        match m.normalized() {
            Ok(m) => return Ok(m),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

fn update_dir() -> PathBuf {
    data_dir().join("update")
}

fn update_exe_path() -> PathBuf {
    update_dir().join(UPDATE_EXE_NAME)
}

fn download_and_verify(
    m: &Manifest,
    mut on_progress: impl FnMut(u64, u64),
    mut on_verify: impl FnMut(),
) -> Result<(), String> {
    let dir = update_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建更新目录：{}", e))?;
    let tmp = dir.join(format!("{}.part", UPDATE_EXE_NAME));
    let dest = update_exe_path();
    let mut last_err = String::from("下载线路不可用");
    for url in asset_urls(m) {
        let _ = fs::remove_file(&tmp);
        let Some(path_str) = tmp.to_str() else {
            return Err("更新目录路径编码无效".into());
        };
        let cap = if m.size > 0 {
            (m.size + 1024 * 1024).min(MAX_EXE_BYTES)
        } else {
            MAX_EXE_BYTES
        };
        on_progress(0, m.size);
        let mut last_emit: Option<Instant> = None;
        match native::http_download_file_progress(&url, path_str, cap, 15000, |done| {
            let now = Instant::now();
            if last_emit
                .map(|t| now.duration_since(t) >= Duration::from_millis(80))
                .unwrap_or(true)
            {
                last_emit = Some(now);
                on_progress(done, m.size);
            }
        }) {
            Ok(size) => {
                on_progress(size, m.size);
                if size < 64 * 1024 {
                    last_err = "下载文件不完整".into();
                    continue;
                }
                on_verify();
                let actual = match sha256_file_hex(&tmp) {
                    Ok(h) => h,
                    Err(e) => {
                        last_err = e;
                        continue;
                    }
                };
                if !actual.eq_ignore_ascii_case(&m.sha256) {
                    last_err = "校验失败（文件不匹配）".into();
                    continue;
                }
                let _ = fs::remove_file(&dest);
                if let Err(e) = fs::rename(&tmp, &dest) {
                    last_err = format!("保存失败：{}", e);
                    continue;
                }
                let _ = fs::remove_file(&tmp);
                return Ok(());
            }
            Err(e) => last_err = e,
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(last_err)
}

/// 写临时批处理：等当前进程退出后把新 exe 覆盖到原路径并启动。
fn launch_installer() -> Result<(), String> {
    let new_exe = update_exe_path();
    if !new_exe.is_file() {
        return Err("更新文件不存在，请重新检查更新".into());
    }
    let target = std::env::current_exe().map_err(|e| format!("无法定位当前程序：{}", e))?;
    let new_exe = fs::canonicalize(&new_exe).unwrap_or(new_exe);
    let target = fs::canonicalize(&target).unwrap_or(target);
    if new_exe == target {
        return Err("更新文件路径异常".into());
    }
    let dir = update_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建更新目录：{}", e))?;
    let script = dir.join("apply_update.cmd");
    let new_s = new_exe.to_string_lossy().replace('"', "");
    let target_s = target.to_string_lossy().replace('"', "");
    let content = format!(
        "@echo off\r\nchcp 65001 >nul\r\nsetlocal\r\nset \"TARGET={target}\"\r\nset \"NEW={new}\"\r\nfor /L %%i in (1,1,60) do (\r\n  move /Y \"%NEW%\" \"%TARGET%\" >nul 2>&1\r\n  if not errorlevel 1 goto launch\r\n  ping -n 2 127.0.0.1 >nul\r\n)\r\n:launch\r\nif exist \"%TARGET%\" start \"\" \"%TARGET%\"\r\ndel \"%~f0\" >nul 2>&1\r\n",
        target = target_s,
        new = new_s
    );
    fs::write(&script, content.as_bytes()).map_err(|e| format!("无法写入更新脚本：{}", e))?;
    use std::os::windows::process::CommandExt;
    std::process::Command::new("cmd.exe")
        .arg("/C")
        .arg(&script)
        .current_dir(data_dir())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .map_err(|e| format!("无法启动更新脚本：{}", e))?;
    Ok(())
}

fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let mut parts = v.split('.');
    let a = parts.next()?.parse::<u32>().ok()?;
    let b = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let c = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((a, b, c))
}

fn version_newer(new_v: &str, current_v: &str) -> bool {
    match (parse_version(new_v), parse_version(current_v)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

pub(crate) fn sha256_file_hex(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut f = fs::File::open(path).map_err(|e| format!("无法读取文件：{}", e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("读取失败：{}", e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finish_hex())
}

pub(crate) fn sha256_bytes_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finish_hex()
}

/// 轻量流式 SHA-256（避免更新时整文件读入内存）。
pub(crate) struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    len: u64,
}

impl Sha256 {
    pub(crate) fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            len: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1,
            0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
            0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
            0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
            0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
            0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
            0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
            0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
            0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
            0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
        ];
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut a = state[0];
        let mut b = state[1];
        let mut c = state[2];
        let mut d = state[3];
        let mut e = state[4];
        let mut f = state[5];
        let mut g = state[6];
        let mut h = state[7];
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    pub(crate) fn update(&mut self, mut data: &[u8]) {
        self.len = self.len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.state, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            Self::compress(&mut self.state, &block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub(crate) fn finish_hex(self) -> String {
        let digest = self.finish();
        let mut out = String::with_capacity(64);
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for b in digest {
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
        out
    }

    fn finish(mut self) -> [u8; 32] {
        let bit_len = self.len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            Self::compress(&mut self.state, &block);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        Self::compress(&mut self.state, &block);
        let mut out = [0u8; 32];
        for (i, s) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&s.to_be_bytes());
        }
        out
    }
}
