//! OpenAI 兼容 AI 存档识别：
//! 1) 检查用户选择的游戏安装文件夹（Steam 清单、exe、存档样式子目录）；
//! 2) 联网检索 Bing RSS 文档 / 攻略摘要（并抓取 PCGamingWiki 等页面片段）；
//! 3) 调用 `/chat/completions` 识别游戏名、Steam AppID 与 Windows 存档文件夹候选；
//! 4) 在本机展开 `%APPDATA%` / `%LOCALAPPDATA%` / `%USERPROFILE%\Documents` / `<gamedir>` 等模板，
//!    校验真实存在的文件夹，返回可勾选同步的条目信息与局域网配置令牌。
//! 只在后台线程调用；模块本身不碰界面状态。

use crate::cover;
use crate::native;
use crate::sync;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_MODEL: &str = "gpt-4o-mini";

#[derive(Clone, Debug)]
pub struct AiConfig {
    pub base_url: String,
    pub model: String,
    pub api_key: String,
}

impl AiConfig {
    pub fn new(base_url: &str, model: &str, api_key: &str) -> Self {
        Self {
            base_url: base_url.trim().to_string(),
            model: model.trim().to_string(),
            api_key: api_key.trim().to_string(),
        }
    }

    pub fn is_configured(&self) -> bool {
        !self.base_url.trim().is_empty()
            && !self.model.trim().is_empty()
            && !self.api_key.trim().is_empty()
    }

    pub fn missing_hint(&self) -> String {
        let mut miss = Vec::new();
        if self.base_url.trim().is_empty() {
            miss.push("API 地址");
        }
        if self.model.trim().is_empty() {
            miss.push("模型名称");
        }
        if self.api_key.trim().is_empty() {
            miss.push("API Key");
        }
        if miss.is_empty() {
            String::new()
        } else {
            format!("请先在「设置 → AI 模型」填写：{}", miss.join(" / "))
        }
    }
}

pub fn chat_url(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    if b.ends_with("/chat/completions") {
        b.to_string()
    } else {
        format!("{}/chat/completions", b)
    }
}

fn parse_api_error(status: u32, body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let detail = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            let t: String = text.trim().chars().take(160).collect();
            if t.is_empty() {
                format!("HTTP {}", status)
            } else {
                t
            }
        });
    match status {
        401 | 403 => format!("API Key 无效或没有权限（HTTP {}）：{}", status, detail),
        404 => format!("API 地址或模型不存在（HTTP 404）：{}", detail),
        429 => format!("请求过于频繁或额度不足（HTTP 429）：{}", detail),
        _ => format!("AI 接口返回错误（HTTP {}）：{}", status, detail),
    }
}

fn extract_content(v: &Value) -> Option<String> {
    let choice = v.pointer("/choices/0")?;
    if let Some(msg) = choice.get("message") {
        if let Some(content) = msg.get("content") {
            if let Some(s) = content.as_str() {
                if !s.trim().is_empty() {
                    return Some(s.to_string());
                }
            }
            if let Some(arr) = content.as_array() {
                let mut out = String::new();
                for it in arr {
                    if let Some(s) = it.get("text").and_then(|x| x.as_str()) {
                        out.push_str(s);
                    } else if let Some(s) = it.get("content").and_then(|x| x.as_str()) {
                        out.push_str(s);
                    }
                }
                if !out.trim().is_empty() {
                    return Some(out);
                }
            }
        }
        if let Some(s) = msg.as_str() {
            if !s.trim().is_empty() {
                return Some(s.to_string());
            }
        }
    }
    if let Some(s) = choice.get("text").and_then(|x| x.as_str()) {
        if !s.trim().is_empty() {
            return Some(s.to_string());
        }
    }
    if let Some(s) = v.get("output_text").and_then(|x| x.as_str()) {
        if !s.trim().is_empty() {
            return Some(s.to_string());
        }
    }
    None
}

/// 部分推理模型（deepseek-reasoner / qwen3 / 豆包思考模式等）在最终回答为空时只返回 reasoning_content。
fn extract_reasoning(v: &Value) -> Option<String> {
    let msg = v.pointer("/choices/0/message")?;
    for key in ["reasoning_content", "reasoning"] {
        if let Some(s) = msg.get(key).and_then(|x| x.as_str()) {
            if !s.trim().is_empty() {
                return Some(s.to_string());
            }
        }
    }
    None
}

fn response_error_message(v: &Value) -> Option<String> {
    let err = v.get("error")?;
    if let Some(s) = err.as_str() {
        if !s.trim().is_empty() {
            return Some(s.to_string());
        }
    }
    if let Some(s) = err.get("message").and_then(|x| x.as_str()) {
        if !s.trim().is_empty() {
            return Some(s.to_string());
        }
    }
    None
}

struct CompletionReply {
    content: Option<String>,
    reasoning: Option<String>,
    finish_reason: String,
}

fn empty_reply_error(reply: &CompletionReply) -> String {
    if reply.finish_reason == "length" {
        "AI 模型输出被截断（finish_reason=length），没有返回最终内容；推理 / 思考模型会先消耗大量 token，请换用非推理模型（如 gpt-4o-mini / deepseek-chat / qwen-plus）或调大输出上限".into()
    } else if reply.reasoning.is_some() {
        "AI 模型只返回了思考过程，没有最终回答；请换用非推理模型或关闭思考模式".into()
    } else if reply.finish_reason.is_empty() {
        "AI 接口没有返回内容（响应缺少 choices/message）".into()
    } else {
        format!("AI 接口没有返回内容（finish_reason={}）", reply.finish_reason)
    }
}

fn chat_completion_inner(
    cfg: &AiConfig,
    system: &str,
    user: &str,
    max_tokens: Option<u32>,
    token_field: &str,
    timeout_ms: u32,
    extra: Option<(&str, Value)>,
) -> Result<(u32, Vec<u8>), String> {
    let mut body = json!({
        "model": cfg.model.trim(),
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ],
        "stream": false
    });
    if let Some(n) = max_tokens {
        body[token_field] = json!(n);
    }
    if let Some((key, value)) = extra {
        if let Some(obj) = body.as_object_mut() {
            obj.insert(key.to_string(), value);
        }
    }
    let bytes = serde_json::to_vec(&body).map_err(|e| format!("构造请求失败：{}", e))?;
    let key = cfg.api_key.trim();
    if key.contains(['\r', '\n']) {
        return Err("API Key 格式无效".into());
    }
    let auth = format!("Bearer {}", key);
    let url = chat_url(&cfg.base_url);
    native::http_post_json(
        &url,
        &[
            ("Authorization", auth.as_str()),
            ("Content-Type", "application/json"),
            ("Accept", "application/json"),
        ],
        &bytes,
        2 * 1024 * 1024,
        timeout_ms,
    )
}

fn request_completion(
    cfg: &AiConfig,
    system: &str,
    user: &str,
    max_tokens: Option<u32>,
    timeout_ms: u32,
    extra: Option<(&str, Value)>,
) -> Result<CompletionReply, String> {
    if !cfg.is_configured() {
        return Err(cfg.missing_hint());
    }
    let mut res = chat_completion_inner(
        cfg,
        system,
        user,
        max_tokens,
        "max_tokens",
        timeout_ms,
        extra.clone(),
    )?;
    // 新一代推理模型 / OpenAI 新模型不再接受 max_tokens，改用 max_completion_tokens 重试一次
    if matches!(res.0, 400 | 422) && max_tokens.is_some() {
        if let Ok(r2) = chat_completion_inner(
            cfg,
            system,
            user,
            max_tokens,
            "max_completion_tokens",
            timeout_ms,
            extra.clone(),
        ) {
            res = r2;
        }
    } else if matches!(res.0, 400 | 422) && max_tokens.is_none() {
        // 少数服务商要求显式提供输出上限，未传时报 max_tokens 相关错误：补一个保守值重试
        let body = String::from_utf8_lossy(&res.1).to_lowercase();
        if body.contains("max_tokens") || body.contains("max_completion_tokens") {
            if let Ok(r2) = chat_completion_inner(
                cfg,
                system,
                user,
                Some(512),
                "max_tokens",
                timeout_ms,
                extra.clone(),
            ) {
                res = r2;
            }
        }
    }
    let (status, bytes) = res;
    if !(200..300).contains(&status) {
        return Err(parse_api_error(status, &bytes));
    }
    let text = String::from_utf8_lossy(&bytes);
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    let v: Value = serde_json::from_str(trimmed)
        .map_err(|_| "AI 接口返回的不是有效 JSON".to_string())?;
    // 部分中转 / 网关在 HTTP 200 里返回 {"error": {...}}，直接展示真实原因
    if let Some(err) = response_error_message(&v) {
        return Err(format!("AI 接口返回错误：{}", err));
    }
    let choice = v
        .pointer("/choices/0")
        .ok_or_else(|| "AI 接口没有返回内容（响应缺少 choices/message）".to_string())?;
    let finish_reason = choice
        .get("finish_reason")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let content = extract_content(&v)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let reasoning = extract_reasoning(&v)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Ok(CompletionReply {
        content,
        reasoning,
        finish_reason,
    })
}

/// 「AI 识别并配置」专用：推理 / 思考模型可能先把 4096 token 花在思考过程上导致最终 JSON 为空，
/// 此时自动把输出上限提升到 8192、16384 重试；若思考过程里已有可解析 JSON 则直接采用；
/// 若输出上限被服务商拒绝或模型只输出思考过程，再尝试关闭常见思考模式（enable_thinking=false /
/// thinking={type:disabled}）。
fn chat_completion_for_recognition(
    cfg: &AiConfig,
    system: &str,
    user: &str,
) -> Result<String, String> {
    if !cfg.is_configured() {
        return Err(cfg.missing_hint());
    }
    let budgets = [4096u32, 8192u32, 16384u32];
    let mut last_empty_err: Option<String> = None;
    for (i, &budget) in budgets.iter().enumerate() {
        match request_completion(cfg, system, user, Some(budget), 60_000, None) {
            Ok(reply) => {
                if let Some(content) = reply.content {
                    return Ok(content);
                }
                // 少数中转会把完整 JSON 放在 reasoning / reasoning_content 中
                if let Some(reasoning) = &reply.reasoning {
                    if parse_ai_json(reasoning).is_ok() {
                        return Ok(reasoning.clone());
                    }
                }
                last_empty_err = Some(empty_reply_error(&reply));
                if reply.finish_reason == "length" && i + 1 < budgets.len() {
                    continue;
                }
                break;
            }
            Err(e) => {
                // 提升后的输出上限被服务商拒绝：保留「截断 / 只返回思考」诊断，继续尝试关闭思考模式
                if last_empty_err.is_some() {
                    break;
                }
                return Err(e);
            }
        }
    }
    // 常见思考模式关闭参数：阿里云百炼 / vLLM / SiliconFlow 的 enable_thinking，
    // 火山方舟 / 智谱等常见的 thinking.type = disabled
    for extra in [
        ("enable_thinking", json!(false)),
        ("thinking", json!({"type": "disabled"})),
    ] {
        if let Ok(reply) = request_completion(
            cfg,
            system,
            user,
            Some(4096),
            60_000,
            Some(extra),
        ) {
            if let Some(content) = reply.content {
                return Ok(content);
            }
            if let Some(reasoning) = &reply.reasoning {
                if parse_ai_json(reasoning).is_ok() {
                    return Ok(reasoning.clone());
                }
            }
        }
    }
    Err(last_empty_err.unwrap_or_else(|| "AI 接口没有返回内容".into()))
}

/// 设置页「测试」按钮：发一条极短的请求验证地址 / 模型 / Key。
/// 不设 max_tokens：推理模型（deepseek-reasoner / qwen3 / 豆包思考模式等）会先输出思考过程，
/// 之前固定 16 token 时思考没结束就把额度耗尽，导致最终 content 为空而误报「没有返回内容」。
/// 测试连接只关心接口 / 模型 / Key 是否有效：只要 HTTP 2xx 且返回了合法 choices，
/// 即使模型把输出额度用在思考上导致 content 为空 / finish_reason=length，也判连接成功。
pub fn test_connection(cfg: &AiConfig) -> Result<String, String> {
    let reply = request_completion(
        cfg,
        "You are a connectivity test. Reply with OK only.",
        "Reply OK",
        None,
        30_000,
        None,
    )?;
    let text = reply.content.clone().or_else(|| reply.reasoning.clone());
    if let Some(reply_text) = text {
        let t: String = reply_text.trim().chars().take(40).collect();
        return Ok(if t.is_empty() {
            "连接成功".into()
        } else {
            format!("连接成功：{}", t)
        });
    }
    if reply.finish_reason == "length" {
        Ok("连接成功（模型已响应，但测试输出被截断）".into())
    } else {
        Ok("连接成功（模型已响应，未返回文本）".into())
    }
}

// ============================================================ 游戏文件夹检查 ============================================================

#[derive(Clone, Debug, Default)]
pub struct FolderInfo {
    pub dir: String,
    pub folder_name: String,
    pub derived_name: String,
    pub steam_appid: String,
    pub steam_title: String,
    pub summary: String,
    pub queries: Vec<String>,
    /// 仅根据所选游戏目录内部结构识别出的存档文件夹（绝对路径，含文件的最深目录优先）
    pub detected_saves: Vec<String>,
}

fn read_dir_sorted(dir: &Path, want_dir: Option<bool>) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for ent in rd.flatten() {
        let Ok(ft) = ent.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let is_dir = ft.is_dir();
        if let Some(w) = want_dir {
            if is_dir != w {
                continue;
            }
        }
        if let Some(name) = ent.file_name().to_str() {
            if !name.is_empty() {
                out.push((name.to_string(), is_dir));
            }
        }
    }
    out.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    out
}

fn acf_value(text: &str, key: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let needle = format!("\"{}\"", key.to_lowercase());
    let mut from = 0usize;
    while let Some(pos) = lower[from..].find(&needle) {
        let mut i = from + pos + needle.len();
        let bytes = text.as_bytes();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'"' {
            let start = i + 1;
            if let Some(end_rel) = text[start..].find('"') {
                return Some(text[start..start + end_rel].to_string());
            }
        }
        from = from + pos + needle.len();
    }
    None
}

/// 如果游戏目录位于 `...\steamapps\common\<文件夹>`，只在相邻的 steamapps 清单中按 installdir 找游戏名 / AppID，
/// 不扫描整机游戏库。
fn steam_manifest_for(dir: &Path, folder_name: &str) -> Option<(String, String)> {
    let common = dir;
    if !common
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("common"))
        .unwrap_or(false)
    {
        // dir 本身可能就是 .../steamapps/common/Game；向上找 steamapps/common 结构
    }
    let mut cur = Some(dir);
    let mut steamapps: Option<PathBuf> = None;
    for _ in 0..5 {
        let Some(p) = cur else { break };
        if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
            if name.eq_ignore_ascii_case("common") {
                if let Some(parent) = p.parent() {
                    if parent
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(|s| s.eq_ignore_ascii_case("steamapps"))
                        .unwrap_or(false)
                    {
                        steamapps = Some(parent.to_path_buf());
                        break;
                    }
                }
            }
        }
        cur = p.parent();
    }
    let steamapps = steamapps?;
    let entries = read_dir_sorted(&steamapps, Some(false));
    let mut scanned = 0usize;
    for (name, _) in entries {
        let lower = name.to_lowercase();
        if !lower.starts_with("appmanifest_") || !lower.ends_with(".acf") {
            continue;
        }
        scanned += 1;
        if scanned > 96 {
            break;
        }
        let p = steamapps.join(&name);
        let Ok(meta) = fs::metadata(&p) else { continue };
        if meta.len() > 512 * 1024 {
            continue;
        }
        let Ok(text) = fs::read_to_string(&p) else { continue };
        let Some(installdir) = acf_value(&text, "installdir") else {
            continue;
        };
        if installdir.trim().eq_ignore_ascii_case(folder_name.trim()) {
            let appid = acf_value(&text, "appid").unwrap_or_default();
            let title = acf_value(&text, "name").unwrap_or_default();
            if !appid.trim().is_empty() || !title.trim().is_empty() {
                return Some((sync::sanitize_appid(&appid), title.trim().to_string()));
            }
        }
    }
    None
}

fn clean_title_from_folder(name: &str) -> String {
    let s = name.replace(['_', '.'], " ");
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() {
        name.to_string()
    } else {
        s
    }
}

fn walk_exes(dir: &Path, depth: usize, rel: &str, out: &mut Vec<String>, budget: &mut usize) {
    if depth == 0 || *budget == 0 {
        return;
    }
    for (name, is_dir) in read_dir_sorted(dir, None) {
        if *budget == 0 {
            break;
        }
        let child_rel = if rel.is_empty() {
            name.clone()
        } else {
            format!("{}\\{}", rel, name)
        };
        if is_dir {
            if depth > 1 && !name.starts_with('.') {
                *budget -= 1;
                walk_exes(&dir.join(&name), depth - 1, &child_rel, out, budget);
            }
        } else if name.to_lowercase().ends_with(".exe") && out.len() < 10 {
            out.push(child_rel);
        }
    }
}

fn collect_save_like(dir: &Path, depth: usize, rel: &str, out: &mut Vec<String>, budget: &mut usize) {
    if depth == 0 || *budget == 0 || out.len() >= 16 {
        return;
    }
    let save_words = ["save", "saves", "saved", "savedata", "savegames", "savegame", "profile", "userdata"];
    for (name, _is_dir) in read_dir_sorted(dir, Some(true)) {
        if out.len() >= 16 || *budget == 0 {
            break;
        }
        let lower = name.to_lowercase();
        let matched = save_words.iter().any(|w| lower == *w || lower.starts_with(w));
        let child_rel = if rel.is_empty() {
            name.clone()
        } else {
            format!("{}\\{}", rel, name)
        };
        if matched {
            let count = read_dir_sorted(&dir.join(&name), None).len();
            out.push(format!("{}\\ ({} 项)", child_rel, count));
        }
        if depth > 1 {
            *budget -= 1;
            collect_save_like(&dir.join(&name), depth - 1, &child_rel, out, budget);
        }
    }
}

fn looks_opaque_folder_name(name: &str) -> bool {
    let t = name.trim();
    if t.is_empty() {
        return true;
    }
    if t.chars().any(|c| !c.is_ascii()) || t.contains(' ') {
        return false;
    }
    // 纯字母数字且带数字的短目录名（例如解压包的 HPKZ8 / a8f3k2），按它联网搜索只会搜到无关内容
    t.len() <= 10
        && t.chars().any(|c| c.is_ascii_digit())
        && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn generic_version_title(v: &str) -> bool {
    let l = v.to_lowercase();
    if v.trim().chars().count() < 2 || v.to_lowercase().ends_with(".exe") {
        return true;
    }
    const BAD: [&str; 18] = [
        "unity",
        "unreal engine",
        "electron",
        "microsoft",
        "windows",
        "crash",
        "reporter",
        "helper",
        "launcher",
        "redistributable",
        "directx",
        "steam",
        "easy anti-cheat",
        "battleye",
        "setup",
        "installer",
        "uninstall",
        "game",
    ];
    BAD.iter().any(|b| l == *b || l.starts_with(&format!("{} ", b)) || l.starts_with(&format!("{}-", b)))
}

fn find_nested_steam_appid(root: &Path) -> Option<String> {
    fn walk(dir: &Path, depth: usize, budget: &mut usize) -> Option<String> {
        if depth == 0 || *budget == 0 {
            return None;
        }
        for (name, is_dir) in read_dir_sorted(dir, None) {
            if *budget == 0 {
                break;
            }
            if is_dir && depth > 1 {
                let l = name.to_lowercase();
                if matches!(l.as_str(), "engine" | "content" | "paks" | "windows" | "system32" | ".git" | "node_modules") {
                    continue;
                }
                *budget -= 1;
                if let Some(found) = walk(&dir.join(&name), depth - 1, budget) {
                    return Some(found);
                }
            } else if !is_dir && name.eq_ignore_ascii_case("steam_appid.txt") {
                let p = dir.join(&name);
                if let Ok(meta) = fs::metadata(&p) {
                    if meta.len() <= 64 * 1024 {
                        if let Ok(t) = fs::read_to_string(&p) {
                            let d: String = t.trim().chars().filter(|c| c.is_ascii_digit()).take(12).collect();
                            let orig_len = t.trim().chars().filter(|c| c.is_ascii_digit()).count();
                            if d.len() == orig_len && d.len() >= 3 && d.len() <= 10 {
                                return Some(sync::sanitize_appid(&d));
                            }
                        }
                    }
                }
            }
        }
        None
    }
    let mut budget = 240usize;
    walk(root, 4, &mut budget)
}

fn collect_embedded_save_dirs(root: &Path) -> Vec<String> {
    fn save_word(name: &str) -> bool {
        let l = name.to_lowercase();
        matches!(
            l.as_str(),
            "save" | "saves" | "savegame" | "savegames" | "savegame_data" | "savedata" | "save_data"
                | "saved data" | "savefiles" | "save_files" | "save file" | "save files"
        )
    }
    fn collect_leaves(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, usize, usize)>, budget: &mut usize) {
        if *budget == 0 || out.len() >= 8 {
            return;
        }
        *budget = budget.saturating_sub(1);
        let entries = read_dir_sorted(dir, None);
        let files = entries.iter().filter(|(_, is_dir)| !*is_dir).count();
        if files > 0 {
            out.push((dir.to_path_buf(), files, depth));
        }
        if depth >= 3 {
            return;
        }
        for (name, is_dir) in entries {
            if is_dir && !name.starts_with('.') && out.len() < 8 {
                collect_leaves(&dir.join(&name), depth + 1, out, budget);
            }
        }
    }
    fn walk(
        dir: &Path,
        depth: usize,
        budget: &mut usize,
        out: &mut Vec<(PathBuf, usize, usize)>,
    ) {
        if depth == 0 || *budget == 0 {
            return;
        }
        for (name, is_dir) in read_dir_sorted(dir, Some(true)) {
            if *budget == 0 {
                break;
            }
            let l = name.to_lowercase();
            if matches!(
                l.as_str(),
                "engine" | "content" | "paks" | "binaries" | "cache" | "shader" | "shaders"
                    | "node_modules" | ".git" | "system32" | "windows"
            ) {
                continue;
            }
            *budget -= 1;
            let child = dir.join(&name);
            if save_word(&name) {
                collect_leaves(&child, 0, out, budget);
            } else if depth > 1 {
                walk(&child, depth - 1, budget, out);
            }
        }
    }
    let mut budget = 320usize;
    let mut raw: Vec<(PathBuf, usize, usize)> = Vec::new();
    walk(root, 5, &mut budget, &mut raw);
    raw.sort_by(|a, b| a.2.cmp(&b.2).then(b.1.cmp(&a.1)).then(a.0.cmp(&b.0)));
    let mut out: Vec<String> = Vec::new();
    let mut chosen: Vec<PathBuf> = Vec::new();
    for (p, _files, _depth) in raw {
        let norm = sync::normalize_win_path(&p.to_string_lossy());
        // 已选了父目录就不再选它的子目录（例如 SteamID 下的 1RealTime 备份目录）
        if chosen.iter().any(|c| {
            let cs = sync::normalize_win_path(&c.to_string_lossy()).to_lowercase();
            let nl = norm.to_lowercase();
            nl.starts_with(&format!("{}\\", cs))
        }) {
            continue;
        }
        if out.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
            continue;
        }
        chosen.push(p);
        out.push(norm);
        if out.len() >= 4 {
            break;
        }
    }
    out
}

/// 用 Steam AppID 查商店官方名称（网络失败时返回 None，不阻断识别）。
fn steam_store_title(appid: &str) -> Option<String> {
    if appid.is_empty() || !appid.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let url = format!(
        "https://store.steampowered.com/api/appdetails?appids={}&l=schinese",
        appid
    );
    let headers = [("Accept", "application/json")];
    let (status, bytes) = native::http_get_text_with_headers(&url, &headers, 512 * 1024, 6500).ok()?;
    if status != 200 {
        return None;
    }
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let name = v
        .get(appid)?
        .get("data")?
        .get("name")?
        .as_str()?
        .trim()
        .to_string();
    if name.is_empty() || name.len() > 100 {
        None
    } else {
        Some(name)
    }
}

/// 读取游戏安装文件夹的轻量摘要（只读文件名与清单，不读取个人文档内容）。
pub fn inspect_game_folder(dir: &str) -> Result<FolderInfo, String> {
    let norm = sync::normalize_win_path(dir);
    let p = Path::new(&norm);
    let meta = fs::metadata(p).map_err(|_| "游戏文件夹不存在".to_string())?;
    if !meta.is_dir() {
        return Err("请选择游戏安装文件夹".into());
    }
    let folder_name = p
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    if folder_name.is_empty() {
        return Err("不能选择磁盘根目录".into());
    }
    if folder_name.eq_ignore_ascii_case("common")
        || folder_name.eq_ignore_ascii_case("steamapps")
        || folder_name.eq_ignore_ascii_case("windows")
        || folder_name.eq_ignore_ascii_case("system32")
    {
        return Err("请选择具体游戏的安装文件夹（不要选 common / steamapps 等上一级目录）".into());
    }
    let norm_l = norm.to_lowercase();
    for (_, root) in native::known_save_roots() {
        if sync::normalize_win_path(&root).to_lowercase().eq_ignore_ascii_case(&norm_l) {
            return Err("请选择游戏安装文件夹，不要选择系统用户目录".into());
        }
    }
    let (mut appid, mut title) = steam_manifest_for(p, &folder_name).unwrap_or_default();
    if appid.is_empty() {
        if let Ok(t) = fs::read_to_string(p.join("steam_appid.txt")) {
            let d: String = t.trim().chars().filter(|c| c.is_ascii_digit()).take(16).collect();
            if !d.is_empty() && d.len() <= 10 {
                appid = d;
            }
        }
    }
    if appid.is_empty() {
        if let Some(found) = find_nested_steam_appid(p) {
            appid = found;
        }
    }
    if title.is_empty() && !appid.is_empty() {
        if let Some(store_title) = steam_store_title(&appid) {
            title = store_title;
        }
    }
    let top_dirs: Vec<String> = read_dir_sorted(p, Some(true))
        .into_iter()
        .take(18)
        .map(|(n, _)| n)
        .collect();
    let top_files: Vec<String> = read_dir_sorted(p, Some(false))
        .into_iter()
        .take(20)
        .map(|(n, _)| n)
        .collect();
    let mut exes = Vec::new();
    let mut budget = 80usize;
    walk_exes(p, 3, "", &mut exes, &mut budget);
    let mut save_like = Vec::new();
    let mut sbudget = 60usize;
    collect_save_like(p, 3, "", &mut save_like, &mut sbudget);
    // 读取 exe 的版本资源：很多掌机游戏 / 绿色版文件夹被改成了随机名（如 HPKZ8），
    // 真正靠谱的游戏名在产品名 / 文件描述里。
    let mut meta_title = String::new();
    let mut meta_lines: Vec<String> = Vec::new();
    for rel in exes.iter().take(6) {
        let full = p.join(rel.replace('\\', std::path::MAIN_SEPARATOR_STR));
        let fields = native::file_version_fields(&full.to_string_lossy());
        if fields.is_empty() {
            continue;
        }
        let mut parts = Vec::new();
        for (k, v) in &fields {
            let label = match k.as_str() {
                "ProductName" => "产品名",
                "FileDescription" => "文件描述",
                "OriginalFilename" => "原始文件名",
                "InternalName" => "内部名",
                "CompanyName" => "公司",
                other => other,
            };
            parts.push(format!("{}: {}", label, v));
        }
        meta_lines.push(format!("{} — {}", rel, parts.join(" | ")));
        if meta_title.is_empty() {
            for want in ["ProductName", "FileDescription"] {
                if let Some((_, v)) = fields.iter().find(|(k, _)| k == want) {
                    if !generic_version_title(v) {
                        meta_title = v.clone();
                        break;
                    }
                }
            }
        }
    }
    let detected_saves = collect_embedded_save_dirs(p);
    let derived_name = if !title.is_empty() {
        title.clone()
    } else if !meta_title.is_empty() {
        meta_title.clone()
    } else {
        clean_title_from_folder(&folder_name)
    };
    let parent_name = p
        .parent()
        .and_then(|x| x.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("");

    let mut s = String::new();
    s.push_str(&format!("安装文件夹名: {}\n", folder_name));
    if !parent_name.is_empty() {
        s.push_str(&format!("上层文件夹: {}\n", parent_name));
    }
    if !title.is_empty() {
        s.push_str(&format!("Steam 清单名称: {}\n", title));
    }
    if !appid.is_empty() {
        s.push_str(&format!("Steam AppID: {}\n", appid));
    }
    if !top_dirs.is_empty() {
        s.push_str(&format!("顶层文件夹: {}\n", top_dirs.join(" | ")));
    }
    if !top_files.is_empty() {
        s.push_str(&format!("顶层文件: {}\n", top_files.join(" | ")));
    }
    if !exes.is_empty() {
        s.push_str(&format!("可执行文件: {}\n", exes.join(" | ")));
    }
    if !meta_lines.is_empty() {
        s.push_str(&format!("可执行文件版本信息: {}\n", meta_lines.join(" | ")));
    }
    if !save_like.is_empty() {
        s.push_str(&format!("目录内疑似存档文件夹: {}\n", save_like.join(" | ")));
    }
    if !detected_saves.is_empty() {
        let rels: Vec<String> = detected_saves
            .iter()
            .map(|abs| {
                let n = sync::normalize_win_path(abs);
                let base = sync::normalize_win_path(&norm);
                let rel = n
                    .strip_prefix(&base)
                    .map(|x| x.trim_start_matches('\\').to_string())
                    .unwrap_or_else(|| n.clone());
                let count = fs::read_dir(abs)
                    .map(|rd| rd.flatten().filter(|e| e.path().is_file()).count())
                    .unwrap_or(0);
                format!("{} ({} 个文件)", rel, count)
            })
            .collect();
        s.push_str(&format!(
            "目录内检测到的存档文件夹（本机真实存在，优先级最高）: {}\n",
            rels.join(" | ")
        ));
    }

    let mut queries = Vec::new();
    let qtitle = if !title.is_empty() {
        title.clone()
    } else {
        derived_name.clone()
    };
    if !qtitle.trim().is_empty() && !looks_opaque_folder_name(&qtitle) {
        queries.push(format!("\"{}\" save file location PC", qtitle));
        queries.push(format!("\"{}\" 存档位置", qtitle));
    }
    Ok(FolderInfo {
        dir: norm,
        folder_name,
        derived_name,
        steam_appid: appid,
        steam_title: title,
        summary: s,
        queries,
        detected_saves,
    })
}

// ============================================================ 联网搜索 ============================================================

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        let c = *b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
            out.push(c);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn decode_entities(s: &str) -> String {
    let mut t = s
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    // 数字实体（十进制 / 十六进制）
    let mut out = String::with_capacity(t.len());
    let chars: Vec<char> = t.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '&' && i + 2 < chars.len() && chars[i + 1] == '#' {
            let mut j = i + 2;
            let hex = j < chars.len() && (chars[j] == 'x' || chars[j] == 'X');
            if hex {
                j += 1;
            }
            let start = j;
            while j < chars.len() && j - start < 8 && chars[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j > start && j < chars.len() && chars[j] == ';' {
                let digits: String = chars[start..j].iter().collect();
                if let Ok(code) = u32::from_str_radix(&digits, if hex { 16 } else { 10 }) {
                    if let Some(c) = char::from_u32(code) {
                        out.push(c);
                        i = j + 1;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    t = out.replace("&amp;", "&");
    t
}

fn strip_html_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut last_space = true;
    for c in s.chars() {
        if c == '<' {
            in_tag = true;
            continue;
        }
        if c == '>' {
            in_tag = false;
            if !last_space {
                out.push(' ');
                last_space = true;
            }
            continue;
        }
        if !in_tag {
            if c.is_whitespace() {
                if !last_space {
                    out.push(' ');
                    last_space = true;
                }
            } else {
                out.push(c);
                last_space = false;
            }
        }
    }
    decode_entities(out.trim())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn rss_tag(block: &str, tag: &str) -> String {
    let open = format!("<{}", tag);
    let close = format!("</{}>", tag);
    let Some(start) = block.to_ascii_lowercase().find(&open) else {
        return String::new();
    };
    let Some(gt) = block[start..].find('>') else {
        return String::new();
    };
    let body_start = start + gt + 1;
    let Some(end_rel) = block[body_start..].to_ascii_lowercase().find(&close) else {
        return String::new();
    };
    let raw = &block[body_start..body_start + end_rel];
    let raw = raw.trim();
    let raw = raw
        .strip_prefix("<![CDATA[")
        .and_then(|x| x.strip_suffix("]]>"))
        .unwrap_or(raw);
    decode_entities(&strip_html_tags(raw))
}

fn parse_bing_rss(body: &str) -> Vec<SearchHit> {
    let mut out = Vec::new();
    let lower = body.to_ascii_lowercase();
    let mut from = 0usize;
    while out.len() < 8 {
        let Some(p) = lower[from..].find("<item") else { break };
        let start = from + p;
        let Some(e) = lower[start..].find("</item>") else { break };
        let block = &body[start..start + e + 7];
        let title = rss_tag(block, "title");
        let url = rss_tag(block, "link");
        let snippet = rss_tag(block, "description");
        if !url.is_empty() && url.starts_with("http") {
            out.push(SearchHit {
                title: if title.is_empty() { url.clone() } else { title },
                url,
                snippet: snippet.chars().take(500).collect(),
            });
        }
        from = start + e + 7;
    }
    out
}

fn ddg_redirect_url(href: &str) -> String {
    let h = href.trim();
    if let Some(rest) = h.split_once("uddg=").map(|(_, r)| r) {
        let enc = rest.split('&').next().unwrap_or(rest);
        return url_decode(enc);
    }
    if h.starts_with("//") {
        format!("https:{}", h)
    } else {
        h.to_string()
    }
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h = (bytes[i + 1] as char).to_digit(16);
            let l = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (h, l) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_ddg_html(body: &str) -> Vec<SearchHit> {
    let mut out = Vec::new();
    let lower = body.to_ascii_lowercase();
    let mut pos = 0usize;
    while out.len() < 8 {
        let Some(rel) = lower[pos..].find("result__a") else { break };
        let a_open = pos + rel;
        let Some(href_pos) = body[a_open..].find("href=\"") else {
            pos = a_open + 8;
            continue;
        };
        let hs = a_open + href_pos + 6;
        let Some(he) = body[hs..].find('"') else { break };
        let href = &body[hs..hs + he];
        let Some(gt) = body[hs + he..].find('>') else { break };
        let ts = hs + he + gt + 1;
        let Some(te) = body[ts..].find("</a>") else { break };
        let title = strip_html_tags(&body[ts..ts + te]);
        let url = ddg_redirect_url(href);
        let mut snippet = String::new();
        if let Some(srel) = lower[ts + te..].find("result__snippet") {
            let sp = ts + te + srel;
            if let Some(sgt) = body[sp..].find('>') {
                let ss = sp + sgt + 1;
                if let Some(se) = body[ss..].find("</a>").or_else(|| body[ss..].find("</td>")) {
                    snippet = strip_html_tags(&body[ss..ss + se]);
                }
            }
        }
        if url.starts_with("http") && !title.is_empty() {
            out.push(SearchHit {
                title,
                url,
                snippet: snippet.chars().take(400).collect(),
            });
        }
        pos = ts + te + 4;
    }
    out
}

/// 联网搜索（Bing RSS 优先，DuckDuckGo HTML 兜底）。失败返回空列表，不阻断 AI 流程。
pub fn web_search(query: &str) -> Vec<SearchHit> {
    let headers = [
        (
            "Accept",
            "application/rss+xml, application/xml, text/xml, text/html;q=0.8",
        ),
        ("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8"),
    ];
    let bing = format!(
        "https://www.bing.com/search?format=rss&q={}&setlang=zh-Hans&cc=CN",
        url_encode(query)
    );
    if let Ok((200, bytes)) = native::http_get_text_with_headers(&bing, &headers, 900 * 1024, 8500) {
        let text = String::from_utf8_lossy(&bytes);
        let hits = parse_bing_rss(&text);
        if !hits.is_empty() {
            return hits;
        }
    }
    let ddg = format!("https://html.duckduckgo.com/html/?q={}", url_encode(query));
    if let Ok((200, bytes)) = native::http_get_text_with_headers(&ddg, &headers, 900 * 1024, 8500) {
        let text = String::from_utf8_lossy(&bytes);
        return parse_ddg_html(&text);
    }
    Vec::new()
}

fn fetch_page_excerpt(url: &str) -> Option<String> {
    let headers = [
        (
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        ),
        ("Accept-Language", "en-US,en;q=0.9,zh-CN;q=0.8"),
    ];
    let (status, bytes) = native::http_get_text_with_headers(url, &headers, 700 * 1024, 8000).ok()?;
    if status != 200 {
        return None;
    }
    let html = String::from_utf8_lossy(&bytes);
    let lower = html.to_ascii_lowercase();
    // 去掉 script / style 内容避免噪声
    let mut cleaned = String::with_capacity(html.len() / 2);
    let mut i = 0usize;
    while i < html.len() {
        let rest_lower = &lower[i..];
        if rest_lower.starts_with("<script") || rest_lower.starts_with("<style") {
            let tag = if rest_lower.starts_with("<script") { "</script>" } else { "</style>" };
            if let Some(end) = rest_lower.find(tag) {
                i += end + tag.len();
                continue;
            } else {
                break;
            }
        }
        let next_tag = rest_lower.find('<').unwrap_or(rest_lower.len());
        if next_tag > 0 {
            cleaned.push_str(&html[i..i + next_tag]);
            i += next_tag;
        } else {
            // 跳过当前标签
            if let Some(end) = rest_lower.find('>') {
                cleaned.push(' ');
                i += end + 1;
            } else {
                break;
            }
        }
    }
    let text = strip_html_tags(&cleaned);
    if text.is_empty() {
        return None;
    }
    let lower_t = text.to_ascii_lowercase();
    let keys = [
        "save game data location",
        "save game location",
        "save game data",
        "save location",
        "存档位置",
    ];
    let mut anchor: Option<usize> = None;
    'outer: for k in keys {
        let mut last: Option<usize> = None;
        for (pos, _) in lower_t.match_indices(k) {
            last = Some(pos);
            let window: String = lower_t[pos.min(lower_t.len())..]
                .chars()
                .take(700)
                .collect();
            if window.contains("%appdata%")
                || window.contains("appdata")
                || window.contains("documents")
                || window.contains("saved games")
                || window.contains(":\\")
                || window.contains(".sav")
            {
                anchor = Some(pos);
                break 'outer;
            }
        }
        // 目录中的锚点（后面没有路径特征）不优先；保留最后出现的位置兜底
        if anchor.is_none() {
            if let Some(p) = last {
                anchor = Some(p);
            }
        }
    }
    let chars: Vec<char> = text.chars().collect();
    let (start_char, take) = if let Some(byte_pos) = anchor {
        let safe_pos = if text.is_char_boundary(byte_pos) { byte_pos } else { 0 };
        let prefix_chars = text[..safe_pos].chars().count();
        (prefix_chars.saturating_sub(200), 2600usize)
    } else {
        (0usize, 1400usize)
    };
    let excerpt: String = chars.into_iter().skip(start_char).take(take).collect();
    Some(excerpt)
}

fn build_search_context(info: &FolderInfo) -> (String, Vec<String>, bool) {
    search_from_queries(&info.queries)
}

fn save_guide_page_score(url: &str, snippet: &str) -> i32 {
    let u = url.to_lowercase();
    let s = snippet.to_lowercase();
    let mut score = 0;
    for needle in [
        "pcgamingwiki.com",
        "steamcommunity.com",
        "gamepressure.com",
        "gamesradar.com",
        "gamefaqs.gamespot.com",
        "thegamer.com",
        "gameskinny.com",
        "savegame.pro",
        "powerpyx.com",
        "segmentnext.com",
        "gamerpillar.com",
        "game8.co",
        "gamewith.net",
        "altarofgaming.com",
        "wotpack.ru",
        "pushsquare.com",
        "trueachievements.com",
        "gamespot.com",
        "ign.com",
        "pcgamer.com",
        "3dmgame.com",
        "ali213.net",
        "gamersky.com",
        "bilibili.com",
        "zhihu.com",
        "baike.baidu.com",
        "reddit.com",
        "nexusmods.com",
    ] {
        if u.contains(needle) {
            score += 3;
            break;
        }
    }
    if s.contains("appdata")
        || s.contains("%userprofile%")
        || s.contains("saved games")
        || s.contains("save location")
        || s.contains("save file")
        || s.contains("存档位置")
        || s.contains("存档路径")
        || s.contains(".sav")
    {
        score += 2;
    }
    if u.ends_with(".pdf") || u.contains("youtube.com") || u.contains("youtu.be") {
        score -= 4;
    }
    score
}

fn search_from_queries(queries: &[String]) -> (String, Vec<String>, bool) {
    let mut seen_urls: HashSet<String> = HashSet::new();
    let mut hits: Vec<SearchHit> = Vec::new();
    // 每个关键词取前几条，中英文查询都用上（不再只依赖第一条查询）
    for q in queries.iter().take(2) {
        let mut got = 0usize;
        for h in web_search(q) {
            if seen_urls.insert(h.url.to_lowercase()) {
                hits.push(h);
                got += 1;
            }
            if got >= 4 || hits.len() >= 8 {
                break;
            }
        }
        if hits.len() >= 8 {
            break;
        }
    }
    let mut ctx = String::new();
    let mut sources = Vec::new();
    for (i, h) in hits.iter().enumerate() {
        sources.push(h.url.clone());
        ctx.push_str(&format!(
            "[{}] {} | {}\n{}\n\n",
            i + 1,
            h.title,
            h.url,
            h.snippet
        ));
    }
    // 按「存档攻略站 + 摘要里带存档路径线索」排序，抓取前 3 个页面的存档段落（不再只看固定 4 个站）
    let mut order: Vec<(i32, usize)> = hits
        .iter()
        .enumerate()
        .map(|(i, h)| (save_guide_page_score(&h.url, &h.snippet), i))
        .filter(|(sc, _)| *sc > 0)
        .collect();
    order.sort_by(|a, b| b.0.cmp(&a.0));
    let mut fetched = 0usize;
    for (_, i) in order {
        if fetched >= 3 {
            break;
        }
        let h = &hits[i];
        if let Some(ex) = fetch_page_excerpt(&h.url) {
            ctx.push_str(&format!("页面摘录（{}）：\n{}\n\n", h.url, ex));
            fetched += 1;
        }
    }
    let used = !hits.is_empty();
    (ctx, sources, used)
}

// ============================================================ 模板路径解析 ============================================================

fn known_root(tag: &str) -> String {
    let up = tag.trim().to_ascii_uppercase();
    let alias = match up.as_str() {
        "PROGRAMDATA" => "PROGRAMDATA",
        "PUBLIC" => "PUBLIC",
        "SYSTEMROOT" | "WINDIR" => "WINDIR",
        "HOME" | "USERPROFILE" => "USERPROFILE",
        "DOCUMENTS" => "DOCUMENTS",
        "SAVEDGAMES" => "SAVEDGAMES",
        "APPDATA" | "WINAPPDATA" => "APPDATA",
        "LOCALAPPDATA" | "WINLOCALAPPDATA" => "LOCALAPPDATA",
        "DESKTOP" => "DESKTOP",
        _ => return String::new(),
    };
    native::known_save_roots()
        .into_iter()
        .find(|(t, _)| t.eq_ignore_ascii_case(alias))
        .map(|(_, p)| sync::normalize_win_path(&p))
        .or_else(|| std::env::var(alias).ok().map(|p| sync::normalize_win_path(&p)))
        .unwrap_or_default()
}

fn replace_ci(s: &mut String, from: &str, to: &str) {
    if from.is_empty() || !s.to_ascii_lowercase().contains(&from.to_ascii_lowercase()) {
        return;
    }
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    let fl = from.to_ascii_lowercase();
    let fl_bytes = fl.len();
    while i < s.len() {
        if i + fl_bytes <= s.len() && lower[i..i + fl_bytes] == fl {
            out.push_str(to);
            i += fl_bytes;
        } else if let Some(c) = s[i..].chars().next() {
            out.push(c);
            i += c.len_utf8();
        } else {
            break;
        }
    }
    *s = out;
}

fn infer_steam_root(game_dir: &str) -> String {
    let norm = sync::normalize_win_path(game_dir);
    let lower = norm.to_ascii_lowercase();
    if let Some(pos) = lower.find("\\steamapps\\common\\") {
        return norm[..pos].to_string();
    }
    if let Some(pos) = lower.rfind("\\steamapps\\") {
        return norm[..pos].to_string();
    }
    String::new()
}

fn clean_template(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    // 去掉 Markdown 反引号 / 引号 / 结尾说明
    while s.starts_with(['`', '"', '\'', '“', '「']) {
        s.remove(0);
    }
    while s.ends_with(['`', '"', '\'', '”', '」', '。', '.', ';', '；', ',', '，']) {
        s.pop();
    }
    s.trim().to_string()
}

/// 文档示例常见 `C:\Users\<用户名>\AppData\Roaming\...`：改写为本机已知目录，
/// 既避免用户名不同导致本机解析失败，也保证局域网其它电脑能映射到自己的目录。
fn rewrite_user_profile_paths(input: &str) -> String {
    let prefix = "c:\\users\\";
    let rest = if input.len() >= prefix.len()
        && input.is_char_boundary(prefix.len())
        && input[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        &input[prefix.len()..]
    } else {
        return input.to_string();
    };
    let Some(pos) = rest.find(['\\', '/']) else {
        return input.to_string();
    };
    let after = &rest[pos + 1..];
    let al = after.to_lowercase();
    let rules: [(&str, &str); 7] = [
        ("appdata\\roaming", "APPDATA"),
        ("appdata\\local\\", "LOCALAPPDATA"),
        ("appdata\\local", "LOCALAPPDATA"),
        ("appdata\\locallow", "LOCALAPPDATA"),
        ("documents", "DOCUMENTS"),
        ("saved games", "SAVEDGAMES"),
        ("desktop", "DESKTOP"),
    ];
    for (prefix, tag) in rules {
        if al == prefix || al.starts_with(&format!("{}\\", prefix)) {
            let root = known_root(tag);
            if root.is_empty() {
                break;
            }
            let tail = after[prefix.len()..].trim_start_matches(['\\', '/']);
            return if tail.is_empty() {
                root
            } else {
                format!("{}\\{}", root, tail.replace('/', "\\"))
            };
        }
    }
    // 其它用户目录路径：映射到当前用户的同名相对位置
    let root = known_root("USERPROFILE");
    if root.is_empty() {
        input.to_string()
    } else {
        format!("{}\\{}", root, after.replace('/', "\\"))
    }
}

fn expand_placeholders(raw: &str, game_dir: &str) -> String {
    let mut s = clean_template(raw).replace('/', "\\");
    if let Some(rest) = s.strip_prefix("~\\") {
        s = format!("{}\\\\{}", known_root("USERPROFILE"), rest);
    } else if s == "~" {
        s = known_root("USERPROFILE");
    }
    // 先处理复合用户目录模板（文档 / 保存的游戏 / 桌面可能被 OneDrive 重定向）
    for (pat, tag) in [
        ("%USERPROFILE%\\DOCUMENTS", "DOCUMENTS"),
        ("%USERPROFILE%\\SAVED GAMES", "SAVEDGAMES"),
        ("%USERPROFILE%\\DESKTOP", "DESKTOP"),
        ("%USERPROFILE%\\APPDATA", "APPDATA"),
        ("%USERPROFILE%\\LOCALAPPDATA", "LOCALAPPDATA"),
    ] {
        let root = known_root(tag);
        if !root.is_empty() {
            replace_ci(&mut s, pat, &root);
        }
    }
    // 把 `C:\Users\用户名\AppData...` 改写成标准占位符形式再展开
    s = rewrite_user_profile_paths(&s);
    // 某些模型会写 `%USERPROFILE%\AppData\Roaming` / `AppData\Local`
    {
        let tmp = s.clone();
        let low = tmp.to_ascii_lowercase();
        let roaming = known_root("APPDATA");
        let local = known_root("LOCALAPPDATA");
        if let Some(pos) = low.find("appdata\\roaming") {
            let tail = tmp[pos + "appdata\\roaming".len()..].trim_start_matches(['\\', '/']);
            s = if tail.is_empty() {
                roaming
            } else {
                format!("{}\\{}", roaming, tail)
            };
        } else if let Some(pos) = low.find("appdata\\local") {
            let tail = tmp[pos + "appdata\\local".len()..].trim_start_matches(['\\', '/']);
            s = if tail.is_empty() {
                local
            } else {
                format!("{}\\{}", local, tail)
            };
        }
    }
    let user_profile = known_root("USERPROFILE");
    let username = Path::new(&user_profile)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let steam_root = infer_steam_root(game_dir);
    let steamapps = if steam_root.is_empty() {
        String::new()
    } else {
        format!("{}\\steamapps", steam_root)
    };

    let mut s = s;
    // <...> 常见占位符
    let game_pairs = [
        ("<gamedir>", sync::normalize_win_path(game_dir)),
        ("<game_dir>", sync::normalize_win_path(game_dir)),
        ("<folder>", sync::normalize_win_path(game_dir)),
        ("<steam>", if steam_root.is_empty() { "<UNKNOWN_STEAM>".into() } else { steam_root.clone() }),
        ("<steamapps>", if steamapps.is_empty() { "<UNKNOWN_STEAM>".into() } else { steamapps.clone() }),
        ("<steamuserdata>", if steam_root.is_empty() { "<UNKNOWN_STEAM>".into() } else { format!("{}\\userdata\\*", steam_root) }),
        ("<username>", username.clone()),
        ("<user>", username.clone()),
        ("<steamid64>", "*".into()),
        ("<steamid_64>", "*".into()),
        ("<steamid>", "*".into()),
        ("<steam_id>", "*".into()),
        ("<steamuser>", "*".into()),
        ("<steam_user>", "*".into()),
        ("<accountid>", "*".into()),
        ("<account_id>", "*".into()),
        ("<userid>", "*".into()),
        ("<user_id>", "*".into()),
        ("<home>", user_profile.clone()),
        ("<winappdata>", known_root("APPDATA")),
        ("<winlocalappdata>", known_root("LOCALAPPDATA")),
        ("<windocuments>", known_root("DOCUMENTS")),
        ("<documents>", known_root("DOCUMENTS")),
        ("<savedgames>", known_root("SAVEDGAMES")),
        ("<winprogramdata>", known_root("PROGRAMDATA")),
        ("<winpublic>", known_root("PUBLIC")),
        ("<windir>", known_root("WINDIR")),
    ];
    for (k, v) in game_pairs {
        replace_ci(&mut s, k, &v);
    }
    // %VAR% 占位符
    let vars = [
        "APPDATA",
        "LOCALAPPDATA",
        "USERPROFILE",
        "DOCUMENTS",
        "SAVEDGAMES",
        "PUBLIC",
        "PROGRAMDATA",
        "WINDIR",
        "DESKTOP",
    ];
    for v in vars {
        let val = known_root(v);
        if !val.is_empty() {
            replace_ci(&mut s, &format!("%{}%", v), &val);
        }
    }
    // %USERPROFILE%\Documents / Saved Games 标准化
    // 一些模型会写 %DOCUMENTS% 已经处理；剩余的 %, < > 视为未知路径
    s
}

fn wildcard_match(name: &str, pat: &str) -> bool {
    let n = name.to_lowercase();
    let p = pat.to_lowercase();
    if let Some((pre, suf)) = p.split_once('*') {
        n.starts_with(pre) && n.ends_with(suf) && n.len() >= pre.len() + suf.len()
    } else {
        n == p
    }
}

fn expand_path_segments(segs: &[&str], idx: usize, cur: PathBuf, out: &mut Vec<PathBuf>, guard: &mut usize) {
    if *guard > 512 || out.len() >= 48 {
        return;
    }
    if idx >= segs.len() {
        if !cur.as_os_str().is_empty() {
            out.push(cur);
        }
        return;
    }
    *guard += 1;
    let seg = segs[idx];
    if seg.is_empty() || seg == "." {
        expand_path_segments(segs, idx + 1, cur, out, guard);
        return;
    }
    if seg.contains('*') {
        let Ok(rd) = fs::read_dir(&cur) else { return };
        let mut children: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .map(|n| wildcard_match(n, seg))
                    .unwrap_or(false)
            })
            .collect();
        children.sort();
        for c in children.into_iter().take(24) {
            expand_path_segments(segs, idx + 1, c, out, guard);
        }
        return;
    }
    let mut next = cur;
    // 驱动器段（C:）不能通过 push 变成普通相对段
    if next.as_os_str().is_empty() && seg.len() == 2 && seg.as_bytes()[1] == b':' {
        next.push(seg);
    } else {
        next.push(seg);
    }
    expand_path_segments(segs, idx + 1, next, out, guard);
}

/// 展开 AI 给出的存档路径模板为本机候选路径（不做存在性过滤）。
pub fn resolve_save_template(raw: &str, game_dir: &str) -> Vec<String> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    let s = expand_placeholders(raw, game_dir);
    let s = s.trim().to_string();
    if s.is_empty() || s.contains('<') || s.contains('>') {
        return Vec::new();
    }
    let norm = sync::normalize_win_path(&s);
    let is_abs = norm.len() >= 3
        && norm.as_bytes()[0].is_ascii_alphabetic()
        && norm.as_bytes()[1] == b':'
        && norm.as_bytes()[2] == b'\\';
    let full = if is_abs {
        norm
    } else {
        format!("{}\\{}", sync::normalize_win_path(game_dir).trim_end_matches('\\'), norm.trim_start_matches('\\'))
    };
    let segs: Vec<&str> = full.split('\\').filter(|s| !s.is_empty()).collect();
    if segs.iter().any(|s| *s == "..") {
        return Vec::new();
    }
    let _ = &segs;
    let mut out = Vec::new();
    let mut guard = 0usize;
    // 普通路径直接校验；带 * 的做目录枚举
    let mut fixed_parts: Vec<&str> = Vec::new();
    for seg in &segs {
        let seg_s = *seg;
        if seg_s.contains('*') {
            // 从第一个通配段开始展开
            break;
        }
        fixed_parts.push(seg_s);
    }
    if fixed_parts.len() == segs.len() {
        let p = PathBuf::from(&full);
        if p.is_dir() {
            out.push(sync::normalize_win_path(&full));
        }
        return out;
    }
    let base = if fixed_parts.len() == 1 && fixed_parts[0].len() == 2 && fixed_parts[0].as_bytes()[1] == b':' {
        // 形如 C:\*，从盘符根目录开始
        PathBuf::from(format!("{}\\", fixed_parts[0]))
    } else {
        let joined = fixed_parts.join("\\");
        let pb = PathBuf::from(&joined);
        if !pb.is_dir() {
            return Vec::new();
        }
        pb
    };
    let mut paths = Vec::new();
    expand_path_segments(&segs[fixed_parts.len()..], 0, base, &mut paths, &mut guard);
    for p in paths {
        let n = sync::normalize_win_path(&p.to_string_lossy());
        if sync::validate_save_folder(&n).is_ok() {
            out.push(n);
        }
    }
    out
}

fn dir_file_count(p: &str) -> usize {
    fs::read_dir(p)
        .map(|rd| rd.flatten().filter(|e| e.path().is_file()).count())
        .unwrap_or(0)
}

fn pick_local_save_candidate(paths: &[String], game_dir: &str) -> Option<String> {
    let mut valid: Vec<(String, usize)> = Vec::new();
    for raw in paths {
        for p in resolve_save_template(raw, game_dir) {
            if sync::validate_save_folder(&p).is_ok() {
                let count = dir_file_count(&p);
                if !valid.iter().any(|(x, _)| x.eq_ignore_ascii_case(&p)) {
                    valid.push((p, count));
                }
            }
        }
    }
    // 优先有文件的目录；但若模型首推候选为空目录（游戏尚未启动），也接受目录本身存在
    valid.sort_by(|a, b| {
        let af = a.1 > 0;
        let bf = b.1 > 0;
        bf.cmp(&af)
    });
    valid.into_iter().next().map(|(p, _)| p)
}

/// 把 AI 给出的候选模板变成“即使当前不存在也能填进 UI”的具体路径：
/// - 无通配符：直接返回展开后的绝对路径（保存时再自动创建文件夹）
/// - 带 `*` 通配符（如 SteamID64）：退回到通配符前的具体目录（如 ...\SaveGames\Steam），
///   不至于把星号原样塞进输入框。
fn predicted_save_candidate(raw: &str, game_dir: &str) -> Option<String> {
    if raw.trim().is_empty() {
        return None;
    }
    let expanded = expand_placeholders(raw, game_dir);
    let s = expanded.trim();
    if s.is_empty() || s.contains('<') || s.contains('>') {
        return None;
    }
    let norm = sync::normalize_win_path(s);
    if norm.len() < 3 {
        return None;
    }
    let segs: Vec<&str> = norm.split('\\').filter(|x| !x.is_empty()).collect();
    if segs.len() < 2 || segs.iter().any(|x| *x == "..") {
        return None;
    }
    let wild_pos = segs.iter().position(|x| x.contains('*'));
    let mut concrete: String = match wild_pos {
        Some(0) => return None,
        Some(pos) => segs[..pos].join("\\"),
        None => norm.clone(),
    };
    if concrete.len() < 3 || concrete.as_bytes().get(1) != Some(&b':') {
        return None;
    }
    if concrete.as_bytes().get(2) != Some(&b'\\') {
        // split 后盘符会变成 `E:game...`，补回反斜杠
        concrete.insert(2, '\\');
    }
    if concrete.len() <= 3 {
        return None;
    }
    let checked = sync::validate_save_folder_shape(&concrete).ok()?;
    // 不把整个游戏安装目录当成存档目录（会把上百 GB 游戏文件纳入同步）
    if checked.eq_ignore_ascii_case(&sync::normalize_win_path(game_dir)) {
        return None;
    }
    Some(checked)
}

fn pick_predicted_save_candidate(paths: &[String], game_dir: &str) -> String {
    for raw in paths {
        if let Some(p) = predicted_save_candidate(raw, game_dir) {
            return p;
        }
    }
    String::new()
}

fn parse_ai_json(text: &str) -> Result<Value, String> {
    let t = text.trim();
    let t = t
        .strip_prefix("```json")
        .or_else(|| t.strip_prefix("```JSON"))
        .or_else(|| t.strip_prefix("```"))
        .unwrap_or(t);
    let t = t.strip_suffix("```").unwrap_or(t).trim();
    if let Ok(v) = serde_json::from_str::<Value>(t) {
        if v.is_object() {
            return Ok(v);
        }
    }
    // 模型可能在 JSON 前后附加说明文字 / 思维过程：逐个 `{` 尝试解析第一个合法 JSON 对象
    for (i, ch) in t.char_indices() {
        if ch != '{' {
            continue;
        }
        let mut de = serde_json::Deserializer::from_str(&t[i..]);
        if let Ok(v) = Value::deserialize(&mut de) {
            if v.is_object() {
                return Ok(v);
            }
        }
    }
    Err("AI 返回内容不是有效 JSON".to_string())
}

fn build_prompt(info: &FolderInfo, search_ctx: &str, known_name: &str) -> String {
    let known_line = if known_name.trim().is_empty() {
        String::new()
    } else {
        format!(
            "已初步识别这个游戏是「{}」，请以此名称校准，不要改成别的游戏。\n",
            known_name.trim()
        )
    };
    format!(
        "以下是一台 Windows 电脑上用户选中的游戏安装文件夹摘要：\n{}\n{}联网搜索结果：\n{}\n\
{known_line}请根据文件夹信息与搜索结果识别这是什么游戏，并给出它在 Windows 上的存档文件夹位置。\n\
要求：\n\
1. 只输出一个 JSON 对象，不要输出 Markdown、代码围栏或额外解释。\n\
2. JSON 结构：{{\"game_name\":\"游戏官方名称\",\"cover_query\":\"封面搜索用英文/常用发行名（官方名非英文时必填，例如 Black Myth: Wukong；否则留空）\",\"appid\":\"Steam AppID 纯数字，没有就留空\",\"save_paths\":[{{\"path\":\"存档文件夹\",\"confidence\":0.9,\"note\":\"依据\"}}],\"notes\":\"简短中文说明\"}}。\n\
3. 游戏名优先采用可执行文件版本信息 / Steam 清单里的产品名（不要用被改过的安装文件夹名，例如 HPKZ8 这种随机目录名）。\n\
4. save_paths 最多 4 项，按可信度从高到低排列；每个 path 必须是文件夹（不要给单个文件，如果资料给的是文件请取所在文件夹）。\n\
5. 如果摘要里有「目录内检测到的存档文件夹（本机真实存在，优先级最高）」，save_paths 第一项必须直接用 `<gamedir>\\<那个相对路径>`，不要改成别的路径。\n\
6. path 优先使用这些跨电脑模板：%APPDATA%\\...、%LOCALAPPDATA%\\...、%USERPROFILE%\\Documents\\...、%USERPROFILE%\\Saved Games\\...、%PUBLIC%\\...、%PROGRAMDATA%\\...、<gamedir>\\...（游戏安装目录内）；Steam userdata 可写 <steam>\\userdata\\*\\<appid>\\...。\n\
7. 动态账号目录（SteamID64、用户 ID 等）必须写成 `*` 通配符，例如 `<gamedir>\\PBZ\\ProjectPBZ\\Saved\\SaveGames\\Steam\\*`；绝对不要写成 `<SteamID64>` 这种尖括号占位符，否则程序无法解析。\n\
8. 只有搜索结果/摘要能支持的路径才放前面；不确定时仍要给出最可能的候选并在 note 说明不确定，不要留空 save_paths。不要虚构游戏名。\n\
9. 如果游戏已由 Steam 清单识别，appid 必须使用该 AppID。\n\
10. cover_query 只填游戏本名，不要加「游戏封面 / cover / 下载」等词，不要带版本号；若 game_name 已是英文常用名可留空。\n",
        info.summary,
        if search_ctx.is_empty() { "（未获取到搜索结果，请基于游戏名与安装文件常识判断）\n" } else { "" },
        search_ctx,
    )
}

#[derive(Clone, Debug, Default)]
pub struct AiSaveResult {
    pub game_name: String,
    pub appid: String,
    /// 本机已存在的存档文件夹；若不存在则为 AI 推荐的待创建路径（可能为空）
    pub path: String,
    /// true = path 是本机已存在的文件夹；false = 预测路径（保存时自动创建）
    pub path_exists: bool,
    pub cover: String,
    /// 可发给局域网其他电脑的路径令牌（%APPDATA% / %DOCUMENTS% 等）
    pub tokens: Vec<String>,
    pub notes: String,
    pub search_used: bool,
    pub sources: Vec<String>,
}

/// 完整 AI 流程（后台线程调用）：识别文件夹 → 联网搜索 → 调模型 → 展开并校验本机路径 → 下载封面。
/// 只要模型返回了合法 JSON，就一定会把能拿到的游戏名 / AppID / 推荐存档路径 / 封面都返回，
/// 不再因为“本机还没有生成存档文件夹”而整块丢弃识别结果。
pub fn recognize_and_configure(
    cfg: &AiConfig,
    game_dir: &str,
    user_name: &str,
) -> Result<AiSaveResult, String> {
    if !cfg.is_configured() {
        return Err(cfg.missing_hint());
    }
    let info = inspect_game_folder(game_dir)?;
    let (search_ctx, mut sources, mut search_used) = build_search_context(&info);
    let user_prompt = build_prompt(&info, &search_ctx, "");
    let system = "你是 PC 游戏存档位置专家，熟悉 Steam、Epic、GOG 与 Windows 常见存档目录。你只输出严格 JSON。";
    let reply = chat_completion_for_recognition(cfg, system, &user_prompt)?;
    let mut v = parse_ai_json(&reply)?;
    let first_ai_name = v
        .get("game_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    // 文件夹被改名成随机目录（例如 HPKZ8）时第一次不会拿目录名去联网（只会搜到垃圾结果）。
    // 模型先从 exe 版本信息 / 目录结构认出游戏名后，再用这个名字联网搜索并重新要一次存档路径。
    if info.queries.is_empty() && !first_ai_name.is_empty() && !looks_opaque_folder_name(&first_ai_name) {
        let queries = vec![
            format!("\"{}\" save file location PC", first_ai_name),
            format!("\"{}\" 存档位置", first_ai_name),
        ];
        let (ctx2, src2, used2) = search_from_queries(&queries);
        if used2 {
            let follow_prompt = build_prompt(&info, &ctx2, &first_ai_name);
            if let Ok(reply2) = chat_completion_for_recognition(cfg, system, &follow_prompt) {
                if let Ok(v2) = parse_ai_json(&reply2) {
                    let has_paths = v2
                        .get("save_paths")
                        .and_then(|x| x.as_array())
                        .map(|a| !a.is_empty())
                        .unwrap_or(false);
                    if has_paths {
                        v = v2;
                        sources = src2;
                        search_used = used2;
                    }
                }
            }
        }
    }

    let mut ai_name = v
        .get("game_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if ai_name.is_empty() {
        ai_name = first_ai_name;
    }
    let mut name = ai_name.clone();
    if name.is_empty() {
        name = if !info.steam_title.is_empty() {
            info.steam_title.clone()
        } else {
            info.derived_name.clone()
        };
    }
    if !user_name.trim().is_empty() {
        // 用户手动填写的名称优先作为显示名（保留其习惯叫法），但封面搜索仍可使用 AI 识别名
        name = user_name.trim().to_string();
    }
    let mut appid = sync::sanitize_appid(v.get("appid").and_then(|x| x.as_str()).unwrap_or(""));
    if appid.is_empty() {
        appid = info.steam_appid.clone();
    }
    let notes = v
        .get("notes")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .chars()
        .take(300)
        .collect::<String>();

    let mut templates: Vec<String> = Vec::new();
    if let Some(arr) = v.get("save_paths").and_then(|x| x.as_array()) {
        for it in arr.iter().take(6) {
            let raw = if let Some(s) = it.as_str() {
                s.to_string()
            } else {
                it.get("path").and_then(|x| x.as_str()).unwrap_or("").to_string()
            };
            if !raw.trim().is_empty() {
                templates.push(raw);
            }
        }
    }
    // 所选游戏目录内部直接检测到的存档目录作为本机优先候选（例如 UE 游戏的
    // ProjectPBZ\Saved\SaveGames\Steam\<SteamID64>，AI 没给对路径也能兜底找到）
    let base_norm = sync::normalize_win_path(&info.dir);
    let base_lower = base_norm.to_lowercase();
    for d in &info.detected_saves {
        let dn = sync::normalize_win_path(d);
        let dl = dn.to_lowercase();
        if dl.starts_with(&format!("{}\\", base_lower)) {
            let rel = &dn[base_lower.len() + 1..];
            if !rel.is_empty() {
                templates.push(format!("<gamedir>\\{}", rel));
            }
        } else {
            templates.push(dn);
        }
    }

    let existing = pick_local_save_candidate(&templates, &info.dir);
    let (local_path, path_exists) = match existing {
        Some(p) => (p, true),
        None => (pick_predicted_save_candidate(&templates, &info.dir), false),
    };

    let mut tokens: Vec<String> = Vec::new();
    for raw in &templates {
        for p in resolve_save_template(raw, &info.dir) {
            if let Some(t) = sync::to_token_path(&p) {
                if !tokens.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
                    tokens.push(t);
                }
            }
        }
        if tokens.len() >= 6 {
            break;
        }
    }
    if tokens.is_empty() && !local_path.is_empty() && path_exists {
        if let Some(t) = sync::to_token_path(&local_path) {
            tokens.push(t);
        }
    }
    let cover_search_name = if !ai_name.is_empty() { ai_name } else { name.clone() };
    let cover_query = v
        .get("cover_query")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let alias = if cover_query.is_empty() || cover_query.eq_ignore_ascii_case(&cover_search_name) {
        None
    } else {
        Some(cover_query.as_str())
    };
    let cover = cover::scrape_cover(
        &cover_search_name,
        if appid.is_empty() { None } else { Some(&appid) },
        alias,
    )
    .unwrap_or_default();

    Ok(AiSaveResult {
        game_name: name,
        appid,
        path: local_path,
        path_exists,
        cover,
        tokens,
        notes,
        search_used,
        sources,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_content_handles_message_and_reasoning_variants() {
        let normal = json!({"choices":[{"message":{"content":"OK"},"finish_reason":"stop"}]});
        assert_eq!(extract_content(&normal).as_deref(), Some("OK"));
        let parts = json!({"choices":[{"message":{"content":[{"type":"text","text":"O"},{"type":"text","text":"K"}]}}]});
        assert_eq!(extract_content(&parts).as_deref(), Some("OK"));
        let legacy = json!({"choices":[{"text":"OK"}]});
        assert_eq!(extract_content(&legacy).as_deref(), Some("OK"));
        let reasoning_only = json!({"choices":[{"message":{"content":null,"reasoning_content":"thinking..."},"finish_reason":"length"}]});
        assert!(extract_content(&reasoning_only).is_none());
        assert_eq!(extract_reasoning(&reasoning_only).as_deref(), Some("thinking..."));
        let err = empty_reply_error(&CompletionReply {
            content: None,
            reasoning: extract_reasoning(&reasoning_only),
            finish_reason: "length".into(),
        });
        assert!(err.contains("输出被截断"));
    }

    #[test]
    fn chat_url_handles_base_and_full_endpoint() {
        assert_eq!(
            chat_url("https://api.openai.com/v1/"),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            chat_url("https://api.example.com/v1/chat/completions"),
            "https://api.example.com/v1/chat/completions"
        );
    }

    #[test]
    fn parses_bing_rss_items() {
        let xml = r#"<rss><channel><item><title>Game save location</title><link>https://example.com/a</link><description>&lt;b&gt;%APPDATA%\Game&lt;/b&gt;</description></item></channel></rss>"#;
        let hits = parse_bing_rss(xml);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].url, "https://example.com/a");
        assert!(hits[0].snippet.contains("%APPDATA%"));
    }

    #[test]
    fn parses_ai_json_with_fence() {
        let v = parse_ai_json("```json\n{\"game_name\":\"Test\",\"save_paths\":[]}\n```").unwrap();
        assert_eq!(v["game_name"], "Test");
    }

    #[test]
    fn template_expansion_handles_game_dir_relative() {
        let gd = std::env::temp_dir().join("gt_ai_test_game");
        let save = gd.join("SaveData");
        let _ = fs::create_dir_all(&save);
        let out = resolve_save_template("<gamedir>\\SaveData", &gd.to_string_lossy());
        assert!(out.iter().any(|p| p.ends_with("SaveData")));
        let _ = fs::remove_dir_all(&gd);
    }
}
