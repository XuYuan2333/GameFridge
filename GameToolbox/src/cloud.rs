//! 第三方云盘 WebDAV 云存档（兼容 Alist / OpenList / CloudDrive2 / 坚果云 / Nextcloud 等）：
//! - 手动勾选游戏后一键「云同步」，只同步已勾选条目；
//! - 每个游戏在远端按 AppID（优先）或游戏名哈希分目录，每次上传写入不可变快照
//!   `games/<key>/snapshots/<时间戳_设备>/files/... + manifest.json`，保留最近 5 个快照；
//! - 下载端先写同盘临时目录、逐文件校验大小与 SHA-256，再备份本机旧存档（保留 5 份）后整份替换；
//! - 内容一致直接判定已是最新；不同则最后修改时间较新的一方覆盖较旧一方（时间相同按摘要决定，保证收敛）。
use crate::native;
use crate::store::Settings;
use crate::sync::{self, FileMeta, LocalFile, SaveEntry, SaveKind, SaveStore};
use crate::updater::{sha256_bytes_hex, sha256_file_hex, Sha256};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TIMEOUT_MS: u32 = 30_000;
const TRANSFER_TIMEOUT_MS: u32 = 180_000;
const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
const MAX_XML_BYTES: usize = 8 * 1024 * 1024;
const MAX_CLOUD_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_CLOUD_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
const SNAPSHOT_KEEP: usize = 5;
const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getcontentlength/><d:getlastmodified/></d:prop></d:propfind>"#;

// ============================================================ 配置 ============================================================

#[derive(Clone, Debug)]
pub struct WebDavConfig {
    pub base_url: String,
    pub username: String,
    pub password: String,
    pub remote_dir: String,
}

impl WebDavConfig {
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            base_url: s.cloud_webdav_url.clone(),
            username: s.cloud_webdav_user.clone(),
            password: s.cloud_webdav_pass.clone(),
            remote_dir: s.cloud_webdav_dir.clone(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let _ = self.normalized()?;
        Ok(())
    }

    fn normalized(&self) -> Result<(String, Vec<String>), String> {
        let raw_url = self.base_url.trim().trim_end_matches('/').to_string();
        if raw_url.is_empty() {
            return Err("请先填写 WebDAV 地址".into());
        }
        let lower = raw_url.to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            return Err("WebDAV 地址需要以 http:// 或 https:// 开头".into());
        }
        if raw_url.contains('?') || raw_url.contains('#') || raw_url.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("WebDAV 地址包含无效字符".into());
        }
        // 地址路径里可能包含中文网盘目录（如 Alist 的 /dav/阿里云盘）：只把路径中的非 ASCII 字节转成 %XX，
        // 交给 WinINet 的标准 ASCII URL；已经编码的 %E6... 保持原样。
        let mut url = raw_url;
        if let Some(sep) = url.find("://") {
            let host_start = sep + 3;
            if let Some(slash_rel) = url[host_start..].find('/') {
                let path_start = host_start + slash_rel;
                let mut encoded = String::with_capacity(url.len() + 16);
                encoded.push_str(&url[..path_start]);
                for &b in url.as_bytes()[path_start..].iter() {
                    if b >= 0x80 {
                        encoded.push_str(&format!("%{:02X}", b));
                    } else {
                        encoded.push(b as char);
                    }
                }
                url = encoded;
            }
        }
        let raw_dir = self.remote_dir.trim().replace('\\', "/");
        let raw_dir = if raw_dir.is_empty() {
            "GameToolbox/Saves".to_string()
        } else {
            raw_dir
        };
        let mut segs: Vec<String> = Vec::new();
        for part in raw_dir.split('/') {
            if part.is_empty() {
                continue;
            }
            if part == "." || part == ".." || part.chars().count() > 80 || part.chars().any(|c| c.is_control()) {
                return Err("远端目录名称无效".into());
            }
            segs.push(part.to_string());
        }
        if segs.is_empty() {
            return Err("远端目录不能为空".into());
        }
        if segs.len() > 8 {
            return Err("远端目录层级过深（最多 8 层）".into());
        }
        Ok((url, segs))
    }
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
}

#[derive(Clone, Debug, Default)]
pub struct CloudSyncSummary {
    pub uploaded: usize,
    pub downloaded: usize,
    pub same: usize,
    pub failed: usize,
    pub first_error: Option<String>,
}

pub fn format_summary(res: Result<CloudSyncSummary, String>) -> (String, bool) {
    match res {
        Err(e) => (format!("云同步失败：{}", e), true),
        Ok(s) => {
            if s.failed > 0 {
                if s.uploaded + s.downloaded > 0 {
                    (
                        format!(
                            "云同步部分完成：上传 {}，下载 {}，{} 项失败",
                            s.uploaded, s.downloaded, s.failed
                        ),
                        true,
                    )
                } else {
                    (
                        format!("云同步失败：{}", s.first_error.unwrap_or_else(|| "未知错误".into())),
                        true,
                    )
                }
            } else if s.uploaded + s.downloaded == 0 {
                ("云存档已是最新".to_string(), false)
            } else {
                let mut t = format!("云同步完成：上传 {}，下载 {}", s.uploaded, s.downloaded);
                if s.same > 0 {
                    t.push_str(&format!("，{} 个已是最新", s.same));
                }
                (t, false)
            }
        }
    }
}

// ============================================================ WebDAV 客户端 ============================================================

struct DavCtx {
    base: String,
    dir_segs: Vec<String>,
    auth_header: Option<String>,
    created: HashSet<String>,
}

impl DavCtx {
    fn new(cfg: &WebDavConfig) -> Result<Self, String> {
        let (base, dir_segs) = cfg.normalized()?;
        let auth_header = if cfg.username.is_empty() && cfg.password.is_empty() {
            None
        } else {
            let raw = format!("{}:{}", cfg.username, cfg.password);
            Some(format!("Authorization: Basic {}\r\n", base64(raw.as_bytes())))
        };
        Ok(Self {
            base,
            dir_segs,
            auth_header,
            created: HashSet::new(),
        })
    }

    fn headers(&self, extra: &str) -> String {
        let mut h = String::new();
        if let Some(a) = &self.auth_header {
            h.push_str(a);
        }
        h.push_str(extra);
        h
    }

    fn url_for(&self, extra: &[String], is_dir: bool) -> String {
        let chain: Vec<String> = self
            .dir_segs
            .iter()
            .cloned()
            .chain(extra.iter().cloned())
            .collect();
        self.url_for_chain(&chain, is_dir)
    }

    /// `chain` 是相对于 WebDAV 根地址的完整目录段（包含 `dir_segs`）。
    fn url_for_chain(&self, chain: &[String], is_dir: bool) -> String {
        let mut url = self.base.clone();
        for seg in chain {
            url.push('/');
            url.push_str(&pct_encode_seg(seg));
        }
        if is_dir {
            url.push('/');
        }
        url
    }

    fn send(
        &self,
        method: &str,
        url: &str,
        headers: &str,
        body: Option<&[u8]>,
        max_bytes: usize,
        timeout_ms: u32,
    ) -> Result<(u32, Vec<u8>), String> {
        native::http_request_raw(method, url, headers, body, max_bytes, timeout_ms)
    }

    /// 创建远端目录（递归创建本级与所有父级；已存在的目录返回 405 也视为成功）。
    fn ensure_subdir(&mut self, extra: &[String]) -> Result<(), String> {
        let chain: Vec<String> = self
            .dir_segs
            .iter()
            .cloned()
            .chain(extra.iter().cloned())
            .collect();
        let mut prefix: Vec<String> = Vec::new();
        for seg in chain {
            prefix.push(seg);
            let key = prefix.join("/");
            if self.created.contains(&key) {
                continue;
            }
            let url = self.url_for_chain(&prefix, true);
            let headers = self.headers("Depth: 0\r\n");
            let (st, body) = self.send("MKCOL", &url, &headers, None, 64 * 1024, TIMEOUT_MS)?;
            match st {
                200 | 201 | 204 | 405 => {
                    self.created.insert(key);
                }
                401 | 403 => return Err(http_error("创建云端目录", st, &body)),
                409 => {
                    return Err(
                        "创建云端目录失败（HTTP 409）：请确认 WebDAV 地址指向可写的网盘目录（如 Alist 的 http://IP:5244/dav/网盘名）以及远端目录名"
                            .into(),
                    )
                }
                _ => return Err(http_error("创建云端目录", st, &body)),
            }
        }
        Ok(())
    }

    fn propfind(&self, extra: &[String], depth: u32) -> Result<(u32, Vec<u8>), String> {
        let url = self.url_for(extra, true);
        let headers = self.headers(&format!(
            "Depth: {}\r\nContent-Type: application/xml; charset=utf-8\r\nAccept: */*\r\n",
            depth
        ));
        self.send(
            "PROPFIND",
            &url,
            &headers,
            Some(PROPFIND_BODY.as_bytes()),
            MAX_XML_BYTES,
            TIMEOUT_MS,
        )
    }

    fn list_subdirs(&mut self, extra: &[String]) -> Result<Vec<String>, String> {
        let url = self.url_for(extra, true);
        let (st, body) = self.propfind(extra, 1)?;
        match st {
            200 | 207 => {
                let xml = String::from_utf8_lossy(&body);
                let mut out: Vec<String> = Vec::new();
                for item in parse_propfind(&xml, &url) {
                    if item.is_dir && !out.contains(&item.name) {
                        out.push(item.name);
                    }
                }
                Ok(out)
            }
            404 | 409 => Ok(Vec::new()),
            401 | 403 => Err(http_error("读取云端目录", st, &body)),
            _ => Err(http_error("读取云端目录", st, &body)),
        }
    }

    fn get_file(&self, extra: &[String], max_bytes: usize) -> Result<Option<Vec<u8>>, String> {
        let url = self.url_for(extra, false);
        let headers = self.headers("Accept: */*\r\n");
        let (st, body) = self.send("GET", &url, &headers, None, max_bytes, TIMEOUT_MS)?;
        match st {
            200..=299 => Ok(Some(body)),
            404 | 409 => Ok(None),
            401 | 403 => Err(http_error("读取云端文件", st, &body)),
            _ => Err(http_error("读取云端文件", st, &body)),
        }
    }

    fn put_file(&self, extra: &[String], bytes: &[u8], content_type: &str) -> Result<(), String> {
        let url = self.url_for(extra, false);
        let headers = self.headers(&format!("Content-Type: {}\r\n", content_type));
        let (st, body) = self.send(
            "PUT",
            &url,
            &headers,
            Some(bytes),
            256 * 1024,
            TRANSFER_TIMEOUT_MS,
        )?;
        match st {
            200..=299 => Ok(()),
            401 | 403 => Err(http_error("上传云端文件", st, &body)),
            409 => Err("上传云端文件失败（HTTP 409）：云端目录不存在".into()),
            _ => Err(http_error("上传云端文件", st, &body)),
        }
    }

    fn delete_file(&self, extra: &[String]) -> Result<(), String> {
        let url = self.url_for(extra, false);
        let headers = self.headers("");
        let (st, body) = self.send("DELETE", &url, &headers, None, 64 * 1024, TIMEOUT_MS)?;
        match st {
            200..=299 | 404 => Ok(()),
            _ => Err(http_error("删除云端测试文件", st, &body)),
        }
    }

    fn download_file(&self, extra: &[String], dest: &Path, max_bytes: u64) -> Result<u64, String> {
        let url = self.url_for(extra, false);
        let headers = self.headers("Accept: */*\r\n");
        let dest_str = dest.to_string_lossy().to_string();
        let (st, written, err_body) = native::http_download_with_headers(
            &url,
            &headers,
            &dest_str,
            max_bytes,
            TRANSFER_TIMEOUT_MS,
        )?;
        match st {
            200..=299 => Ok(written),
            401 | 403 => Err(http_error("下载云端文件", st, &err_body)),
            404 => Err("云端存档文件不存在（404）".into()),
            _ => Err(http_error("下载云端文件", st, &err_body)),
        }
    }

    fn delete_dir(&self, extra: &[String]) -> Result<(), String> {
        let url = self.url_for(extra, true);
        let headers = self.headers("");
        let (st, body) = self.send("DELETE", &url, &headers, None, 64 * 1024, TIMEOUT_MS)?;
        match st {
            200 | 202 | 204 | 404 => Ok(()),
            401 | 403 => Err(http_error("清理旧云端快照", st, &body)),
            _ => Err(http_error("清理旧云端快照", st, &body)),
        }
    }
}

fn http_error(action: &str, status: u32, body: &[u8]) -> String {
    match status {
        401 => "WebDAV 认证失败（401）：请检查用户名和密码（坚果云 / 第三方服务请使用应用密码）".into(),
        403 => "WebDAV 拒绝访问（403）：请检查账号权限或目录是否可写".into(),
        404 => "WebDAV 地址或云端路径不存在（404）".into(),
        405 => "WebDAV 请求被拒绝（405）：请检查地址是否指向 WebDAV 入口".into(),
        _ => {
            let snippet: String = String::from_utf8_lossy(body)
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(120)
                .collect();
            if snippet.is_empty() {
                format!("{}失败（HTTP {}）", action, status)
            } else {
                format!("{}失败（HTTP {}）：{}", action, status, snippet)
            }
        }
    }
}

// ============================================================ 测试连接 ============================================================

pub fn test_connection(cfg: &WebDavConfig) -> Result<String, String> {
    let mut ctx = DavCtx::new(cfg)?;
    // 1) 探测 WebDAV 根地址与认证
    let base_root = format!("{}/", ctx.base);
    let headers = ctx.headers("Depth: 0\r\nContent-Type: application/xml; charset=utf-8\r\n");
    let (st, body) = ctx.send(
        "PROPFIND",
        &base_root,
        &headers,
        Some(PROPFIND_BODY.as_bytes()),
        256 * 1024,
        TIMEOUT_MS,
    )?;
    match st {
        200 | 207 => {}
        404 => {
            return Err(
                "WebDAV 地址不存在（404）：Alist / OpenList 请填到可写的网盘目录，如 http://IP:5244/dav/网盘名".into(),
            )
        }
        401 | 403 => return Err(http_error("连接 WebDAV", st, &body)),
        _ => return Err(http_error("连接 WebDAV", st, &body)),
    }
    // 2) 创建并确认远端目录
    ctx.ensure_subdir(&[])?;
    let _ = ctx.list_subdirs(&[])?;
    // 3) 写一个探针文件并删除，确认账号确实有写入权限
    let probe_name = format!("gt_probe_{}.txt", now_ms());
    let probe_segs = vec![probe_name];
    if let Err(e) = ctx.put_file(&probe_segs, b"GameToolbox WebDAV probe", "text/plain; charset=utf-8") {
        return Err(format!(
            "{}（请确认 WebDAV 地址指向可写目录，例如 Alist 的 /dav/网盘名；远端目录：{}）",
            e,
            ctx.dir_segs.join("/")
        ));
    }
    let _ = ctx.delete_file(&probe_segs);
    Ok("连接成功，远端目录可读写".to_string())
}

// ============================================================ 云同步主流程 ============================================================

fn segs(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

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
    if m.version != 1 {
        return Err("云端清单版本不支持".into());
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
            return Err(format!("文件 {} 超过 128 MB，云同步不支持", f.rel));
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

fn read_latest_manifest(
    ctx: &mut DavCtx,
    key: &str,
) -> Result<Option<(String, CloudManifest)>, String> {
    let snaps_root = segs(&["games", key, "snapshots"]);
    let mut snaps = ctx.list_subdirs(&snaps_root)?;
    snaps.sort_by(|a, b| b.cmp(a));
    for snap in snaps.into_iter().take(8) {
        if snap.is_empty()
            || snap.len() > 80
            || !snap
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            continue;
        }
        let msegs = segs(&["games", key, "snapshots", &snap, "manifest.json"]);
        let Some(bytes) = ctx.get_file(&msegs, MAX_MANIFEST_BYTES)? else {
            continue;
        };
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
    ctx: &mut DavCtx,
    entry: &SaveEntry,
) -> Result<Option<(String, String, CloudManifest)>, String> {
    let mut best: Option<(String, String, CloudManifest)> = None;
    let keys = game_keys(entry);
    for key in &keys {
        if let Some((snap, m)) = read_latest_manifest(ctx, key)? {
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
        for key in ctx.list_subdirs(&segs(&["games"]))? {
            if keys.contains(&key) || !key.starts_with("app_") {
                continue;
            }
            if let Some((snap, m)) = read_latest_manifest(ctx, &key)? {
                if sync::same_game(&entry.appid, &entry.name, &m.appid, &m.name) {
                    extra.push((key, snap, m));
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

fn cleanup_snapshots(ctx: &mut DavCtx, key: &str) -> Result<(), String> {
    let base = segs(&["games", key, "snapshots"]);
    let mut dirs = ctx.list_subdirs(&base)?;
    dirs.sort_by(|a, b| b.cmp(a));
    for old in dirs.into_iter().skip(SNAPSHOT_KEEP) {
        let mut s = base.clone();
        s.push(old);
        let _ = ctx.delete_dir(&s);
    }
    Ok(())
}

fn upload_snapshot(
    ctx: &mut DavCtx,
    entry: &SaveEntry,
    scan: &LocalScan,
    key: &str,
    device_id: &str,
    device_name: &str,
    appid: &str,
) -> Result<(), String> {
    let ts = now_ms();
    let snap = format!("{:013}_{}", ts, short_device_id(device_id));
    let snap_root = segs(&["games", key, "snapshots", &snap]);
    let mut dir_extra = snap_root.clone();
    dir_extra.push("files".into());
    ctx.ensure_subdir(&dir_extra)?;

    for (f, lf) in scan.cloud_files.iter().zip(scan.entries.iter()) {
        let parts: Vec<&str> = f.path.split('/').collect();
        if parts.len() > 1 {
            let mut parent_extra = dir_extra.clone();
            for seg in &parts[..parts.len() - 1] {
                parent_extra.push((*seg).to_string());
            }
            ctx.ensure_subdir(&parent_extra)?;
        }
        let mut fsegs = dir_extra.clone();
        for seg in &parts {
            fsegs.push((*seg).to_string());
        }
        let bytes = fs::read(&lf.abs).map_err(|e| format!("读取 {} 失败：{}", f.path, e))?;
        if bytes.len() as u64 != f.size || sha256_bytes_hex(&bytes) != f.sha256 {
            return Err(format!("{} 在同步过程中发生变化，请重试", f.path));
        }
        ctx.put_file(&fsegs, &bytes, "application/octet-stream")?;
    }

    // 上传期间游戏可能仍在写存档：确认文件列表 / 大小 / 修改时间没变再提交清单
    let after = sync::collect_local_files(&entry.path, entry.kind)?;
    if !sync::files_match_snapshot(&scan.entries, &after) {
        return Err("存档在云同步过程中发生变化，请重试".into());
    }

    let manifest = CloudManifest {
        version: 1,
        name: entry.name.clone(),
        appid: appid.to_string(),
        kind: entry.kind,
        latest_mtime_ms: scan.latest_mtime_ms,
        digest: scan.digest.clone(),
        total_size: scan.cloud_files.iter().map(|f| f.size).sum(),
        updated_at_ms: ts,
        device: device_name.to_string(),
        files: scan.cloud_files.clone(),
    };
    let json = serde_json::to_vec_pretty(&manifest).map_err(|e| format!("生成清单失败：{}", e))?;
    let mut msegs = snap_root;
    msegs.push("manifest.json".into());
    ctx.put_file(&msegs, &json, "application/json; charset=utf-8")?;

    // 旧快照清理失败不影响本次同步结果
    let _ = cleanup_snapshots(ctx, key);
    Ok(())
}

fn download_snapshot(
    ctx: &mut DavCtx,
    entry: &SaveEntry,
    key: &str,
    snap: &str,
    m: &CloudManifest,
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
    let res = (|| -> Result<(), String> {
        if entry.kind == SaveKind::Folder {
            fs::create_dir_all(&stage).map_err(|e| format!("创建临时目录失败：{}", e))?;
        }
        for f in &m.files {
            let dest = if entry.kind == SaveKind::Folder {
                sync::join_rel(&stage, &f.path)
            } else {
                stage.clone()
            };
            if let Some(p) = dest.parent() {
                fs::create_dir_all(p).map_err(|e| format!("创建临时目录失败：{}", e))?;
            }
            let mut fsegs = segs(&["games", key, "snapshots", snap, "files"]);
            for seg in f.path.split('/') {
                fsegs.push(seg.to_string());
            }
            let written = ctx.download_file(&fsegs, &dest, f.size.max(1))?;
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
        }
        sync::backup_existing(&entry.name, &target, entry.kind)?;
        sync::replace_target(&target, &stage)
    })();
    if res.is_err() {
        let _ = sync::remove_path(&stage);
    }
    res
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Uploaded,
    Downloaded,
    Same,
}

fn sync_entry(
    ctx: &mut DavCtx,
    entry: &SaveEntry,
    device_id: &str,
    device_name: &str,
) -> Result<Outcome, String> {
    let scan = scan_local(entry)?;
    let remote = find_remote(ctx, entry)?;
    if let Some((_, _, m)) = &remote {
        if m.kind != entry.kind {
            return Err("云端与本机存档类型不一致".into());
        }
    }
    if scan.cloud_files.is_empty() {
        if let Some((key, snap, m)) = remote {
            download_snapshot(ctx, entry, &key, &snap, &m)?;
            return Ok(Outcome::Downloaded);
        }
        return Err("本机存档为空".into());
    }
    match remote {
        None => {
            let key = game_keys(entry)
                .into_iter()
                .next()
                .unwrap_or_else(|| "game_empty".to_string());
            let appid = sync::sanitize_appid(&entry.appid);
            upload_snapshot(ctx, entry, &scan, &key, device_id, device_name, &appid)?;
            Ok(Outcome::Uploaded)
        }
        Some((key, snap, m)) => {
            if scan.digest == m.digest {
                return Ok(Outcome::Same);
            }
            let upload = if scan.latest_mtime_ms != m.latest_mtime_ms {
                scan.latest_mtime_ms > m.latest_mtime_ms
            } else {
                scan.digest > m.digest
            };
            if upload {
                // 本机手动条目可能缺少 AppID：沿用远端清单里的 AppID，避免覆盖后丢失
                let local_appid = sync::sanitize_appid(&entry.appid);
                let appid = if local_appid.is_empty() {
                    sync::sanitize_appid(&m.appid)
                } else {
                    local_appid
                };
                upload_snapshot(ctx, entry, &scan, &key, device_id, device_name, &appid)?;
                Ok(Outcome::Uploaded)
            } else {
                download_snapshot(ctx, entry, &key, &snap, &m)?;
                Ok(Outcome::Downloaded)
            }
        }
    }
}

/// 手动一键云同步：只处理 `save = true` 且本地路径非空的条目。
pub fn run_cloud_sync(
    store: &Arc<Mutex<SaveStore>>,
    cfg: &WebDavConfig,
) -> Result<CloudSyncSummary, String> {
    let (selected, device_id, device_name) = {
        let st = store.lock().map_err(|_| "存档数据忙".to_string())?;
        let sel: Vec<SaveEntry> = st
            .entries
            .iter()
            .filter(|e| e.sync && !e.name.trim().is_empty() && !e.path.trim().is_empty())
            .cloned()
            .collect();
        (sel, st.device_id.clone(), sync::device_name())
    };
    if selected.is_empty() {
        return Err("请先勾选要同步的游戏".into());
    }
    let mut ctx = DavCtx::new(cfg)?;
    ctx.ensure_subdir(&[])?;
    let mut summary = CloudSyncSummary::default();
    for entry in &selected {
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            sync_entry(&mut ctx, entry, &device_id, &device_name)
        }))
        .unwrap_or_else(|_| Err("云同步过程异常中断".to_string()));
        match res {
            Ok(Outcome::Uploaded) => summary.uploaded += 1,
            Ok(Outcome::Downloaded) => summary.downloaded += 1,
            Ok(Outcome::Same) => summary.same += 1,
            Err(e) => {
                summary.failed += 1;
                if summary.first_error.is_none() {
                    summary.first_error = Some(format!("{}：{}", entry.name, e));
                }
            }
        }
    }
    Ok(summary)
}

// ============================================================ 编码 / XML 解析工具 ============================================================

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    let mut i = 0;
    while i + 3 <= bytes.len() {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8) | bytes[i + 2] as u32;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(T[((n >> 6) & 63) as usize] as char);
        out.push(T[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = bytes.len() - i;
    if rem == 1 {
        let n = (bytes[i] as u32) << 16;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8);
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(T[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

fn pct_encode_seg(s: &str) -> String {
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

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = (b[i + 1] as char).to_digit(16);
            let l = (b[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (h, l) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn xml_unescape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i..];
        let Some(semi) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        let ent = &after[1..semi];
        let mut handled = true;
        match ent {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ => {
                if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                    if let Some(c) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
                        out.push(c);
                    } else {
                        handled = false;
                    }
                } else if let Some(dec) = ent.strip_prefix('#') {
                    if let Some(c) = dec.parse::<u32>().ok().and_then(char::from_u32) {
                        out.push(c);
                    } else {
                        handled = false;
                    }
                } else {
                    handled = false;
                }
            }
        }
        if handled {
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

fn url_path(url: &str) -> String {
    let rest = match url.find("://") {
        Some(i) => &url[i + 3..],
        None => url,
    };
    match rest.find('/') {
        Some(i) => rest[i..].to_string(),
        None => "/".to_string(),
    }
}

fn href_to_path(href: &str) -> String {
    let mut s = href.trim();
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let after = &s[s.find("://").map(|i| i + 3).unwrap_or(0)..];
        s = match after.find('/') {
            Some(i) => &after[i..],
            None => "/",
        };
    }
    if let Some(i) = s.find(['?', '#']) {
        s = &s[..i];
    }
    s.to_string()
}

#[derive(Default)]
struct DavItemRaw {
    href: String,
    is_dir: bool,
}

struct DavItem {
    name: String,
    is_dir: bool,
}

/// 极简 PROPFIND 多状态 XML 解析：兼容任意命名空间前缀（d: / D: / lp1: / 无前缀）。
fn parse_propfind(xml: &str, req_url: &str) -> Vec<DavItem> {
    let mut raws: Vec<DavItemRaw> = Vec::new();
    let mut cur: Option<DavItemRaw> = None;
    let mut in_href = false;
    let mut href_buf = String::new();
    let mut pos = 0usize;
    while pos < xml.len() {
        if in_href {
            match xml[pos..].find('<') {
                Some(rel) => {
                    href_buf.push_str(&xml[pos..pos + rel]);
                    pos += rel;
                }
                None => {
                    href_buf.push_str(&xml[pos..]);
                    break;
                }
            }
        }
        let Some(lt_rel) = xml[pos..].find('<') else {
            break;
        };
        pos += lt_rel;
        let Some(gt_rel) = xml[pos..].find('>') else {
            break;
        };
        let inner = &xml[pos + 1..pos + gt_rel];
        pos += gt_rel + 1;
        let t = inner.trim();
        if t.is_empty() || t.starts_with('!') || t.starts_with('?') {
            continue;
        }
        let closing = t.starts_with('/');
        let body = if closing { t[1..].trim_start() } else { t };
        let self_close = body.ends_with('/');
        let body_trim = body.trim_end_matches('/').trim_end();
        let raw_name = body_trim
            .split(|c: char| c.is_whitespace())
            .next()
            .unwrap_or("");
        let local = raw_name
            .rsplit(':')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match local.as_str() {
            "response" => {
                if closing {
                    if let Some(c) = cur.take() {
                        raws.push(c);
                    }
                } else if !self_close {
                    cur = Some(DavItemRaw::default());
                }
            }
            "href" => {
                if closing {
                    in_href = false;
                    if let Some(c) = cur.as_mut() {
                        c.href = xml_unescape(href_buf.trim());
                    }
                    href_buf.clear();
                } else if !self_close {
                    in_href = true;
                    href_buf.clear();
                }
            }
            "collection" => {
                if !closing {
                    if let Some(c) = cur.as_mut() {
                        c.is_dir = true;
                    }
                }
            }
            _ => {}
        }
    }

    let req_path = percent_decode(&url_path(req_url));
    let req_trim = req_path.trim_end_matches('/').to_string();
    let mut out = Vec::new();
    for raw in raws {
        if raw.href.is_empty() {
            continue;
        }
        let path = percent_decode(&href_to_path(&raw.href));
        if path.trim_end_matches('/') == req_trim {
            continue;
        }
        let trimmed = path.trim_end_matches('/');
        let name = trimmed.rsplit('/').next().unwrap_or("");
        if name.is_empty() || name == "." || name == ".." {
            continue;
        }
        out.push(DavItem {
            name: name.to_string(),
            is_dir: raw.is_dir,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_basic() {
        assert_eq!(base64(b"user:pass"), "dXNlcjpwYXNz");
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"ab"), "YWI=");
    }

    #[test]
    fn percent_encoding_roundtrip() {
        let s = "测试 save 01";
        assert_eq!(percent_decode(&pct_encode_seg(s)), s);
    }

    #[test]
    fn parse_propfind_namespaces() {
        let xml = r#"<?xml version="1.0"?>
<D:multistatus xmlns:D="DAV:">
  <D:response>
    <D:href>/dav/GameToolbox/Saves/</D:href>
    <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
  </D:response>
  <D:response>
    <D:href>/dav/GameToolbox/Saves/game%20one/</D:href>
    <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat>
  </D:response>
  <D:response>
    <D:href>/dav/GameToolbox/Saves/file.txt</D:href>
    <D:propstat><D:prop><D:resourcetype/></D:prop></D:propstat>
  </D:response>
</D:multistatus>"#;
        let items = parse_propfind(xml, "http://host/dav/GameToolbox/Saves/");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "game one");
        assert!(items[0].is_dir);
        assert_eq!(items[1].name, "file.txt");
        assert!(!items[1].is_dir);
    }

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
}
