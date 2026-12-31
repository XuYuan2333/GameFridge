//! 阿里云盘云存档（扫码登录 + 开放平台 API 直传）：
//! - 设置页 / 存档页扫码登录阿里云盘，登录令牌保存到 settings.json，无需手动填写任何参数；
//! - 扫码走阿里云盘开放平台官方 OAuth 二维码（状态直查阿里云官方接口），仅「换取/刷新令牌」
//!   复用 OpenList 公共登录服务托管的应用凭证（阿里云盘开放平台暂不对个人开发者开放应用注册）；
//!   存档文件读写全部直连阿里云盘官方接口 `openapi.alipan.com`，不经过第三方中转；
//! - 手动勾选游戏后一键「云同步」，只同步已勾选条目；每个游戏按 AppID / 名称哈希分目录，
//!   每次上传写入不可变快照 `GameToolbox/Saves/games/<key>/snapshots/<时间戳_设备>/files/... + manifest.json`，
//!   保留最近 5 个快照；
//! - 下载端先写同盘临时目录、逐文件校验大小与 SHA-256，再备份本机旧存档（保留 5 份）后整份替换；
//! - 内容一致直接判定已是最新；不同则最后修改时间较新的一方覆盖较旧一方（时间相同按摘要决定，保证收敛）。
use crate::native;
use crate::store::Settings;
use crate::sync::{self, FileMeta, LocalFile, SaveEntry, SaveKind};
use crate::updater::{sha256_bytes_hex, sha256_file_hex, Sha256};
use serde::{Deserialize, Serialize};
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const API_PRIMARY: &str = "https://openapi.alipan.com";
const API_FALLBACK: &str = "https://openapi.aliyundrive.com";
const OPLIST_BASE: &str = "https://api.oplist.org";
const OPLIST_FINGERPRINT: &str = "gtboxcli01";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36 GameToolbox/0.19.3";
const ROOT_DIR: &str = "GameToolbox";
const SAVES_DIR: &str = "Saves";
const TIMEOUT_MS: u32 = 30_000;
const LOGIN_TIMEOUT_MS: u32 = 12_000;
const TRANSFER_TIMEOUT_MS: u32 = 180_000;
const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;
const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
const MAX_CLOUD_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_CLOUD_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
const SNAPSHOT_KEEP: usize = 5;
/// 上传分片按 1 MB 切分：相比整包 20 MB 一片，可获得更平滑的上传进度反馈（1 GB 上限约 1024 片，远低于接口分片数限制）。
const PART_SIZE: usize = 1024 * 1024;
const ACCESS_TOKEN_TTL_MS: u64 = 2 * 3600 * 1000;
const TOKEN_REFRESH_MARGIN_MS: u64 = 5 * 60 * 1000;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// ============================================================ 同步进度 ============================================================

/// 云同步过程中的可视化进度（后台线程通过回调回传给界面）。
#[derive(Clone, Debug)]
pub struct SyncProgress {
    /// 当前阶段：准备中 / 打包中 / 上传中 / 下载中 / 校验中 / 解压中
    pub stage: String,
    /// 0~100
    pub percent: f32,
    /// 附加说明，例如 `2.3 MB / 5.1 MB`
    pub detail: String,
}

fn fmt_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{} B", bytes)
    }
}

fn emit_progress(on: &mut dyn FnMut(SyncProgress), stage: &str, done: u64, total: u64) {
    let percent = if total == 0 {
        100.0
    } else {
        ((done as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
    };
    let detail = if total == 0 {
        String::new()
    } else {
        format!("{} / {}", fmt_size(done.min(total)), fmt_size(total))
    };
    on(SyncProgress {
        stage: stage.to_string(),
        percent,
        detail,
    });
}

fn emit_stage(on: &mut dyn FnMut(SyncProgress), stage: &str, percent: f32) {
    on(SyncProgress {
        stage: stage.to_string(),
        percent,
        detail: String::new(),
    });
}

// ============================================================ 登录凭据 ============================================================

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloudAuth {
    pub refresh_token: String,
    pub access_token: String,
    pub expires_at_ms: u64,
    pub drive_id: String,
    pub user_name: String,
}

impl CloudAuth {
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            refresh_token: s.cloud_refresh_token.trim().to_string(),
            access_token: s.cloud_access_token.trim().to_string(),
            expires_at_ms: s.cloud_token_expires_ms,
            drive_id: s.cloud_drive_id.trim().to_string(),
            user_name: s.cloud_user_name.trim().to_string(),
        }
    }

    pub fn apply_to_settings(&self, s: &mut Settings) {
        s.cloud_refresh_token = self.refresh_token.clone();
        s.cloud_access_token = self.access_token.clone();
        s.cloud_token_expires_ms = self.expires_at_ms;
        s.cloud_drive_id = self.drive_id.clone();
        s.cloud_user_name = self.user_name.clone();
    }

    pub fn is_logged_in(&self) -> bool {
        !self.refresh_token.is_empty()
    }
}

// ============================================================ 扫码登录（阿里云盘开放平台 OAuth + OpenList 托管凭证） ============================================================

#[derive(Clone, Debug)]
pub struct QrCodeInfo {
    pub session_id: String,
    pub expires_in: u64,
    /// 阿里云盘返回的二维码图片（解码后的 RGBA 像素）
    pub image_w: usize,
    pub image_h: usize,
    pub image_rgba: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QrPoll {
    Waiting,
    Scanned,
    /// 手机上已确认授权（此时用 session_id 交给 OpenList 回调换取令牌）
    Confirmed,
    Expired,
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

fn json_err_msg(v: &Value, fallback: &str) -> String {
    for k in ["message", "error", "text"] {
        let s = v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim();
        if !s.is_empty() {
            return s.to_string();
        }
    }
    let code = str_field(v, "code");
    if !code.is_empty() {
        return code;
    }
    fallback.to_string()
}

fn body_snippet(body: &[u8]) -> String {
    String::from_utf8_lossy(body)
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(160)
        .collect()
}

fn oplist_get(path: &str, fingerprint: bool, max_bytes: usize) -> Result<(u32, Vec<u8>), String> {
    let url = format!("{}{}", OPLIST_BASE, path);
    let mut headers: Vec<(&str, &str)> = vec![
        ("Accept", "application/json"),
        ("User-Agent", UA),
    ];
    if fingerprint {
        headers.push(("X-Client-Fingerprint", OPLIST_FINGERPRINT));
    }
    native::http_get_text_with_headers(&url, &headers, max_bytes, LOGIN_TIMEOUT_MS)
}

pub fn login_qr_start() -> Result<QrCodeInfo, String> {
    // 阿里云盘开放平台 OAuth 扫码：由 OpenList 公共服务使用其开放平台应用凭证向阿里云申请二维码。
    // 扫码状态直接向阿里云官方接口查询，授权码再交给 OpenList 回调换取 access/refresh token。
    let (st, body) = oplist_get(
        "/alicloud/requests?client_uid=&client_key=&driver_txt=alicloud_qr&server_use=true",
        false,
        64 * 1024,
    )
    .map_err(|e| format!("生成登录二维码失败：{}", e))?;
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if st < 200 || st >= 300 {
        return Err(format!(
            "生成登录二维码失败（HTTP {}）：{}",
            st,
            json_err_msg(&v, &body_snippet(&body))
        ));
    }
    let qr_url = str_field(&v, "text");
    let session_id = str_field(&v, "sid");
    if qr_url.is_empty() || session_id.is_empty() {
        return Err(format!(
            "生成登录二维码失败：{}",
            json_err_msg(&v, "登录服务返回内容异常")
        ));
    }
    // 阿里云盘返回的 qr_code_url 是一张二维码图片（JPEG），需要下载并解码后直接显示，
    // 不能把该 URL 本身编码成二维码（否则扫码会打开这张图片，看起来像“又出来一个二维码”）。
    let img_bytes = native::http_get_bytes(&qr_url, 2 * 1024 * 1024, TIMEOUT_MS)
        .map_err(|e| format!("下载登录二维码失败：{}", e))?;
    let (image_w, image_h, image_rgba) = crate::cover::decode_image_rgba(&img_bytes)
        .map_err(|e| format!("解析登录二维码失败：{}", e))?;
    Ok(QrCodeInfo {
        session_id,
        expires_in: 900,
        image_w,
        image_h,
        image_rgba,
    })
}

/// 查询阿里云盘开放平台扫码状态。返回 (状态字符串, 授权码)。
fn poll_alicloud_qr(session_id: &str) -> Result<(String, String), String> {
    let path = format!("/oauth/qrcode/{}/status", pct_encode(session_id));
    let headers = [("Accept", "application/json"), ("User-Agent", UA)];
    let mut last_err = String::new();
    for base in [API_PRIMARY, API_FALLBACK] {
        let url = format!("{}{}", base, path);
        match native::http_get_text_with_headers(&url, &headers, 64 * 1024, LOGIN_TIMEOUT_MS) {
            Ok((st, body)) => {
                let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                if (200..300).contains(&st) {
                    let status = str_field(&v, "status");
                    if status.is_empty() {
                        let msg = json_err_msg(&v, &body_snippet(&body));
                        return Err(format!("查询扫码状态失败：{}", msg));
                    }
                    return Ok((status, str_field(&v, "authCode")));
                }
                last_err = format!(
                    "查询扫码状态失败（HTTP {}）：{}",
                    st,
                    json_err_msg(&v, &body_snippet(&body))
                );
            }
            Err(e) => last_err = format!("查询扫码状态失败：{}", e),
        }
    }
    Err(last_err)
}

/// 用扫码会话换取令牌：OpenList 的 alicloud_qr 回调本身会拿会话号（sid）去查阿里云状态并换 token。
/// 注意这里必须传 session_id，不能传状态接口返回的 authCode（OpenList 会再次按 sid 查询）。
pub fn exchange_login(session_id: &str) -> Result<(String, String, String), String> {
    let path = format!(
        "/alicloud/callback?grant_type=authorization_code&code={}&server_use=true&driver_txt=alicloud_qr&client_uid=&client_key=",
        query_encode(session_id)
    );
    let url = format!("{}{}", OPLIST_BASE, path);
    let (st, body) = native::http_get_text_with_headers(
        &url,
        &[
            ("Accept", "application/json"),
            ("User-Agent", UA),
            ("Cookie", "driver_txt=alicloud_qr; server_use=true"),
        ],
        64 * 1024,
        LOGIN_TIMEOUT_MS,
    )
    .map_err(|e| format!("换取登录令牌失败：{}", e))?;
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if st < 200 || st >= 300 {
        return Err(format!(
            "换取登录令牌失败（HTTP {}）：{}",
            st,
            json_err_msg(&v, &body_snippet(&body))
        ));
    }
    let access_token = str_field(&v, "access_token");
    let refresh_token = str_field(&v, "refresh_token");
    if access_token.is_empty() || refresh_token.is_empty() {
        return Err("登录服务未返回完整令牌，请刷新二维码重试".into());
    }
    let mut user_name = str_field(&v, "user_name");
    if user_name.is_empty() {
        user_name = str_field(&v, "nick_name");
    }
    Ok((access_token, refresh_token, user_name))
}

/// 解析阿里云盘官方扫码状态（单独暴露便于单元测试）。
fn parse_qr_poll(v: &Value) -> Result<QrPoll, String> {
    let status = str_field(v, "status").to_ascii_lowercase();
    match status.as_str() {
        "waitlogin" | "waiting" | "" if v.get("status").and_then(|x| x.as_str()).is_some() => {
            Ok(QrPoll::Waiting)
        }
        "scansuccess" | "scaned" | "scanned" => Ok(QrPoll::Scanned),
        "loginsuccess" | "confirmed" | "success" => Ok(QrPoll::Confirmed),
        "expired" => Ok(QrPoll::Expired),
        other => {
            let msg = json_err_msg(v, other);
            Err(format!("扫码状态异常：{}", msg))
        }
    }
}

pub fn login_qr_poll(session_id: &str) -> Result<QrPoll, String> {
    let (status, _auth_code) = poll_alicloud_qr(session_id)?;
    let raw = json!({"status": status});
    parse_qr_poll(&raw)
}

/// 用扫码拿到的令牌换取云盘信息（drive_id / 昵称），得到可直接用于同步的完整凭据。
pub fn finish_qr_login(
    access_token: &str,
    refresh_token: &str,
    fallback_user: &str,
) -> Result<CloudAuth, String> {
    if access_token.trim().is_empty() || refresh_token.trim().is_empty() {
        return Err("登录服务未返回完整令牌".into());
    }
    let auth = CloudAuth {
        refresh_token: refresh_token.trim().to_string(),
        access_token: access_token.trim().to_string(),
        expires_at_ms: now_ms() + ACCESS_TOKEN_TTL_MS.saturating_sub(TOKEN_REFRESH_MARGIN_MS),
        drive_id: String::new(),
        user_name: fallback_user.trim().to_string(),
    };
    let mut client = CloudClient::new(auth);
    client.get_drive_info()?;
    Ok(client.auth)
}

// ============================================================ 令牌刷新（OpenList 公共刷新接口） ============================================================

fn refresh_remote(refresh_token: &str) -> Result<(String, String, u64), String> {
    let path = format!(
        "/alicloud/renewapi?client_uid=&client_key=&driver_txt=alicloud_qr&server_use=true&refresh_ui={}",
        query_encode(refresh_token)
    );
    let url = format!("{}{}", OPLIST_BASE, path);
    let (st, body) = native::http_get_text_with_headers(
        &url,
        &[("Accept", "application/json"), ("User-Agent", UA)],
        64 * 1024,
        TIMEOUT_MS,
    )
    .map_err(|e| format!("刷新阿里云盘登录失败：{}", e))?;
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if st < 200 || st >= 300 {
        let msg = json_err_msg(&v, &body_snippet(&body));
        if st == 429 {
            return Err(format!("刷新登录令牌过于频繁，请稍后重试（{}）", msg));
        }
        return Err(format!("阿里云盘登录已过期，请重新扫码登录（{}）", msg));
    }
    let access = str_field(&v, "access_token");
    let refresh = str_field(&v, "refresh_token");
    if access.is_empty() {
        let msg = json_err_msg(&v, "未返回访问令牌");
        return Err(format!("阿里云盘登录已过期，请重新扫码登录（{}）", msg));
    }
    let refresh = if refresh.is_empty() {
        refresh_token.to_string()
    } else {
        refresh
    };
    let ttl = v
        .get("expires_in")
        .and_then(|x| x.as_u64())
        .filter(|x| *x >= 300)
        .unwrap_or(7200);
    Ok((access, refresh, ttl))
}

// ============================================================ 开放平台 API 客户端 ============================================================

struct CloudItem {
    file_id: String,
    name: String,
    is_folder: bool,
    size: u64,
}

struct CloudClient {
    auth: CloudAuth,
    base_idx: usize,
    folder_cache: HashMap<String, String>,
}

impl CloudClient {
    fn new(auth: CloudAuth) -> Self {
        Self {
            auth,
            base_idx: 0,
            folder_cache: HashMap::new(),
        }
    }

    fn ensure_token(&mut self, force: bool) -> Result<(), String> {
        if !force
            && !self.auth.access_token.is_empty()
            && now_ms() + TOKEN_REFRESH_MARGIN_MS < self.auth.expires_at_ms
        {
            return Ok(());
        }
        if self.auth.refresh_token.trim().is_empty() {
            return Err("请先扫码登录阿里云盘".into());
        }
        let (access, refresh, ttl) = refresh_remote(&self.auth.refresh_token)?;
        self.auth.access_token = access;
        self.auth.refresh_token = refresh;
        self.auth.expires_at_ms = now_ms() + ttl.saturating_sub(300) * 1000;
        Ok(())
    }

    /// 调用官方开放平台 JSON 接口：自动刷新过期令牌、自动在 alipan / aliyundrive 两个域名间回退。
    fn api(&mut self, path: &str, body: &Value) -> Result<Value, String> {
        self.ensure_token(false)?;
        let body_bytes = serde_json::to_vec(body).map_err(|e| format!("生成请求失败：{}", e))?;
        let mut auth_retried = false;
        let mut base_switched = false;
        loop {
            let base = if self.base_idx == 0 { API_PRIMARY } else { API_FALLBACK };
            let url = format!("{}{}", base, path);
            let headers = format!(
                "Content-Type: application/json; charset=utf-8\r\nAccept: application/json\r\nUser-Agent: {}\r\nAuthorization: Bearer {}\r\n",
                UA, self.auth.access_token
            );
            let resp = match native::http_request_raw(
                "POST",
                &url,
                &headers,
                Some(&body_bytes),
                MAX_JSON_BYTES,
                TIMEOUT_MS,
            ) {
                Ok(r) => r,
                Err(e) => {
                    if !base_switched {
                        base_switched = true;
                        self.base_idx = 1 - self.base_idx;
                        continue;
                    }
                    return Err(format!("连接阿里云盘失败：{}", e));
                }
            };
            let (st, bytes) = resp;
            let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            let code = str_field(&v, "code");
            if (200..300).contains(&st) && code.is_empty() {
                return Ok(v);
            }
            let msg = json_err_msg(&v, &body_snippet(&bytes));
            let auth_bad = st == 401
                || matches!(
                    code.as_str(),
                    "AccessTokenInvalid" | "AccessTokenExpired" | "I400JD" | "InvalidParameter.AccessToken"
                );
            if auth_bad && !auth_retried {
                auth_retried = true;
                self.ensure_token(true)?;
                continue;
            }
            if code.is_empty() {
                return Err(format!("阿里云盘接口失败（HTTP {}）：{}", st, msg));
            }
            return Err(format!("{}（{}）", msg, code));
        }
    }

    fn get_drive_info(&mut self) -> Result<(), String> {
        let v = self.api("/adrive/v1.0/user/getDriveInfo", &json!({}))?;
        let mut drive_id = str_field(&v, "default_drive_id");
        if drive_id.is_empty() {
            drive_id = str_field(&v, "resource_drive_id");
        }
        if drive_id.is_empty() {
            return Err("未能获取阿里云盘 drive_id，请确认账号已开通阿里云盘".into());
        }
        let mut name = str_field(&v, "nick_name");
        if name.is_empty() {
            name = str_field(&v, "user_name");
        }
        if name.is_empty() {
            name = str_field(&v, "user_id");
        }
        if name.is_empty() {
            name = "阿里云盘用户".to_string();
        }
        self.auth.drive_id = drive_id;
        self.auth.user_name = name;
        Ok(())
    }

    fn ensure_drive(&mut self) -> Result<(), String> {
        if self.auth.drive_id.trim().is_empty() || self.auth.user_name.trim().is_empty() {
            self.get_drive_info()?;
        }
        Ok(())
    }

    fn ensure_ready(&mut self) -> Result<(), String> {
        if !self.auth.is_logged_in() {
            return Err("请先扫码登录阿里云盘".into());
        }
        self.ensure_drive()
    }

    fn list_children(&mut self, parent_id: &str) -> Result<Vec<CloudItem>, String> {
        self.ensure_ready()?;
        let mut out = Vec::new();
        let mut marker = String::new();
        for _ in 0..60 {
            let body = json!({
                "drive_id": self.auth.drive_id,
                "parent_file_id": parent_id,
                "limit": 200,
                "marker": marker,
                "order_by": "name",
                "order_direction": "ASC",
            });
            let v = self.api("/adrive/v1.0/openFile/list", &body)?;
            if let Some(items) = v.get("items").and_then(|x| x.as_array()) {
                for it in items {
                    let file_id = str_field(it, "file_id");
                    let name = str_field(it, "name");
                    if file_id.is_empty() || name.is_empty() {
                        continue;
                    }
                    let typ = str_field(it, "type");
                    out.push(CloudItem {
                        file_id,
                        name,
                        is_folder: typ == "folder",
                        size: it.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                    });
                }
            }
            marker = str_field(&v, "next_marker");
            if marker.is_empty() {
                break;
            }
        }
        Ok(out)
    }

    fn resolve_child(
        &mut self,
        parent_id: &str,
        name: &str,
        want_folder: bool,
    ) -> Result<Option<CloudItem>, String> {
        let items = self.list_children(parent_id)?;
        Ok(items
            .into_iter()
            .find(|it| it.name == name && it.is_folder == want_folder))
    }

    /// 只读解析目录：任一层不存在都返回 None（不会在云端创建空目录）。
    fn resolve_dir(&mut self, segs: &[&str]) -> Result<Option<String>, String> {
        let mut cur = "root".to_string();
        let mut key = String::new();
        for seg in segs {
            if !key.is_empty() {
                key.push('/');
            }
            key.push_str(seg);
            if let Some(id) = self.folder_cache.get(&key) {
                cur = id.clone();
                continue;
            }
            match self.resolve_child(&cur, seg, true)? {
                Some(item) => {
                    self.folder_cache.insert(key.clone(), item.file_id.clone());
                    cur = item.file_id;
                }
                None => return Ok(None),
            }
        }
        Ok(Some(cur))
    }

    /// 逐级确保目录存在（不存在则创建），返回最后一级目录 ID。
    fn ensure_dir(&mut self, segs: &[&str]) -> Result<String, String> {
        self.ensure_ready()?;
        let mut cur = "root".to_string();
        let mut key = String::new();
        for seg in segs {
            if !key.is_empty() {
                key.push('/');
            }
            key.push_str(seg);
            if let Some(id) = self.folder_cache.get(&key) {
                cur = id.clone();
                continue;
            }
            if let Some(item) = self.resolve_child(&cur, seg, true)? {
                self.folder_cache.insert(key.clone(), item.file_id.clone());
                cur = item.file_id;
                continue;
            }
            let body = json!({
                "drive_id": self.auth.drive_id,
                "parent_file_id": cur,
                "name": seg,
                "type": "folder",
                "check_name_mode": "refuse",
            });
            match self.api("/adrive/v1.0/openFile/create", &body) {
                Ok(v) => {
                    let id = str_field(&v, "file_id");
                    if id.is_empty() {
                        return Err("创建云端目录失败：接口未返回目录 ID".into());
                    }
                    self.folder_cache.insert(key.clone(), id.clone());
                    cur = id;
                }
                Err(e) if is_already_exists(&e) => {
                    // 同名目录被其它设备同时创建：重新列举拿到已存在目录的 ID
                    match self.resolve_child(&cur, seg, true)? {
                        Some(item) => {
                            self.folder_cache.insert(key.clone(), item.file_id.clone());
                            cur = item.file_id;
                        }
                        None => return Err(format!("创建云端目录失败：{}", e)),
                    }
                }
                Err(e) => return Err(format!("创建云端目录失败：{}", e)),
            }
        }
        Ok(cur)
    }

    fn download_manifest(&mut self, file_id: &str) -> Result<Vec<u8>, String> {
        let v = self.api(
            "/adrive/v1.0/openFile/getDownloadUrl",
            &json!({
                "drive_id": self.auth.drive_id,
                "file_id": file_id,
                "expire_sec": 300,
            }),
        )?;
        let url = str_field(&v, "url");
        if url.is_empty() {
            return Err("获取云端清单下载地址失败".into());
        }
        native::http_get_bytes(&url, MAX_MANIFEST_BYTES, TIMEOUT_MS)
            .map_err(|e| format!("下载云端清单失败：{}", e))
    }

    /// 上传单个文件（自动按 1 MB 分片），返回阿里云盘 file_id；`on_bytes` 回传当前已上传字节数。
    fn upload_file(
        &mut self,
        parent_id: &str,
        name: &str,
        bytes: &[u8],
        mut on_bytes: impl FnMut(u64),
    ) -> Result<String, String> {
        self.ensure_ready()?;
        let count = bytes.len().div_ceil(PART_SIZE);
        let parts: Vec<Value> = (1..=count).map(|i| json!({ "part_number": i })).collect();
        let create_body = json!({
            "drive_id": self.auth.drive_id,
            "parent_file_id": parent_id,
            "name": name,
            "type": "file",
            "check_name_mode": "refuse",
            "part_info_list": parts,
        });
        let created = self
            .api("/adrive/v1.0/openFile/create", &create_body)
            .map_err(|e| format!("创建云端文件 {} 失败：{}", name, e))?;
        let file_id = str_field(&created, "file_id");
        let upload_id = str_field(&created, "upload_id");
        if file_id.is_empty() {
            return Err(format!("创建云端文件 {} 失败：接口未返回 file_id", name));
        }
        let rapid = created
            .get("rapid_upload")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        if rapid {
            on_bytes(bytes.len() as u64);
        }
        if !rapid && count > 0 {
            let upload_parts = created
                .get("part_info_list")
                .and_then(|x| x.as_array())
                .cloned()
                .unwrap_or_default();
            for i in 0..count {
                let url = upload_parts
                    .get(i)
                    .map(|p| str_field(p, "upload_url"))
                    .unwrap_or_default();
                if url.is_empty() {
                    return Err(format!("上传 {} 失败：未获取到分片上传地址", name));
                }
                let start = i * PART_SIZE;
                let end = (start + PART_SIZE).min(bytes.len());
                let chunk = &bytes[start..end];
                let (st, resp) = native::http_request_raw(
                    "PUT",
                    &url,
                    "",
                    Some(chunk),
                    64 * 1024,
                    TRANSFER_TIMEOUT_MS,
                )
                .map_err(|e| format!("上传 {} 失败：{}", name, e))?;
                if !(200..300).contains(&st) && st != 409 {
                    return Err(format!(
                        "上传 {} 失败（HTTP {}）：{}",
                        name,
                        st,
                        body_snippet(&resp)
                    ));
                }
                on_bytes(end as u64);
            }
        }
        let _ = self.api(
            "/adrive/v1.0/openFile/complete",
            &json!({
                "drive_id": self.auth.drive_id,
                "file_id": file_id,
                "upload_id": upload_id,
            }),
        )
        .map_err(|e| format!("完成上传 {} 失败：{}", name, e))?;
        Ok(file_id)
    }

    fn trash_file(&mut self, file_id: &str) {
        let _ = self.api(
            "/adrive/v1.0/openFile/recyclebin/trash",
            &json!({
                "drive_id": self.auth.drive_id,
                "file_id": file_id,
            }),
        );
    }

    fn download_file(&mut self, file_id: &str, dest: &Path, max_bytes: u64) -> Result<u64, String> {
        self.download_file_progress(file_id, dest, max_bytes, |_| {})
    }

    fn download_file_progress(
        &mut self,
        file_id: &str,
        dest: &Path,
        max_bytes: u64,
        mut on_bytes: impl FnMut(u64),
    ) -> Result<u64, String> {
        let v = self.api(
            "/adrive/v1.0/openFile/getDownloadUrl",
            &json!({
                "drive_id": self.auth.drive_id,
                "file_id": file_id,
                "expire_sec": 300,
            }),
        )?;
        let url = str_field(&v, "url");
        if url.is_empty() {
            return Err("获取云端文件下载地址失败".into());
        }
        let dest_str = dest.to_string_lossy().to_string();
        let (st, written, err_body) = native::http_download_with_headers_progress(
            &url,
            "Accept: */*\r\n",
            &dest_str,
            max_bytes,
            TRANSFER_TIMEOUT_MS,
            |n| on_bytes(n),
        )?;
        if (200..300).contains(&st) {
            Ok(written)
        } else {
            Err(format!(
                "下载云端文件失败（HTTP {}）：{}",
                st,
                body_snippet(&err_body)
            ))
        }
    }
}

fn is_already_exists(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    err.contains("AlreadyExists")
        || lower.contains("already exists")
        || lower.contains("alreadyexist")
        || err.contains("文件已存在")
        || err.contains("同名")
}

// ============================================================ 清单模型 ============================================================

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct CloudFile {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub mtime_ms: u64,
    #[serde(default)]
    pub sha256: String,
}

/// v2 快照：所有存档文件打包为一个 zip 上传，减少逐文件 API 调用。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct CloudArchive {
    /// 快照目录下的压缩包文件名（`save.zip`）
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct CloudManifest {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub appid: String,
    #[serde(default)]
    pub kind: SaveKind,
    #[serde(default)]
    pub latest_mtime_ms: u64,
    #[serde(default)]
    pub digest: String,
    #[serde(default)]
    pub total_size: u64,
    #[serde(default)]
    pub updated_at_ms: u64,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub files: Vec<CloudFile>,
    /// 仅 version >= 2 使用：存档 zip 包信息；旧版 v1 快照没有该字段
    #[serde(default)]
    pub archive: Option<CloudArchive>,
}

/// 云端与本机存档均存在但内容不同：返回双方时间，交给界面让用户决定覆盖方向。
#[derive(Clone, Debug)]
pub struct CloudCompare {
    pub local_empty: bool,
    pub local_mtime_ms: u64,
    pub cloud_mtime_ms: u64,
    pub cloud_updated_at_ms: u64,
    pub cloud_device: String,
}

#[derive(Clone, Debug)]
pub enum SingleSyncResult {
    Uploaded,
    Downloaded,
    Same,
    NeedConfirm(CloudCompare),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncDirection {
    Pull,
    Push,
}

/// 把毫秒时间戳格式化为本地时间 `YYYY-MM-DD HH:MM`。
pub fn format_local_time_ms(ms: u64) -> String {
    if ms == 0 {
        return "未知".into();
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
        use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
        let ticks = ms
            .saturating_add(11_644_473_600_000)
            .saturating_mul(10_000);
        let ft = FILETIME {
            dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut utc = SYSTEMTIME::default();
        let mut local = SYSTEMTIME::default();
        unsafe {
            let _ = FileTimeToSystemTime(&ft, &mut utc);
            let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut local);
        }
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
        )
    }
    #[cfg(not(windows))]
    {
        let secs = ms / 1000;
        format!("ts:{}", secs)
    }
}

// ============================================================ 云同步主流程 ============================================================

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// 候选远端游戏目录：优先按 AppID，其次按规范化名称哈希（两边任意一方缺 AppID 也能对上）。
fn game_keys(entry: &SaveEntry) -> Vec<String> {
    let mut out = Vec::new();
    let appid = sync::sanitize_appid(&entry.appid);
    if !appid.is_empty() {
        out.push(format!("app_{}", appid));
    }
    let norm = sync::norm_name(&entry.name);
    if !norm.is_empty() {
        let key = format!("game_{:016x}", fnv1a64(norm.as_bytes()));
        if !out.contains(&key) {
            out.push(key);
        }
    }
    if out.is_empty() {
        out.push("game_empty".to_string());
    }
    out
}

fn short_device_id(device_id: &str) -> String {
    let s: String = device_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    if s.is_empty() {
        "dev".to_string()
    } else {
        s
    }
}

fn content_digest(files: &[CloudFile]) -> String {
    if files.is_empty() {
        return String::new();
    }
    let mut sorted: Vec<&CloudFile> = files.iter().collect();
    sorted.sort_by(|a, b| {
        a.path
            .to_ascii_lowercase()
            .cmp(&b.path.to_ascii_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
    let mut h = Sha256::new();
    for f in sorted {
        h.update(f.path.as_bytes());
        h.update(&[0]);
        h.update(&f.size.to_le_bytes());
        h.update(f.sha256.as_bytes());
        h.update(b"\n");
    }
    h.finish_hex()
}

fn validate_manifest(m: &CloudManifest) -> Result<(), String> {
    if m.version != 1 && m.version != 2 {
        return Err("云端清单版本不支持".into());
    }
    if m.version == 2 {
        let Some(a) = &m.archive else {
            return Err("云端清单缺少压缩包信息".into());
        };
        if a.name.is_empty()
            || a.name.len() > 40
            || a.name.contains('/')
            || a.name.contains('\\')
            || a.name.contains("..")
        {
            return Err("云端压缩包名称无效".into());
        }
        if a.size == 0 || a.size > MAX_CLOUD_TOTAL_BYTES + 64 * 1024 * 1024 {
            return Err("云端压缩包大小无效".into());
        }
        if a.sha256.len() != 64 || !a.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("云端压缩包哈希无效".into());
        }
    }
    if m.files.is_empty() {
        return Err("云端清单为空".into());
    }
    let mut metas: Vec<FileMeta> = Vec::with_capacity(m.files.len());
    for f in &m.files {
        if f.sha256.len() != 64 || !f.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("云端清单文件哈希无效".into());
        }
        if f.size > MAX_CLOUD_FILE_BYTES {
            return Err("云端存档包含超大文件".into());
        }
        metas.push(FileMeta {
            rel: f.path.clone(),
            size: f.size,
            mtime_ms: f.mtime_ms,
        });
    }
    sync::validate_incoming_files(&metas, m.kind)?;
    let expected: u64 = m
        .files
        .iter()
        .try_fold(0u64, |acc, f| acc.checked_add(f.size))
        .ok_or_else(|| "云端清单大小溢出".to_string())?;
    if expected != m.total_size || m.total_size > MAX_CLOUD_TOTAL_BYTES {
        return Err("云端清单总大小无效或超过上限".into());
    }
    if content_digest(&m.files) != m.digest {
        return Err("云端清单摘要不一致".into());
    }
    Ok(())
}

struct LocalScan {
    entries: Vec<LocalFile>,
    cloud_files: Vec<CloudFile>,
    latest_mtime_ms: u64,
    digest: String,
}

fn scan_local(entry: &SaveEntry) -> Result<LocalScan, String> {
    let entries = sync::collect_local_files(&entry.path, entry.kind)?;
    let mut cloud_files: Vec<CloudFile> = Vec::with_capacity(entries.len());
    let mut total: u64 = 0;
    let mut latest: u64 = 0;
    for f in &entries {
        if f.size > MAX_CLOUD_FILE_BYTES {
            return Err(format!("文件 {} 超过 512 MB，云同步不支持", f.rel));
        }
        total = total.saturating_add(f.size);
        if total > MAX_CLOUD_TOTAL_BYTES {
            return Err("存档总大小超过 1 GB，云同步不支持".into());
        }
        latest = latest.max(f.mtime_ms);
        let sha = sha256_file_hex(&f.abs)?;
        cloud_files.push(CloudFile {
            path: f.rel.clone(),
            size: f.size,
            mtime_ms: f.mtime_ms,
            sha256: sha,
        });
    }
    if !entries.is_empty() {
        let metas: Vec<FileMeta> = entries
            .iter()
            .map(|f| FileMeta {
                rel: f.rel.clone(),
                size: f.size,
                mtime_ms: f.mtime_ms,
            })
            .collect();
        sync::validate_incoming_files(&metas, entry.kind)?;
    }
    let digest = content_digest(&cloud_files);
    Ok(LocalScan {
        entries,
        cloud_files,
        latest_mtime_ms: latest,
        digest,
    })
}

fn snap_name_valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn read_latest_manifest(
    client: &mut CloudClient,
    key: &str,
) -> Result<Option<(String, CloudManifest)>, String> {
    let Some(snaps_id) = client.resolve_dir(&[
        ROOT_DIR, SAVES_DIR, "games", key, "snapshots",
    ])?
    else {
        return Ok(None);
    };
    let mut snaps: Vec<String> = client
        .list_children(&snaps_id)?
        .into_iter()
        .filter(|it| it.is_folder && snap_name_valid(&it.name))
        .map(|it| it.name)
        .collect();
    snaps.sort_by(|a, b| b.cmp(a));
    for snap in snaps.into_iter().take(8) {
        let Some(snap_id) =
            client.resolve_dir(&[ROOT_DIR, SAVES_DIR, "games", key, "snapshots", &snap])?
        else {
            continue;
        };
        let items = client.list_children(&snap_id)?;
        let Some(man) = items
            .into_iter()
            .find(|it| !it.is_folder && it.name == "manifest.json")
        else {
            continue;
        };
        if man.size > MAX_MANIFEST_BYTES as u64 {
            continue;
        }
        let bytes = client.download_manifest(&man.file_id)?;
        if bytes.len() > MAX_MANIFEST_BYTES {
            continue;
        }
        let Ok(m) = serde_json::from_slice::<CloudManifest>(&bytes) else {
            continue;
        };
        if validate_manifest(&m).is_err() {
            continue;
        }
        return Ok(Some((snap, m)));
    }
    Ok(None)
}

fn find_remote(
    client: &mut CloudClient,
    entry: &SaveEntry,
) -> Result<Option<(String, String, CloudManifest)>, String> {
    let mut best: Option<(String, String, CloudManifest)> = None;
    let keys = game_keys(entry);
    for key in &keys {
        if let Some((snap, m)) = read_latest_manifest(client, key)? {
            if !sync::same_game(&entry.appid, &entry.name, &m.appid, &m.name) {
                continue;
            }
            let take = best
                .as_ref()
                .map(|(_, _, b)| m.updated_at_ms > b.updated_at_ms)
                .unwrap_or(true);
            if take {
                best = Some((key.clone(), snap, m));
            }
        }
    }
    // 本机手动条目可能没有 AppID，而远端由带 AppID 的设备上传在 app_<id> 下：
    // 候选键都未命中时扫一遍 games/ 下的 app_ 目录按名称兜底匹配。
    if best.is_none() && sync::sanitize_appid(&entry.appid).is_empty() {
        let mut extra: Vec<(String, String, CloudManifest)> = Vec::new();
        if let Some(games_id) = client.resolve_dir(&[ROOT_DIR, SAVES_DIR, "games"])? {
            let children = client.list_children(&games_id)?;
            for item in children {
                if !item.is_folder || keys.contains(&item.name) || !item.name.starts_with("app_") {
                    continue;
                }
                if let Some((snap, m)) = read_latest_manifest(client, &item.name)? {
                    if sync::same_game(&entry.appid, &entry.name, &m.appid, &m.name) {
                        extra.push((item.name, snap, m));
                    }
                }
            }
        }
        extra.sort_by(|a, b| b.2.updated_at_ms.cmp(&a.2.updated_at_ms));
        if let Some(found) = extra.into_iter().next() {
            best = Some(found);
        }
    }
    Ok(best)
}

fn cleanup_snapshots(client: &mut CloudClient, key: &str) {
    let Ok(Some(snaps_id)) =
        client.resolve_dir(&[ROOT_DIR, SAVES_DIR, "games", key, "snapshots"])
    else {
        return;
    };
    let Ok(mut dirs) = client.list_children(&snaps_id) else {
        return;
    };
    dirs.retain(|it| it.is_folder && snap_name_valid(&it.name));
    dirs.sort_by(|a, b| b.name.cmp(&a.name));
    for old in dirs.into_iter().skip(SNAPSHOT_KEEP) {
        client.trash_file(&old.file_id);
    }
}

// ============================================================ ZIP 打包 / 解压 ============================================================

const ZIP_LOCAL_SIG: u32 = 0x0403_4b50;
const ZIP_CENTRAL_SIG: u32 = 0x0201_4b50;
const ZIP_EOCD_SIG: u32 = 0x0605_4b50;

struct ZipCentralRec {
    name: String,
    method: u16,
    time: u16,
    date: u16,
    crc: u32,
    csize: u32,
    usize_: u32,
    offset: u32,
}

struct ZipBuilder {
    out: Vec<u8>,
    central: Vec<ZipCentralRec>,
}

fn dos_datetime(ms: u64) -> (u16, u16) {
    let secs = ms / 1000;
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let hour = (rem / 3600) as u16;
    let min = ((rem % 3600) / 60) as u16;
    let sec = (rem % 60) as u16;
    // 以 1980-01-01 为 ZIP 时间基准换算日期
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u16;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u16;
    if m <= 2 {
        y += 1;
    }
    let (date, time) = if y < 1980 {
        (0x0021u16, 0u16)
    } else {
        let yy = (y - 1980).clamp(0, 127) as u16;
        let date = (yy << 9) | (m << 5) | d.min(31);
        let time = (hour << 11) | (min << 5) | (sec / 2);
        (date, time)
    };
    (time, date)
}

fn zip_name_clean(raw: &str) -> String {
    raw.replace('\\', "/")
}

impl ZipBuilder {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            central: Vec::new(),
        }
    }

    fn add_file(&mut self, path: &str, data: &[u8], mtime_ms: u64) -> Result<(), String> {
        let name = zip_name_clean(path);
        if name.is_empty() || name.len() > 16 * 1024 {
            return Err("存档文件路径无效".into());
        }
        if data.len() > u32::MAX as usize || self.out.len() > u32::MAX as usize {
            return Err("存档过大，无法打包".into());
        }
        let mut crc = Crc::new();
        crc.update(data);
        let crc = crc.sum();
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::new(6));
        enc.write_all(data)
            .map_err(|e| format!("压缩 {} 失败：{}", name, e))?;
        let comp = enc
            .finish()
            .map_err(|e| format!("压缩 {} 失败：{}", name, e))?;
        let (method, payload): (u16, &[u8]) = if comp.len() < data.len() {
            (8, &comp)
        } else {
            (0, data)
        };
        let (time, date) = dos_datetime(mtime_ms);
        let offset = self.out.len() as u32;
        let name_bytes = name.as_bytes();
        let csize = payload.len() as u32;
        let usize_ = data.len() as u32;
        self.out.extend_from_slice(&ZIP_LOCAL_SIG.to_le_bytes());
        self.out.extend_from_slice(&20u16.to_le_bytes());
        self.out.extend_from_slice(&0x0800u16.to_le_bytes());
        self.out.extend_from_slice(&method.to_le_bytes());
        self.out.extend_from_slice(&time.to_le_bytes());
        self.out.extend_from_slice(&date.to_le_bytes());
        self.out.extend_from_slice(&crc.to_le_bytes());
        self.out.extend_from_slice(&csize.to_le_bytes());
        self.out.extend_from_slice(&usize_.to_le_bytes());
        self.out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.out.extend_from_slice(name_bytes);
        self.out.extend_from_slice(payload);
        self.central.push(ZipCentralRec {
            name,
            method,
            time,
            date,
            crc,
            csize,
            usize_,
            offset,
        });
        Ok(())
    }

    fn finish(mut self) -> Result<Vec<u8>, String> {
        let cd_offset = self.out.len();
        for c in &self.central {
            let name_bytes = c.name.as_bytes();
            self.out.extend_from_slice(&ZIP_CENTRAL_SIG.to_le_bytes());
            self.out.extend_from_slice(&20u16.to_le_bytes());
            self.out.extend_from_slice(&20u16.to_le_bytes());
            self.out.extend_from_slice(&0x0800u16.to_le_bytes());
            self.out.extend_from_slice(&c.method.to_le_bytes());
            self.out.extend_from_slice(&c.time.to_le_bytes());
            self.out.extend_from_slice(&c.date.to_le_bytes());
            self.out.extend_from_slice(&c.crc.to_le_bytes());
            self.out.extend_from_slice(&c.csize.to_le_bytes());
            self.out.extend_from_slice(&c.usize_.to_le_bytes());
            self.out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            self.out.extend_from_slice(&0u16.to_le_bytes());
            self.out.extend_from_slice(&0u16.to_le_bytes());
            self.out.extend_from_slice(&0u16.to_le_bytes());
            self.out.extend_from_slice(&0u16.to_le_bytes());
            self.out.extend_from_slice(&0u32.to_le_bytes());
            self.out.extend_from_slice(&c.offset.to_le_bytes());
            self.out.extend_from_slice(name_bytes);
        }
        let cd_size = self.out.len() - cd_offset;
        if cd_offset > u32::MAX as usize || cd_size > u32::MAX as usize {
            return Err("存档过大，无法打包".into());
        }
        let n = self.central.len();
        if n > u16::MAX as usize {
            return Err("存档文件数量过多，无法打包".into());
        }
        self.out.extend_from_slice(&ZIP_EOCD_SIG.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.out.extend_from_slice(&(n as u16).to_le_bytes());
        self.out.extend_from_slice(&(n as u16).to_le_bytes());
        self.out.extend_from_slice(&(cd_size as u32).to_le_bytes());
        self.out.extend_from_slice(&(cd_offset as u32).to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        Ok(self.out)
    }
}

fn rd_u16(b: &[u8], off: usize) -> Result<u16, String> {
    let s = b.get(off..off + 2).ok_or_else(|| "压缩包格式损坏".to_string())?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn rd_u32(b: &[u8], off: usize) -> Result<u32, String> {
    let s = b.get(off..off + 4).ok_or_else(|| "压缩包格式损坏".to_string())?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// 解析本工具生成的 ZIP（支持 store / deflate），返回 路径 -> 文件内容。
fn read_zip(bytes: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
    if bytes.len() < 22 {
        return Err("压缩包损坏".into());
    }
    let min_pos = bytes.len().saturating_sub(22 + 65535);
    let mut eocd = None;
    let mut pos = bytes.len() - 22;
    loop {
        if rd_u32(bytes, pos)? == ZIP_EOCD_SIG {
            eocd = Some(pos);
            break;
        }
        if pos == min_pos {
            break;
        }
        pos -= 1;
    }
    let eocd = eocd.ok_or_else(|| "压缩包缺少目录信息".to_string())?;
    let total = rd_u16(bytes, eocd + 10)? as usize;
    let cd_size = rd_u32(bytes, eocd + 12)? as usize;
    let cd_offset = rd_u32(bytes, eocd + 16)? as usize;
    if cd_offset.checked_add(cd_size).map(|x| x > bytes.len()).unwrap_or(true) {
        return Err("压缩包目录越界".into());
    }
    let mut out = HashMap::new();
    let mut cur = cd_offset;
    let mut total_out: u64 = 0;
    for _ in 0..total {
        if rd_u32(bytes, cur)? != ZIP_CENTRAL_SIG {
            return Err("压缩包目录损坏".into());
        }
        let flags = rd_u16(bytes, cur + 8)?;
        let method = rd_u16(bytes, cur + 10)?;
        let crc = rd_u32(bytes, cur + 16)?;
        let csize = rd_u32(bytes, cur + 20)? as usize;
        let usize_ = rd_u32(bytes, cur + 24)? as usize;
        let name_len = rd_u16(bytes, cur + 28)? as usize;
        let extra_len = rd_u16(bytes, cur + 30)? as usize;
        let comment_len = rd_u16(bytes, cur + 32)? as usize;
        let local_off = rd_u32(bytes, cur + 42)? as usize;
        if flags & 1 != 0 {
            return Err("压缩包包含加密内容，不支持".into());
        }
        let name_bytes = bytes
            .get(cur + 46..cur + 46 + name_len)
            .ok_or_else(|| "压缩包目录损坏".to_string())?;
        let name = std::str::from_utf8(name_bytes)
            .map_err(|_| "压缩包文件名编码无效".to_string())?
            .to_string();
        if name.is_empty()
            || name.starts_with('/')
            || name.contains('\\')
            || name.contains("..")
            || name.contains(':')
        {
            return Err("压缩包包含不安全路径".into());
        }
        if usize_ as u64 > MAX_CLOUD_FILE_BYTES {
            return Err("压缩包内文件过大".into());
        }
        total_out = total_out.saturating_add(usize_ as u64);
        if total_out > MAX_CLOUD_TOTAL_BYTES {
            return Err("压缩包解压后超过大小上限".into());
        }
        if rd_u32(bytes, local_off)? != ZIP_LOCAL_SIG {
            return Err("压缩包文件头损坏".into());
        }
        let l_name = rd_u16(bytes, local_off + 26)? as usize;
        let l_extra = rd_u16(bytes, local_off + 28)? as usize;
        let data_start = local_off + 30 + l_name + l_extra;
        let comp = bytes
            .get(data_start..data_start.saturating_add(csize))
            .ok_or_else(|| "压缩包数据不完整".to_string())?;
        let data = match method {
            0 => comp.to_vec(),
            8 => {
                let mut dec = DeflateDecoder::new(comp).take(usize_ as u64 + 1);
                let mut buf = Vec::with_capacity(usize_.min(16 * 1024 * 1024));
                dec.read_to_end(&mut buf)
                    .map_err(|e| format!("解压 {} 失败：{}", name, e))?;
                buf
            }
            _ => return Err("压缩包使用了不支持的压缩算法".into()),
        };
        if data.len() != usize_ {
            return Err(format!("解压 {} 后大小不一致", name));
        }
        let mut c = Crc::new();
        c.update(&data);
        if c.sum() != crc {
            return Err(format!("解压 {} 校验失败", name));
        }
        if out.insert(name.clone(), data).is_some() {
            return Err("压缩包包含重复文件".into());
        }
        cur = cur + 46 + name_len + extra_len + comment_len;
    }
    Ok(out)
}

fn upload_snapshot(
    client: &mut CloudClient,
    entry: &SaveEntry,
    scan: &LocalScan,
    key: &str,
    device_id: &str,
    device_name: &str,
    appid: &str,
    on: &mut dyn FnMut(SyncProgress),
) -> Result<(), String> {
    let ts = now_ms();
    let snap = format!("{:013}_{}", ts, short_device_id(device_id));
    let total_uncompressed: u64 = scan.cloud_files.iter().map(|f| f.size).sum();

    // 1) 将全部存档文件打包成一个 zip（deflate 压缩，单文件内按相对路径存放）
    emit_progress(on, "打包中", 0, total_uncompressed);
    let mut zip = ZipBuilder::new();
    let mut packed: u64 = 0;
    for (f, lf) in scan.cloud_files.iter().zip(scan.entries.iter()) {
        if f.path.trim().is_empty() {
            return Err("存档路径无效".into());
        }
        let bytes = fs::read(&lf.abs).map_err(|e| format!("读取 {} 失败：{}", f.path, e))?;
        if bytes.len() as u64 != f.size || sha256_bytes_hex(&bytes) != f.sha256 {
            return Err(format!("{} 在同步过程中发生变化，请重试", f.path));
        }
        zip.add_file(&f.path, &bytes, f.mtime_ms)?;
        packed = packed.saturating_add(f.size);
        emit_progress(on, "打包中", packed, total_uncompressed);
    }
    let zip_bytes = zip.finish()?;
    let zip_size = zip_bytes.len() as u64;
    let zip_sha = sha256_bytes_hex(&zip_bytes);

    // 2) 只创建一个快照目录 + 上传单个 zip 文件（不再逐文件、逐级建目录）
    let snap_id = client.ensure_dir(&[ROOT_DIR, SAVES_DIR, "games", key, "snapshots", &snap])?;
    emit_progress(on, "上传中", 0, zip_size);
    let zip_file_id = client.upload_file(&snap_id, "save.zip", &zip_bytes, |done| {
        emit_progress(on, "上传中", done, zip_size)
    })?;
    drop(zip_bytes);

    // 上传期间游戏可能仍在写存档：确认文件列表 / 大小 / 修改时间没变再提交清单
    let after = sync::collect_local_files(&entry.path, entry.kind)?;
    if !sync::files_match_snapshot(&scan.entries, &after) {
        client.trash_file(&zip_file_id);
        return Err("存档在云同步过程中发生变化，请重试".into());
    }

    // 3) 写入 v2 清单（指向 save.zip），提交后旧快照清理
    let manifest = CloudManifest {
        version: 2,
        name: entry.name.clone(),
        appid: appid.to_string(),
        kind: entry.kind,
        latest_mtime_ms: scan.latest_mtime_ms,
        digest: scan.digest.clone(),
        total_size: total_uncompressed,
        updated_at_ms: ts,
        device: device_name.to_string(),
        files: scan.cloud_files.clone(),
        archive: Some(CloudArchive {
            name: "save.zip".to_string(),
            size: zip_size,
            sha256: zip_sha,
        }),
    };
    let json = serde_json::to_vec_pretty(&manifest).map_err(|e| format!("生成清单失败：{}", e))?;
    client.upload_file(&snap_id, "manifest.json", &json, |_| {})?;

    // 旧快照清理失败不影响本次同步结果
    cleanup_snapshots(client, key);
    emit_stage(on, "完成", 100.0);
    Ok(())
}

fn download_snapshot(
    client: &mut CloudClient,
    entry: &SaveEntry,
    key: &str,
    snap: &str,
    m: &CloudManifest,
    on: &mut dyn FnMut(SyncProgress),
) -> Result<(), String> {
    if m.kind != entry.kind {
        return Err("云端与本机存档类型不一致".into());
    }
    validate_manifest(m)?;
    let target = PathBuf::from(&entry.path);
    let parent = target
        .parent()
        .ok_or_else(|| "无效的本机存档路径".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{}", e))?;
    let stage = sync::unique_sibling(&target, "gt_cloud");
    let zip_tmp = sync::unique_sibling(&target, "gt_zip");
    let res = (|| -> Result<(), String> {
        if entry.kind == SaveKind::Folder {
            fs::create_dir_all(&stage).map_err(|e| format!("创建临时目录失败：{}", e))?;
        }
        match (m.version, &m.archive) {
            (2, Some(archive)) => {
                // 先定位云端 save.zip
                let Some(snap_id) = client.resolve_dir(&[
                    ROOT_DIR, SAVES_DIR, "games", key, "snapshots", snap,
                ])?
                else {
                    return Err("云端存档快照不存在".into());
                };
                let Some(item) = client.resolve_child(&snap_id, &archive.name, false)? else {
                    return Err(format!("云端压缩包不存在：{}", archive.name));
                };
                if item.size != archive.size {
                    return Err("云端压缩包大小与清单不一致".into());
                }
                emit_progress(on, "下载中", 0, archive.size);
                client.download_file_progress(&item.file_id, &zip_tmp, archive.size.max(1), |done| {
                    emit_progress(on, "下载中", done, archive.size)
                })?;
                let written = fs::metadata(&zip_tmp)
                    .map(|x| x.len())
                    .unwrap_or(0);
                if written != archive.size {
                    return Err("下载压缩包大小不一致".into());
                }
                emit_stage(on, "校验中", 100.0);
                let actual = sha256_file_hex(&zip_tmp)?;
                if !actual.eq_ignore_ascii_case(&archive.sha256) {
                    return Err("压缩包校验失败，云端存档可能已损坏".into());
                }
                let zip_bytes = fs::read(&zip_tmp).map_err(|e| format!("读取压缩包失败：{}", e))?;
                let _ = fs::remove_file(&zip_tmp);
                let entries = read_zip(&zip_bytes)?;
                drop(zip_bytes);

                emit_progress(on, "解压中", 0, m.total_size);
                let mut done = 0u64;
                for f in &m.files {
                    let data = entries
                        .get(&f.path)
                        .ok_or_else(|| format!("压缩包缺少文件：{}", f.path))?;
                    if data.len() as u64 != f.size {
                        return Err(format!("{} 解压后大小不一致", f.path));
                    }
                    if !sha256_bytes_hex(data).eq_ignore_ascii_case(&f.sha256) {
                        return Err(format!("{} 校验失败，云端文件可能已损坏", f.path));
                    }
                    let dest = if entry.kind == SaveKind::Folder {
                        sync::join_rel(&stage, &f.path)
                    } else {
                        stage.clone()
                    };
                    if let Some(p) = dest.parent() {
                        fs::create_dir_all(p).map_err(|e| format!("创建临时目录失败：{}", e))?;
                    }
                    fs::write(&dest, data).map_err(|e| format!("写入 {} 失败：{}", f.path, e))?;
                    if f.mtime_ms > 0 {
                        if let Ok(file) = fs::OpenOptions::new().write(true).open(&dest) {
                            let t = UNIX_EPOCH + Duration::from_millis(f.mtime_ms);
                            let _ = file.set_modified(t);
                        }
                    }
                    done = done.saturating_add(f.size);
                    emit_progress(on, "解压中", done, m.total_size);
                }
            }
            _ => {
                // 兼容旧版 v1 快照：逐文件下载
                emit_progress(on, "下载中", 0, m.total_size);
                let mut done = 0u64;
                for f in &m.files {
                    let parts: Vec<&str> = f.path.split('/').collect();
                    if parts.is_empty() {
                        return Err("云端文件路径无效".into());
                    }
                    let mut dir_segs: Vec<&str> = vec![
                        ROOT_DIR, SAVES_DIR, "games", key, "snapshots", snap, "files",
                    ];
                    dir_segs.extend_from_slice(&parts[..parts.len() - 1]);
                    let Some(parent_id) = client.resolve_dir(&dir_segs)? else {
                        return Err(format!("云端存档文件不存在：{}", f.path));
                    };
                    let Some(item) = client.resolve_child(&parent_id, parts[parts.len() - 1], false)?
                    else {
                        return Err(format!("云端存档文件不存在：{}", f.path));
                    };
                    if item.size != f.size {
                        return Err(format!("{} 云端文件大小与清单不一致", f.path));
                    }
                    let dest = if entry.kind == SaveKind::Folder {
                        sync::join_rel(&stage, &f.path)
                    } else {
                        stage.clone()
                    };
                    if let Some(p) = dest.parent() {
                        fs::create_dir_all(p).map_err(|e| format!("创建临时目录失败：{}", e))?;
                    }
                    let written = client.download_file(&item.file_id, &dest, f.size.max(1))?;
                    if written != f.size {
                        return Err(format!("{} 下载大小不一致", f.path));
                    }
                    let sha = sha256_file_hex(&dest)?;
                    if !sha.eq_ignore_ascii_case(&f.sha256) {
                        return Err(format!("{} 校验失败，云端文件可能已损坏", f.path));
                    }
                    if f.mtime_ms > 0 {
                        if let Ok(file) = fs::OpenOptions::new().write(true).open(&dest) {
                            let t = UNIX_EPOCH + Duration::from_millis(f.mtime_ms);
                            let _ = file.set_modified(t);
                        }
                    }
                    done = done.saturating_add(f.size);
                    emit_progress(on, "下载中", done, m.total_size);
                }
            }
        }
        sync::backup_existing(&entry.name, &target, entry.kind)?;
        sync::replace_target(&target, &stage)?;
        emit_stage(on, "完成", 100.0);
        Ok(())
    })();
    if res.is_err() {
        let _ = sync::remove_path(&stage);
        let _ = fs::remove_file(&zip_tmp);
    }
    res
}

fn compare_info(scan: &LocalScan, m: &CloudManifest) -> CloudCompare {
    CloudCompare {
        local_empty: scan.cloud_files.is_empty(),
        local_mtime_ms: scan.latest_mtime_ms,
        cloud_mtime_ms: m.latest_mtime_ms,
        cloud_updated_at_ms: m.updated_at_ms,
        cloud_device: m.device.clone(),
    }
}

fn push_snapshot(
    client: &mut CloudClient,
    entry: &SaveEntry,
    scan: &LocalScan,
    key: &str,
    remote_manifest: Option<&CloudManifest>,
    device_id: &str,
    device_name: &str,
    on: &mut dyn FnMut(SyncProgress),
) -> Result<(), String> {
    let local_appid = sync::sanitize_appid(&entry.appid);
    let appid = if local_appid.is_empty() {
        remote_manifest
            .map(|m| sync::sanitize_appid(&m.appid))
            .unwrap_or_default()
    } else {
        local_appid
    };
    upload_snapshot(client, entry, scan, key, device_id, device_name, &appid, on)
}

/// 单个游戏同步：云端没有该游戏的存档 → 自动上传本机存档；云端有存档 → 不自动覆盖，
/// 内容相同判「已是最新」，不同则返回双方时间让界面询问用户是否覆盖。
/// 同时返回可能刷新过的登录凭据（调用方需要写回 settings.json）。
pub fn sync_single_entry(
    entry: &SaveEntry,
    device_id: &str,
    device_name: &str,
    auth: &CloudAuth,
) -> (Result<SingleSyncResult, String>, CloudAuth) {
    let mut client = CloudClient::new(auth.clone());
    let res = (|| -> Result<SingleSyncResult, String> {
        if !auth.is_logged_in() {
            return Err("请先扫码登录阿里云盘".into());
        }
        let scan = scan_local(entry)?;
        let remote = find_remote(&mut client, entry)?;
        if let Some((_, _, m)) = &remote {
            if m.kind != entry.kind {
                return Err("云端与本机存档类型不一致".into());
            }
        }
        match remote {
            None => {
                if scan.cloud_files.is_empty() {
                    return Err("本机存档为空，无法上传".into());
                }
                let key = game_keys(entry)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| "game_empty".to_string());
                push_snapshot(
                    &mut client,
                    entry,
                    &scan,
                    &key,
                    None,
                    device_id,
                    device_name,
                    &mut |_| {},
                )?;
                Ok(SingleSyncResult::Uploaded)
            }
            Some((_, _, m)) => {
                if scan.cloud_files.is_empty() {
                    return Ok(SingleSyncResult::NeedConfirm(compare_info(&scan, &m)));
                }
                if scan.digest == m.digest {
                    return Ok(SingleSyncResult::Same);
                }
                Ok(SingleSyncResult::NeedConfirm(compare_info(&scan, &m)))
            }
        }
    })();
    (res, client.auth.clone())
}

/// 拉取存档前的只读预览：只读取云端最新清单并与本机比较，不改动本机或云端。
/// 返回 None 表示云端没有该游戏的存档。
pub fn preview_cloud_entry(
    entry: &SaveEntry,
    auth: &CloudAuth,
) -> (Result<Option<CloudCompare>, String>, CloudAuth) {
    let mut client = CloudClient::new(auth.clone());
    let res = (|| -> Result<Option<CloudCompare>, String> {
        if !auth.is_logged_in() {
            return Err("请先扫码登录阿里云盘".into());
        }
        let scan = scan_local(entry)?;
        let remote = find_remote(&mut client, entry)?;
        let Some((_, _, m)) = remote else {
            return Ok(None);
        };
        if m.kind != entry.kind {
            return Err("云端与本机存档类型不一致".into());
        }
        Ok(Some(compare_info(&scan, &m)))
    })();
    (res, client.auth.clone())
}

/// 用户在覆盖确认弹窗中选择方向后强制执行：Pull 拉取云端覆盖本机，Push 上传本机覆盖云端。
pub fn sync_entry_direction(
    entry: &SaveEntry,
    device_id: &str,
    device_name: &str,
    auth: &CloudAuth,
    direction: SyncDirection,
) -> (Result<SingleSyncResult, String>, CloudAuth) {
    sync_entry_direction_with_progress(entry, device_id, device_name, auth, direction, |_| {})
}

/// 同 `sync_entry_direction`，但每次进度变化都会回调 `on_progress`（打包 / 上传 / 下载 / 解压百分比）。
pub fn sync_entry_direction_with_progress<F: FnMut(SyncProgress)>(
    entry: &SaveEntry,
    device_id: &str,
    device_name: &str,
    auth: &CloudAuth,
    direction: SyncDirection,
    mut on_progress: F,
) -> (Result<SingleSyncResult, String>, CloudAuth) {
    let mut client = CloudClient::new(auth.clone());
    let on = &mut on_progress;
    let res = (|| -> Result<SingleSyncResult, String> {
        if !auth.is_logged_in() {
            return Err("请先扫码登录阿里云盘".into());
        }
        emit_stage(on, "准备中", 0.0);
        let scan = scan_local(entry)?;
        emit_stage(on, "准备中", 100.0);
        let remote = find_remote(&mut client, entry)?;
        if let Some((_, _, m)) = &remote {
            if m.kind != entry.kind {
                return Err("云端与本机存档类型不一致".into());
            }
        }
        match direction {
            SyncDirection::Pull => {
                let Some((key, snap, m)) = remote else {
                    return Err("云端没有该游戏的存档，无法拉取".into());
                };
                download_snapshot(&mut client, entry, &key, &snap, &m, on)?;
                Ok(SingleSyncResult::Downloaded)
            }
            SyncDirection::Push => {
                if scan.cloud_files.is_empty() {
                    return Err("本机存档为空，无法上传".into());
                }
                match remote {
                    Some((key, _, m)) => {
                        push_snapshot(
                            &mut client,
                            entry,
                            &scan,
                            &key,
                            Some(&m),
                            device_id,
                            device_name,
                            on,
                        )?;
                    }
                    None => {
                        let key = game_keys(entry)
                            .into_iter()
                            .next()
                            .unwrap_or_else(|| "game_empty".to_string());
                        push_snapshot(
                            &mut client,
                            entry,
                            &scan,
                            &key,
                            None,
                            device_id,
                            device_name,
                            on,
                        )?;
                    }
                }
                Ok(SingleSyncResult::Uploaded)
            }
        }
    })();
    (res, client.auth.clone())
}

// ============================================================ 编码工具 ============================================================

fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn query_encode(s: &str) -> String {
    pct_encode(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_digest_roundtrip() {
        let files = vec![CloudFile {
            path: "save.dat".into(),
            size: 3,
            mtime_ms: 1,
            sha256: "a".repeat(64),
        }];
        let m = CloudManifest {
            version: 1,
            kind: SaveKind::Folder,
            total_size: 3,
            digest: content_digest(&files),
            files,
            ..Default::default()
        };
        assert!(validate_manifest(&m).is_ok());
    }

    #[test]
    fn zip_roundtrip_store_and_deflate() {
        let mut z = ZipBuilder::new();
        z.add_file("save.dat", b"hello save data 123", 1_700_000_000_000).unwrap();
        let pattern: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
        z.add_file("sub/dir/blob.bin", &pattern, 1_700_000_000_000).unwrap();
        let bytes = z.finish().unwrap();
        assert_eq!(&bytes[..4], &ZIP_LOCAL_SIG.to_le_bytes());
        let files = read_zip(&bytes).unwrap();
        assert_eq!(files.get("save.dat").unwrap().as_slice(), b"hello save data 123");
        assert_eq!(files.get("sub/dir/blob.bin").unwrap(), &pattern);
    }

    #[test]
    fn zip_rejects_traversal() {
        let mut z = ZipBuilder::new();
        z.add_file("../evil.txt", b"x", 0).unwrap();
        let bytes = z.finish().unwrap();
        assert!(read_zip(&bytes).is_err());
    }

    #[test]
    fn manifest_v2_archive_validate() {
        let files = vec![CloudFile {
            path: "save.dat".into(),
            size: 3,
            mtime_ms: 1,
            sha256: "a".repeat(64),
        }];
        let m = CloudManifest {
            version: 2,
            kind: SaveKind::Folder,
            total_size: 3,
            digest: content_digest(&files),
            files,
            archive: Some(CloudArchive {
                name: "save.zip".into(),
                size: 128,
                sha256: "b".repeat(64),
            }),
            ..Default::default()
        };
        assert!(validate_manifest(&m).is_ok());
        let mut bad = m.clone();
        bad.archive.as_mut().unwrap().name = "../x.zip".into();
        assert!(validate_manifest(&bad).is_err());
        let mut missing = m.clone();
        missing.archive = None;
        assert!(validate_manifest(&missing).is_err());
    }

    #[test]
    fn query_encoding_roundtrip() {
        assert_eq!(query_encode("a b/c?d=e"), "a%20b%2Fc%3Fd%3De");
    }

    #[test]
    fn parse_qr_poll_states() {
        assert_eq!(
            parse_qr_poll(&json!({"status": "WaitLogin"})).unwrap(),
            QrPoll::Waiting
        );
        assert_eq!(
            parse_qr_poll(&json!({"status": "ScanSuccess"})).unwrap(),
            QrPoll::Scanned
        );
        assert_eq!(
            parse_qr_poll(&json!({"status": "Expired"})).unwrap(),
            QrPoll::Expired
        );
        assert_eq!(
            parse_qr_poll(&json!({"status": "LoginSuccess", "authCode": "code123"})).unwrap(),
            QrPoll::Confirmed
        );
    }
}