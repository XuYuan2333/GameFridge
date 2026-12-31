//! 存档同步用游戏封面：Steam 商店搜索 / 封面下载 + 本地图片（WIC 解码）统一缩略成
//! 160×90 RGBA 缓存文件（`%LOCALAPPDATA%\GameToolbox\covers\c_<hash>.rgba`，4 字节宽高头（u16 LE 宽 + u16 LE 高）+ 像素）。
//! 界面只读很小尺寸的原始像素上传纹理，内存占用极低；网络与解码都在后台线程执行。
use crate::native;
use crate::store::data_dir;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const COVER_W: u32 = 160;
pub const COVER_H: u32 = 90;
/// 缓存文件头：2 字节宽 + 2 字节高（均为 u16 LE），紧跟 160×90×4 的 RGBA 像素，总长 57604 字节。
/// 注意：写端一直只写 4 字节头，读端曾误按 8 字节跳过，导致「封面像素长度不符」——读写必须统一用此常量。
const COVER_HEADER: usize = 4;
const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct CoverItem {
    /// Steam AppID；网络来源的封面为空。
    pub appid: String,
    pub name: String,
    /// 网络封面的图片直链；Steam 来源为空（按 AppID 下载）。
    pub image_url: String,
    /// 来源标签（Steam / 联网搜索 / Bangumi / 维基百科 / 必应图片）。
    pub source: String,
}

impl CoverItem {
    fn steam(appid: String, name: String) -> Self {
        Self {
            appid,
            name,
            image_url: String::new(),
            source: "Steam".into(),
        }
    }

    fn network(name: String, image_url: String, source: &str) -> Self {
        Self {
            appid: String::new(),
            name,
            image_url,
            source: source.into(),
        }
    }

    /// 搜索结果列表里展示的名称（带来源，方便区分 Steam 与联网结果）。
    pub fn display_label(&self) -> String {
        if self.source.trim().is_empty() || self.source == "Steam" {
            self.name.clone()
        } else {
            format!("{}  ·  {}", self.name, self.source)
        }
    }
}

const API_UA: &str = "GameToolbox/0.20 (https://github.com/XuYuan2333/GameFridge)";
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

pub fn covers_dir() -> PathBuf {
    data_dir().join("covers")
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn cover_file_for(bytes: &[u8]) -> PathBuf {
    covers_dir().join(format!("c_{:016x}.rgba", fnv1a64(bytes)))
}

/// 封面缓存的读写在进程内互斥：写入时直接覆盖目标文件，读线程不会读到写了一半的
/// 缓存（历史上「封面像素长度不符」就是边写边读导致的）。后台线程与界面线程共用此锁。
static COVER_CACHE_LOCK: Mutex<()> = Mutex::new(());

fn lock_cache() -> MutexGuard<'static, ()> {
    COVER_CACHE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 存档里记录的封面路径必须位于工具箱自己的 covers 目录内。
/// 路径比较按字符串忽略大小写（Windows 盘符 / 用户目录大小写可能不同），不强制依赖 canonicalize。
pub fn is_valid_cover_path(path: &str) -> bool {
    let _g = lock_cache();
    is_valid_cover_path_locked(path)
}

fn is_valid_cover_path_locked(path: &str) -> bool {
    if path.trim().is_empty() {
        return false;
    }
    let p = Path::new(path.trim());
    if !p.is_file() {
        return false;
    }
    let Some(parent) = p.parent() else {
        return false;
    };
    let want = covers_dir();
    let parent_norm = fs::canonicalize(parent)
        .unwrap_or_else(|_| parent.to_path_buf())
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_string();
    let want_norm = fs::canonicalize(&want)
        .unwrap_or(want)
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_string();
    parent_norm.eq_ignore_ascii_case(&want_norm) && raw_cache_complete(p)
}

/// 清理不再被任何存档条目引用的封面缓存 / 残留临时文件（启动时调用一次，低内存占用）。
pub fn gc_unreferenced(keep_paths: &[String]) {
    let _g = lock_cache();
    let dir = covers_dir();
    let Ok(rd) = fs::read_dir(&dir) else { return };
    let keep: Vec<String> = keep_paths
        .iter()
        .filter(|p| !p.trim().is_empty())
        .map(|p| p.to_lowercase())
        .collect();
    for ent in rd.flatten() {
        let path = ent.path();
        if !path.is_file() {
            continue;
        }
        let name = ent.file_name().to_string_lossy().to_string();
        let is_cache = name.starts_with("c_") && name.ends_with(".rgba");
        let is_tmp = (name.starts_with("tmp_") || name.starts_with("tmpraw_"))
            && (name.ends_with(".img") || name.ends_with(".bin"));
        if !is_cache && !is_tmp {
            continue;
        }
        let s = path.to_string_lossy().to_lowercase();
        if is_cache && keep.iter().any(|k| *k == s) {
            continue;
        }
        let _ = fs::remove_file(&path);
    }
}

/// 读取缓存好的 RGBA 封面；返回 (宽, 高, 像素)。
pub fn load_cover_raw(path: &str) -> Result<(usize, usize, Vec<u8>), String> {
    let _g = lock_cache();
    if !is_valid_cover_path_locked(path) {
        return Err("封面文件无效".into());
    }
    let data = fs::read(path).map_err(|e| format!("读取封面失败：{e}"))?;
    if data.len() < COVER_HEADER {
        return Err("封面缓存损坏".into());
    }
    let w = u16::from_le_bytes([data[0], data[1]]) as usize;
    let h = u16::from_le_bytes([data[2], data[3]]) as usize;
    if w == 0 || h == 0 || w > 240 || h > 160 {
        return Err("封面尺寸无效".into());
    }
    let pixels = &data[COVER_HEADER..];
    if pixels.len() != w * h * 4 {
        return Err("封面像素长度不符".into());
    }
    Ok((w, h, pixels.to_vec()))
}

/// 把任意 jpg / png / bmp 图片字节解码并裁切缩略成 160×90 RGBA 缓存，返回缓存文件路径。
/// 全程内存流解码（不落临时图片文件），再把 160×90 原始像素直接写入 covers 目录。
pub fn save_cover_bytes(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() < 64 {
        return Err("图片文件为空或已损坏".into());
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("图片文件过大".into());
    }
    let dir = covers_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("创建封面目录失败：{e}"))?;
    decode_bytes_to_cache(bytes)
}

/// 只解码并缩略为 160×90 RGBA 像素、不写入缓存（用于搜索结果预览图）。
#[cfg(windows)]
fn decode_bytes_to_raw(bytes: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
    if bytes.len() < 64 {
        return Err("图片文件为空或已损坏".into());
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("图片文件过大".into());
    }
    let (w, h, mut buf) = decode_stream_rgba(bytes, 16384)?;
    let out = box_downscale(&buf, w, h);
    buf.clear();
    if !out.iter().any(|&b| b != 0) {
        return Err("图片解码后为空，无法生成封面".into());
    }
    Ok((COVER_W as usize, COVER_H as usize, out))
}

#[cfg(not(windows))]
fn decode_bytes_to_raw(_bytes: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
    Err("当前系统不支持本地图片解码".into())
}

#[cfg(windows)]
fn decode_bytes_to_cache(bytes: &[u8]) -> Result<String, String> {
    let (_, _, out) = decode_bytes_to_raw(bytes)?;
    let path = write_raw_cache(&out)?;
    // 写完立即回读校验，确保返回给界面的路径一定能被封面纹理加载。
    load_cover_raw(&path)?;
    Ok(path)
}

#[cfg(not(windows))]
fn decode_bytes_to_cache(_bytes: &[u8]) -> Result<String, String> {
    Err("当前系统不支持本地图片解码".into())
}

/// 上传本地图片作为封面。
pub fn save_cover_from_file(path: &str) -> Result<String, String> {
    // 对话框返回的路径一般干净，但兜底去掉首尾空白 / 成对引号，避免个别环境带引号导致找不到文件。
    let clean = path.trim().trim_matches('"').trim();
    if clean.is_empty() {
        return Err("未选择图片文件".into());
    }
    let meta = fs::metadata(clean)
        .map_err(|e| format!("读取图片失败（{}）：{e}", clean))?;
    if meta.len() as usize > MAX_IMAGE_BYTES {
        return Err("图片文件过大（上限 12MB）".into());
    }
    let bytes = fs::read(clean).map_err(|e| format!("读取图片失败（{}）：{e}", clean))?;
    save_cover_bytes(&bytes)
}

fn box_downscale(src: &[u8], sw: u32, sh: u32) -> Vec<u8> {
    let mut out = vec![0u8; (COVER_W * COVER_H * 4) as usize];
    if sw == 0 || sh == 0 {
        return out;
    }
    // 先按 16:9 居中裁切，再区域平均缩放到 160×90，避免封面被拉伸变形。
    let src_aspect = sw as f32 / sh as f32;
    let dst_aspect = COVER_W as f32 / COVER_H as f32;
    let (crop_w, crop_h) = if src_aspect > dst_aspect {
        ((sh as f32 * dst_aspect).round().max(1.0) as u32, sh)
    } else {
        (sw, (sw as f32 / dst_aspect).round().max(1.0) as u32)
    };
    let crop_x = (sw.saturating_sub(crop_w)) / 2;
    let crop_y = (sh.saturating_sub(crop_h)) / 2;
    for oy in 0..COVER_H {
        let y0 = crop_y + (oy * crop_h) / COVER_H;
        let y1 = (crop_y + ((oy + 1) * crop_h + COVER_H - 1) / COVER_H).min(sh).max(y0 + 1);
        for ox in 0..COVER_W {
            let x0 = crop_x + (ox * crop_w) / COVER_W;
            let x1 = (crop_x + ((ox + 1) * crop_w + COVER_W - 1) / COVER_W)
                .min(sw)
                .max(x0 + 1);
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for y in y0..y1.min(sh) {
                for x in x0..x1.min(sw) {
                    let i = ((y * sw + x) * 4) as usize;
                    r += src[i] as u64;
                    g += src[i + 1] as u64;
                    b += src[i + 2] as u64;
                    a += src[i + 3] as u64;
                    n += 1;
                }
            }
            let n = n.max(1);
            let o = ((oy * COVER_W + ox) * 4) as usize;
            out[o] = (r / n) as u8;
            out[o + 1] = (g / n) as u8;
            out[o + 2] = (b / n) as u8;
            out[o + 3] = (a / n) as u8;
        }
    }
    out
}

fn raw_cache_complete(path: &Path) -> bool {
    let Ok(mut f) = fs::File::open(path) else { return false };
    let mut hdr = [0u8; COVER_HEADER];
    if f.read_exact(&mut hdr).is_err() {
        return false;
    }
    let w = u16::from_le_bytes([hdr[0], hdr[1]]) as usize;
    let h = u16::from_le_bytes([hdr[2], hdr[3]]) as usize;
    if w != COVER_W as usize || h != COVER_H as usize {
        return false;
    }
    let Ok(md) = f.metadata() else { return false };
    md.len() == (COVER_HEADER as u64 + COVER_W as u64 * COVER_H as u64 * 4)
}

fn write_raw_cache(out: &[u8]) -> Result<String, String> {
    let _g = lock_cache();
    let mut data = Vec::with_capacity(8 + out.len());
    data.extend_from_slice(&(COVER_W as u16).to_le_bytes());
    data.extend_from_slice(&(COVER_H as u16).to_le_bytes());
    data.extend_from_slice(out);
    let target = cover_file_for(&data);
    let dir = covers_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("创建封面目录失败：{e}"))?;
    // 已存在且完整（文件头 + 尺寸 + 长度都正确）就直接复用。
    if raw_cache_complete(&target) {
        return Ok(target.to_string_lossy().into_owned());
    }
    // 直接覆盖写入（持锁期间不会有读线程看到半截文件）；失败时重建目录重试一次，
    // 兼容 covers 目录被外部清理 / 杀软短暂占用的情况。不再使用 temp + rename：
    // 之前 Windows 下 rename 会莫名报 os error 2（系统找不到指定的文件）。
    let mut last_err: Option<String> = None;
    for attempt in 0..2 {
        if attempt > 0 {
            let _ = fs::create_dir_all(&dir);
        }
        let write_res = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&target)
            .and_then(|mut f| {
                f.write_all(&data)?;
                f.flush()
            });
        match write_res {
            Ok(()) => {
                if raw_cache_complete(&target) {
                    return Ok(target.to_string_lossy().into_owned());
                }
                last_err = Some("写入封面缓存失败：文件校验不完整".to_string());
            }
            Err(e) => {
                last_err = Some(format!("写入封面缓存失败（{}）：{e}", target.display()));
                // 临时文件 / 旧损坏目标占用时先删掉再重试一次
                let _ = fs::remove_file(&target);
            }
        }
    }
    Err(last_err.unwrap_or_else(|| "写入封面缓存失败".to_string()))
}

/// 用 WIC 内存流按文件内容（不依赖扩展名）解码图片成 RGBA 像素。
/// 注意：不能用 CreateDecoderFromFilename 解码 `.img` 临时文件——WIC 会按扩展名判断格式并失败，
/// 所以封面和二维码统一走内存流解码。
#[cfg(windows)]
fn decode_stream_rgba(bytes: &[u8], max_dim: u32) -> Result<(u32, u32, Vec<u8>), String> {
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, IWICImagingFactory, WICBitmapDitherTypeNone,
        WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad, WICRect, GUID_WICPixelFormat32bppRGBA,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_DISABLE_OLE1DDE,
        COINIT_MULTITHREADED,
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED | COINIT_DISABLE_OLE1DDE);
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|_| "WIC 解码器不可用".to_string())?;
        let stream = factory.CreateStream().map_err(|_| "WIC 流创建失败".to_string())?;
        stream
            .InitializeFromMemory(bytes)
            .map_err(|_| "图片数据无效".to_string())?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .map_err(|_| "不支持的图片格式".to_string())?;
        let frame = decoder
            .GetFrame(0)
            .map_err(|_| "图片帧读取失败".to_string())?;
        let converter = factory
            .CreateFormatConverter()
            .map_err(|_| "WIC 格式转换不可用".to_string())?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppRGBA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(|_| "图片格式转换失败".to_string())?;
        let (mut w, mut h) = (0u32, 0u32);
        converter
            .GetSize(&mut w, &mut h)
            .map_err(|_| "读取图片尺寸失败".to_string())?;
        if w == 0 || h == 0 || w > max_dim || h > max_dim {
            return Err("图片尺寸无效".to_string());
        }
        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        let rect = WICRect {
            X: 0,
            Y: 0,
            Width: w as i32,
            Height: h as i32,
        };
        converter
            .CopyPixels(&rect, w * 4, &mut buf)
            .map_err(|_| "图片解码失败".to_string())?;
        Ok((w, h, buf))
    }
}

/// 将内存中的图片字节（JPEG / PNG / BMP）解码成 RGBA 像素（用于阿里云盘登录二维码）。
#[cfg(windows)]
pub fn decode_image_rgba(bytes: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
    let (w, h, buf) = decode_stream_rgba(bytes, 4096)?;
    Ok((w as usize, h as usize, buf))
}

#[cfg(not(windows))]
pub fn decode_image_rgba(_bytes: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
    Err("当前系统不支持图片解码".into())
}

fn url_encode(s: &str) -> String {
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

fn parse_search_items(v: &Value) -> Vec<CoverItem> {
    let mut out = Vec::new();
    let Some(items) = v.get("items").and_then(|x| x.as_array()) else {
        return out;
    };
    for it in items {
        if let Some(t) = it.get("type").and_then(|x| x.as_str()) {
            if !t.is_empty() && t != "app" {
                continue;
            }
        }
        let appid = it
            .get("id")
            .and_then(|x| x.as_u64().map(|n| n.to_string()).or_else(|| x.as_str().map(|s| s.to_string())))
            .unwrap_or_default();
        let name = it
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if appid.is_empty() || name.is_empty() {
            continue;
        }
        out.push(CoverItem::steam(appid, name));
        if out.len() >= 12 {
            break;
        }
    }
    out
}

fn title_key(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn html_decode(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&#34;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn name_tokens(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| {
            w.chars().count() >= 3
                && !matches!(
                    *w,
                    "the" | "and" | "for" | "with" | "of" | "game" | "games" | "cover" | "art"
                        | "box" | "edition" | "pc" | "steam"
                )
        })
        .map(|w| w.to_string())
        .collect()
}

/// 候选标题是否与查询名相关（用于过滤 Bing 图片等搜索里大量跑偏的结果）。
fn relevant_name(candidate: &str, query: &str) -> bool {
    let qk = title_key(query);
    let ck = title_key(candidate);
    if qk.is_empty() || ck.is_empty() {
        return false;
    }
    if ck == qk || ck.contains(&qk) || qk.contains(&ck) {
        return true;
    }
    let qt = name_tokens(query);
    let ct = name_tokens(candidate);
    if qt.is_empty() || ct.is_empty() {
        // 中文等无空格语言：两字窗口有重叠即可
        let qc: Vec<char> = qk.chars().collect();
        let cc: Vec<char> = ck.chars().collect();
        if qc.len() >= 2 && cc.len() >= 2 {
            return qc.windows(2).any(|w| cc.windows(2).any(|x| x == w));
        }
        return false;
    }
    let need = if qt.len() >= 2 { 2 } else { 1 };
    let hit = qt
        .iter()
        .filter(|t| ct.iter().any(|c| c == *t || c.contains(t.as_str()) || t.contains(c.as_str())))
        .count();
    hit >= need
}

fn match_score(name: &str, query: &str) -> u8 {
    let qk = title_key(query);
    let k = title_key(name);
    if qk.is_empty() || k.is_empty() {
        return 4;
    }
    if k == qk {
        0
    } else if k.starts_with(&qk) || qk.starts_with(&k) {
        1
    } else if k.contains(&qk) || qk.contains(&k) {
        2
    } else if relevant_name(name, query) {
        3
    } else {
        4
    }
}

fn rank_items(mut items: Vec<CoverItem>, query: &str) -> Vec<CoverItem> {
    if title_key(query).is_empty() {
        return items;
    }
    // 稳定排序：完全同名 > 前缀/包含 > 关键词重合 > 其它，Steam 结果在同分时靠前
    items.sort_by_key(|it| match_score(&it.name, query));
    items
}

fn usable_image_url(url: &str) -> bool {
    let u = url.trim();
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return false;
    }
    let low = u.to_lowercase();
    if low.contains("logo") || low.contains("favicon") || low.contains("sprite") || low.contains("avatar") {
        return false;
    }
    let path = low.split(['?', '#']).next().unwrap_or(&low);
    !(path.ends_with(".svg") || path.ends_with(".webp") || path.ends_with(".gif") || path.ends_with(".ico"))
}

fn parse_tag_attrs(tag: &str) -> Vec<(String, String)> {
    let bytes = tag.as_bytes();
    let n = bytes.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < n {
        while i < n && (bytes[i].is_ascii_whitespace() || matches!(bytes[i], b'<' | b'/' | b'>')) {
            i += 1;
        }
        if i >= n {
            break;
        }
        let ns = i;
        while i < n && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
            i += 1;
        }
        let name = tag[ns..i].trim().to_ascii_lowercase();
        while i < n && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < n && bytes[i] == b'=' {
            i += 1;
            while i < n && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < n && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let vs = i;
                while i < n && bytes[i] != quote {
                    i += 1;
                }
                let val = html_decode(&tag[vs..i]);
                if i < n {
                    i += 1;
                }
                if !name.is_empty() {
                    out.push((name, val));
                }
            } else {
                let vs = i;
                while i < n && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                if !name.is_empty() {
                    out.push((name, html_decode(&tag[vs..i])));
                }
            }
        } else if !name.is_empty() {
            out.push((name, String::new()));
        } else {
            i += 1;
        }
    }
    out
}

fn looks_like_page_image_meta(attrs: &[(String, String)]) -> bool {
    let key_match = |v: &str| {
        let l = v.to_ascii_lowercase();
        l == "og:image"
            || l == "og:image:url"
            || l == "og:image:secure_url"
            || l == "twitter:image"
            || l == "twitter:image:src"
            || l == "image_src"
    };
    attrs.iter().any(|(k, v)| {
        (k == "property" || k == "name" || k == "rel" || k == "itemprop") && key_match(v)
    })
}

/// 从网页 HTML 里提取封面图：OpenGraph / Twitter / image_src，失败再查 JSON-LD 的 image。
fn extract_page_cover(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    // 只扫前 160KB（头部 meta 一定在这里），避免大页面浪费时间
    let limit = html.len().min(160 * 1024);
    let mut i = 0usize;
    while i < limit {
        let next_tag = lower[i..limit].find('<').map(|p| i + p)?;
        let end = lower[next_tag..limit].find('>').map(|p| next_tag + p)?;
        let tag = &html[next_tag..=end];
        let tl = tag.as_bytes();
        let is_meta = tl.len() >= 5 && tag[..5.min(tag.len())].eq_ignore_ascii_case("<meta");
        let is_link = tl.len() >= 5 && tag[..5.min(tag.len())].eq_ignore_ascii_case("<link");
        if is_meta || is_link {
            let attrs = parse_tag_attrs(tag);
            if looks_like_page_image_meta(&attrs) {
                let val = attrs
                    .iter()
                    .find(|(k, _)| k == "content" || k == "href")
                    .map(|(_, v)| v.trim().to_string())
                    .unwrap_or_default();
                if usable_image_url(&val) {
                    return Some(val);
                }
            }
        }
        i = end + 1;
    }
    // JSON-LD 兜底："image":"https://..." 或 "image":{"url":"https://..."}
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..limit].find("\"image\"") {
        let s = pos + rel + 7;
        let e = (s + 500).min(limit);
        let seg = &html[s..e];
        if let Some(h) = seg.find("http") {
            let rest = &seg[h..];
            let end = rest
                .find(|c: char| c == '"' || c == '\\' || c == '\'' || c == '<' || c.is_whitespace())
                .unwrap_or(rest.len());
            let u = html_decode(&rest[..end]);
            if usable_image_url(&u) {
                return Some(u);
            }
        }
        pos = s;
    }
    None
}

fn extract_html_title(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let Some(s) = lower.find("<title") else {
        return String::new();
    };
    let Some(gt) = lower[s..].find('>') else {
        return String::new();
    };
    let start = s + gt + 1;
    let Some(end_rel) = lower[start..].find("</title>") else {
        return String::new();
    };
    html_decode(html[start..start + end_rel].trim())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(100)
        .collect()
}

// ---------------- SteamGridDB 公共接口（社区方案：无需 API Key，公开检索 + 封面资源） ----------------
// 参考 NonSteamLaunchers-On-Steam-Deck 等社区项目的做法：
//   搜索游戏：GET  /api/public/search/autocomplete?term=...
//   取封面：  POST /api/public/search/assets  （asset_type=grid，维度 460x215 / 920x430）
// 返回资源直链位于 cdn2.steamgriddb.com，可直接下载解码；比 Steam 商店接口稳定（后者在国内常超时）。

const SGDB_BASE: &str = "https://www.steamgriddb.com/api/public";

#[derive(Clone, Debug)]
struct SgdbGame {
    id: u64,
    name: String,
    verified: bool,
    kinds: Vec<String>,
}

/// 清理搜索词：去掉商标符号 / 多余空白 / 常见导购词，避免把「封面」「游戏」等词带进接口。
fn clean_cover_query(q: &str) -> String {
    let s: String = q
        .chars()
        .filter(|c| !matches!(c, '™' | '®' | '©' | '\u{200b}' | '\u{feff}'))
        .collect();
    // 只去掉首尾的「游戏封面 / 封面 / cover」等搜索修饰词，避免破坏游戏名本身（如“游戏王”“Undercover”）
    let mut t = s.trim();
    loop {
        let low = t.to_lowercase();
        let mut changed = false;
        for junk in ["游戏封面", "封面", "cover art", "box art"] {
            if low.ends_with(junk) {
                let cut = t.len() - junk.len();
                t = t[..cut].trim_end_matches([' ', '-', '_', ':', '：', '·', '|']);
                changed = true;
                break;
            }
            if low.starts_with(junk) {
                t = t[junk.len()..].trim_start_matches([' ', '-', '_', ':', '：', '·', '|']);
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn sgdb_autocomplete(query: &str) -> Vec<SgdbGame> {
    let q = clean_cover_query(query);
    if q.is_empty() {
        return Vec::new();
    }
    let url = format!("{}/search/autocomplete?term={}", SGDB_BASE, url_encode(&q));
    let headers = [
        ("User-Agent", BROWSER_UA),
        ("Accept", "application/json"),
        ("Origin", "https://www.steamgriddb.com"),
        ("Referer", "https://www.steamgriddb.com/"),
    ];
    let Ok((200, bytes)) = native::http_get_text_with_headers(&url, &headers, 512 * 1024, 6000) else {
        return Vec::new();
    };
    parse_sgdb_autocomplete(&bytes)
}

fn parse_sgdb_autocomplete(bytes: &[u8]) -> Vec<SgdbGame> {
    let Ok(v) = serde_json::from_slice::<Value>(bytes) else {
        return Vec::new();
    };
    if v.get("success").and_then(|x| x.as_bool()) != Some(true) {
        return Vec::new();
    }
    let Some(arr) = v.get("data").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in arr {
        let Some(id) = it.get("id").and_then(|x| x.as_u64()) else {
            continue;
        };
        let name = it.get("name").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        if name.is_empty() {
            continue;
        }
        let verified = it.get("verified").and_then(|x| x.as_bool()).unwrap_or(false);
        let kinds = it
            .get("types")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();
        out.push(SgdbGame { id, name, verified, kinds });
        if out.len() >= 16 {
            break;
        }
    }
    out
}

/// 取某个 SteamGridDB 游戏的前若干张横版封面（grid）直链。
fn sgdb_grid_urls(game_id: u64, limit: usize) -> Vec<String> {
    let payload = json!({
        "styles": ["all"],
        "languages": ["en"],
        "dimensions": ["460x215", "920x430"],
        "formats": ["all"],
        "order": "score_desc",
        "game_id": [game_id],
        "static": true,
        "animated": false,
        "nsfw": false,
        "epilepsy": false,
        "humor": false,
        "untagged": true,
        "asset_type": "grid",
        "page": 0,
        "limit": limit,
        "user_steam64": null,
        "user_steam64_likes": null
    });
    let body = payload.to_string();
    let headers = [
        ("User-Agent", BROWSER_UA),
        ("Accept", "application/json"),
        ("Content-Type", "application/json"),
        ("Origin", "https://www.steamgriddb.com"),
        ("Referer", "https://www.steamgriddb.com/"),
    ];
    let Ok((200, bytes)) = native::http_post_json(
        &format!("{}/search/assets", SGDB_BASE),
        &headers,
        body.as_bytes(),
        512 * 1024,
        6500,
    ) else {
        return Vec::new();
    };
    parse_sgdb_assets(&bytes, limit)
}

fn parse_sgdb_assets(bytes: &[u8], limit: usize) -> Vec<String> {
    let Ok(v) = serde_json::from_slice::<Value>(bytes) else {
        return Vec::new();
    };
    let Some(assets) = v
        .get("data")
        .and_then(|x| x.get("assets"))
        .and_then(|x| x.as_array())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for a in assets {
        if a.get("is_deleted").and_then(|x| x.as_bool()) == Some(true)
            || a.get("is_animated").and_then(|x| x.as_bool()) == Some(true)
            || a.get("nsfw").and_then(|x| x.as_bool()) == Some(true)
        {
            continue;
        }
        let url = a.get("url").and_then(|x| x.as_str()).unwrap_or("").trim();
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            continue;
        }
        let low = url.to_lowercase();
        if low.ends_with(".webp") || low.ends_with(".avif") || low.ends_with(".gif") {
            continue;
        }
        if out.iter().any(|x: &String| x.eq_ignore_ascii_case(url)) {
            continue;
        }
        out.push(url.to_string());
        if out.len() >= limit {
            break;
        }
    }
    out
}

/// 用游戏名在 SteamGridDB 搜索并返回成套封面候选（名称去重 + 相关度排序）。
fn sgdb_cover_items(query: &str, max_items: usize) -> Vec<CoverItem> {
    let q = clean_cover_query(query);
    if q.is_empty() {
        return Vec::new();
    }
    let mut games = sgdb_autocomplete(&q);
    if games.is_empty() {
        // 某些查询带副标题/版本号（例如「游戏名：副标题」）：尝试用冒号前的主标题再搜一次
        if let Some((head, _)) = q.split_once([':', '：']) {
            let head = head.trim();
            if !head.is_empty() && head != q {
                games = sgdb_autocomplete(head);
            }
        }
    }
    if games.is_empty() {
        return Vec::new();
    }
    let rank_key = |g: &SgdbGame| -> (u8, u8, u8) {
        let score = match_score(&g.name, &q);
        let rel = if relevant_name(&g.name, &q) { 0 } else { 1 };
        let kind = if g.kinds.iter().any(|k| k == "steam" || k == "egs") { 0 } else { 1 };
        (score, rel, kind + if g.verified { 0 } else { 2 })
    };
    games.retain(|g| match_score(&g.name, &q) <= 3 || relevant_name(&g.name, &q));
    if games.is_empty() {
        return Vec::new();
    }
    games.sort_by_key(rank_key);
    games.truncate(3);
    let mut out: Vec<CoverItem> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (gi, g) in games.iter().enumerate() {
        let want = if gi == 0 { 6.min(max_items) } else { 2 };
        let urls = sgdb_grid_urls(g.id, want);
        for u in urls {
            if !seen.insert(u.to_lowercase()) {
                continue;
            }
            let n = out.len() + 1;
            let source = if n == 1 {
                "SteamGridDB".to_string()
            } else {
                format!("SteamGridDB #{}", n)
            };
            out.push(CoverItem::network(g.name.clone(), u, &source));
            if out.len() >= max_items {
                return out;
            }
        }
    }
    out
}

fn search_steam_covers(query: &str) -> Result<Vec<CoverItem>, String> {
    let url = format!(
        "https://store.steampowered.com/api/storesearch/?term={}&l=schinese&cc=CN",
        url_encode(query)
    );
    let bytes = native::http_get_bytes(&url, 1024 * 1024, 7000)
        .map_err(|_| "无法连接 Steam 商店（请检查网络）".to_string())?;
    let v: Value = serde_json::from_slice(&bytes).map_err(|_| "商店返回数据无法解析".to_string())?;
    Ok(rank_items(parse_search_items(&v), query))
}

fn bangumi_cover_items(query: &str) -> Vec<CoverItem> {
    let body = json!({"keyword": query, "filter": {"type": [4]}}).to_string();
    let headers = [
        ("User-Agent", API_UA),
        ("Accept", "application/json"),
        ("Content-Type", "application/json"),
    ];
    let Ok((200, bytes)) = native::http_post_json(
        "https://api.bgm.tv/v0/search/subjects?limit=5",
        &headers,
        body.as_bytes(),
        512 * 1024,
        6500,
    ) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let Some(arr) = v.get("data").and_then(|x| x.as_array()) else {
        return out;
    };
    for it in arr.iter().take(5) {
        let name_cn = it.get("name_cn").and_then(|x| x.as_str()).unwrap_or("").trim();
        let name = it.get("name").and_then(|x| x.as_str()).unwrap_or("").trim();
        let disp = if !name_cn.is_empty() { name_cn } else { name };
        if disp.is_empty() {
            continue;
        }
        let images = it.get("images");
        let img = images
            .and_then(|im| {
                ["large", "common", "medium", "small"]
                    .iter()
                    .find_map(|k| im.get(*k).and_then(|x| x.as_str()))
            })
            .unwrap_or("")
            .trim();
        if !usable_image_url(img) {
            continue;
        }
        out.push(CoverItem::network(
            disp.chars().take(80).collect(),
            img.to_string(),
            "Bangumi",
        ));
    }
    out
}

fn wikipedia_cover_items(lang: &str, query: &str) -> Vec<CoverItem> {
    let url = format!(
        "https://{}.wikipedia.org/w/api.php?action=query&generator=search&gsrnamespace=0&gsrsearch={}&gsrlimit=3&prop=pageimages&piprop=thumbnail&pithumbsize=800&format=json&redirects=1",
        lang,
        url_encode(query)
    );
    let headers = [("User-Agent", API_UA), ("Accept", "application/json")];
    let Ok((200, bytes)) =
        native::http_get_text_with_headers(&url, &headers, 512 * 1024, 6500)
    else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    let Some(pages) = v.get("query").and_then(|x| x.get("pages")).and_then(|x| x.as_object())
    else {
        return Vec::new();
    };
    let mut list: Vec<(u64, String, String)> = Vec::new();
    for p in pages.values() {
        let idx = p.get("index").and_then(|x| x.as_u64()).unwrap_or(999);
        let title = p.get("title").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        let img = p
            .get("thumbnail")
            .and_then(|x| x.get("source"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() || !usable_image_url(&img) {
            continue;
        }
        list.push((idx, title, img));
    }
    list.sort_by_key(|x| x.0);
    list.into_iter()
        .take(2)
        .map(|(_, title, img)| CoverItem::network(title.chars().take(80).collect(), img, "维基百科"))
        .collect()
}

fn bing_image_cover_items(query: &str) -> Vec<CoverItem> {
    let q = format!("{} 游戏封面", query);
    let url = format!(
        "https://cn.bing.com/images/search?q={}&form=HDRSC2&first=1",
        url_encode(&q)
    );
    let headers = [
        ("User-Agent", BROWSER_UA),
        ("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        ("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8"),
    ];
    let Ok((200, bytes)) =
        native::http_get_text_with_headers(&url, &headers, 900 * 1024, 6500)
    else {
        return Vec::new();
    };
    let text = html_decode(&String::from_utf8_lossy(&bytes));
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut from = 0usize;
    while out.len() < 4 {
        let Some(rel) = text[from..].find("\"murl\":\"") else {
            break;
        };
        let ms = from + rel + 8;
        let Some(me_rel) = text[ms..].find('"') else {
            break;
        };
        let img = text[ms..ms + me_rel].trim().to_string();
        let after = ms + me_rel;
        let mut title = String::new();
        if let Some(trel) = text[after..(after + 900).min(text.len())].find("\"t\":\"") {
            let ts = after + trel + 5;
            if let Some(te) = text[ts..].find('"') {
                title = html_decode(text[ts..ts + te].trim());
            }
        }
        from = after + 1;
        if !usable_image_url(&img) || title.is_empty() || !relevant_name(&title, query) {
            continue;
        }
        if !seen.insert(img.to_lowercase()) {
            continue;
        }
        out.push(CoverItem::network(
            title.chars().take(80).collect(),
            img,
            "必应图片",
        ));
    }
    out
}

fn fetch_page_cover(url: &str) -> Option<(String, String)> {
    let headers = [
        ("User-Agent", BROWSER_UA),
        ("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
        ("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8"),
    ];
    let (status, bytes) = native::http_get_text_with_headers(url, &headers, 500 * 1024, 5200).ok()?;
    if status != 200 {
        return None;
    }
    let html = String::from_utf8_lossy(&bytes);
    let img = extract_page_cover(&html)?;
    let title = extract_html_title(&html);
    Some((img, title))
}

fn page_hit_score(url: &str, title: &str) -> i32 {
    let u = url.to_lowercase();
    let _ = title;
    if u.contains("youtube.com") || u.contains("youtu.be") || u.contains("bilibili.com/video") || u.contains("pinterest.") {
        return -10;
    }
    let mut score = 0;
    for (needle, add) in [
        ("wikipedia.org", 4),
        ("fandom.com", 4),
        ("pcgamingwiki.com", 4),
        ("steamgriddb.com", 4),
        ("igdb.com", 3),
        ("giantbomb.com", 3),
        ("mobygames.com", 3),
        ("vndb.org", 3),
        ("bangumi.tv", 3),
        ("bgm.tv", 3),
        ("gamefaqs.gamespot.com", 3),
        ("gamespot.com", 2),
        ("ign.com", 2),
        ("metacritic.com", 2),
        ("store.steampowered.com", 3),
        ("gog.com", 2),
        ("baike.baidu.com", 2),
        ("3dmgame.com", 2),
        ("ali213.net", 2),
        ("gamersky.com", 2),
        ("steamcommunity.com", 2),
        ("reddit.com", 1),
    ] {
        if u.contains(needle) {
            score += add;
        }
    }
    score
}

fn og_page_cover_items(query: &str) -> Vec<CoverItem> {
    let q = format!("{} 游戏封面 cover", query);
    let hits = crate::ai::web_search(&q);
    if hits.is_empty() {
        return Vec::new();
    }
    let mut ranked: Vec<(i32, String, String)> = hits
        .into_iter()
        .map(|h| (page_hit_score(&h.url, &h.title), h.url, h.title))
        .filter(|(s, u, _)| *s > -5 && u.starts_with("http"))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    for (_, url, title) in ranked {
        if targets.len() >= 4 {
            break;
        }
        if seen.insert(url.to_lowercase()) {
            targets.push((url, title));
        }
    }
    if targets.is_empty() {
        return Vec::new();
    }
    let (tx, rx) = mpsc::channel::<(Option<(String, String)>, String)>();
    for (url, title) in targets {
        let tx = tx.clone();
        let _ = std::thread::Builder::new()
            .name("gt-cover-og".into())
            .spawn(move || {
                let _ = tx.send((fetch_page_cover(&url), title));
            });
    }
    drop(tx);
    let deadline = Instant::now() + Duration::from_millis(6000);
    let mut out = Vec::new();
    let mut got = 0usize;
    while got < 4 {
        let remain = deadline.saturating_duration_since(Instant::now());
        if remain.is_zero() {
            break;
        }
        let Ok((res, hit_title)) = rx.recv_timeout(remain) else {
            break;
        };
        got += 1;
        if let Some((img, page_title)) = res {
            if usable_image_url(&img) {
                let name = if !page_title.is_empty() { page_title } else { hit_title };
                out.push(CoverItem::network(
                    name.chars().take(80).collect(),
                    img,
                    "联网搜索",
                ));
            }
        }
    }
    out
}

/// 联网搜索游戏封面（Bangumi / 维基百科 / 必应图片 / 网页 OpenGraph），不依赖 Steam。
/// 多来源并发，最长等待约 7.5 秒；有关键词相关的封面结果会提前返回。
pub fn web_cover_candidates(query: &str) -> Vec<CoverItem> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let (tx, rx) = mpsc::channel::<Vec<CoverItem>>();
    let spawn = |f: fn(&str) -> Vec<CoverItem>, q: String| {
        let tx = tx.clone();
        let _ = std::thread::Builder::new()
            .name("gt-cover-web".into())
            .spawn(move || {
                let _ = tx.send(f(&q));
            });
    };
    spawn(|x| bangumi_cover_items(x), q.to_string());
    spawn(|x| wikipedia_cover_items("zh", x), q.to_string());
    spawn(|x| wikipedia_cover_items("en", x), q.to_string());
    spawn(|x| bing_image_cover_items(x), q.to_string());
    spawn(|x| og_page_cover_items(x), q.to_string());
    drop(tx);
    let start = Instant::now();
    let deadline = start + Duration::from_millis(7500);
    let mut done = 0usize;
    let mut items: Vec<CoverItem> = Vec::new();
    let mut seen_img = HashSet::new();
    while done < 5 {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        if items.len() >= 3 && now.duration_since(start) >= Duration::from_millis(1000) {
            break;
        }
        if !items.is_empty() && now.duration_since(start) >= Duration::from_millis(4000) {
            break;
        }
        // 有结果时不必死等最慢的来源：1 秒后（凑够 3 条）/ 4 秒后（任意 1 条）提前返回
        let check_at = if items.len() >= 3 {
            start + Duration::from_millis(1000)
        } else if !items.is_empty() {
            start + Duration::from_millis(4000)
        } else {
            deadline
        };
        let wait = check_at.min(deadline).saturating_duration_since(now);
        match rx.recv_timeout(wait.max(Duration::from_millis(10))) {
            Ok(mut part) => {
                done += 1;
                for it in part.drain(..) {
                    if it.image_url.is_empty() || !seen_img.insert(it.image_url.to_lowercase()) {
                        continue;
                    }
                    items.push(it);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let mut ranked = rank_items(items, q);
    ranked.truncate(8);
    ranked
}

/// 用游戏名搜索封面：优先 SteamGridDB 公共接口（社区通用、无需密钥、国内可直连），
/// 搜不到再退回 Steam 商店 + 通用联网来源（Bangumi / 维基百科 / 必应图片 / 网页 OG）。
/// 阻塞网络调用，由后台线程调用。
pub fn search_covers(query: &str) -> Result<Vec<CoverItem>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Err("请先输入游戏名称".into());
    }
    let sgdb = sgdb_cover_items(q, 12);
    if !sgdb.is_empty() {
        return Ok(rank_items(sgdb, q));
    }
    let steam = search_steam_covers(q);
    let mut items = match &steam {
        Ok(v) => v.clone(),
        Err(_) => Vec::new(),
    };
    let web = web_cover_candidates(q);
    let has_web = !web.is_empty();
    items.extend(web);
    let ranked = rank_items(items, q);
    if ranked.is_empty() {
        return Err(if steam.is_err() && !has_web {
            "未找到相关游戏封面（SteamGridDB / Steam / 联网搜索均无结果），请换关键词或上传封面".into()
        } else {
            "未找到相关游戏封面，请换关键词、上传封面或检查网络".into()
        });
    }
    Ok(ranked)
}

/// 按图片直链下载网络封面（手动搜索结果选择 / 自动刮削兜底）。
pub fn fetch_cover_by_url(url: &str) -> Result<String, String> {
    let u = url.trim();
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return Err("封面地址无效".into());
    }
    // 不声明支持 webp/avif：WIC 默认没有 WebP/AVIF 解码器，部分图床会按 Accept 返回 webp 导致解码失败
    let headers = [
        ("User-Agent", BROWSER_UA),
        ("Accept", "image/jpeg,image/png,image/bmp,image/*;q=0.8,*/*;q=0.5"),
    ];
    let (status, bytes) = native::http_get_text_with_headers(
        u,
        &headers,
        MAX_IMAGE_BYTES + 4096,
        9000,
    )
    .map_err(|e| format!("封面下载失败：{e}"))?;
    if status != 200 {
        return Err(format!("封面下载失败（HTTP {}）", status));
    }
    save_cover_bytes(&bytes)
}

/// 按 Steam AppID 拉取封面图片字节（Steam CDN 头图优先，商店 appdetails 兜底）。
fn download_appid_image_bytes(appid: &str) -> Result<Vec<u8>, String> {
    if appid.is_empty() || !appid.bytes().all(|b| b.is_ascii_digit()) {
        return Err("游戏 ID 无效".into());
    }
    let mut last = "封面下载失败".to_string();
    // 1) 先走 Steam CDN 官方横版头图（不依赖商店 API，国内通常可直连且最快）
    for url in [
        format!(
            "https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{}/header.jpg",
            appid
        ),
        format!(
            "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{}/header.jpg",
            appid
        ),
        format!(
            "https://cdn.cloudflare.steamstatic.com/steam/apps/{}/header.jpg",
            appid
        ),
        format!(
            "https://steamcdn-a.akamaihd.net/steam/apps/{}/header.jpg",
            appid
        ),
    ] {
        match native::http_get_bytes(&url, 3 * 1024 * 1024, 6500) {
            Ok(bytes) if bytes.len() >= 64 => return Ok(bytes),
            Ok(_) => last = "封面文件为空".to_string(),
            Err(e) => last = e,
        }
    }
    // 2) 再用商店 appdetails 的 header_image / capsule_image 兜底
    let mut urls: Vec<String> = Vec::new();
    for lang in ["schinese", "english"] {
        let api = format!(
            "https://store.steampowered.com/api/appdetails?appids={}&l={}&cc=CN",
            appid, lang
        );
        let Ok(bytes) = native::http_get_bytes(&api, 3 * 1024 * 1024, 6000) else {
            continue;
        };
        let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        let Some(data) = v.get(appid).and_then(|x| x.get("data")) else {
            continue;
        };
        for key in ["header_image", "capsule_image", "capsule_imagev5"] {
            if let Some(u) = data.get(key).and_then(|x| x.as_str()).map(|x| x.trim()) {
                if u.starts_with("http") && !urls.iter().any(|x| x == u) {
                    urls.push(u.to_string());
                }
            }
        }
        if !urls.is_empty() {
            break;
        }
    }
    for url in &urls {
        match native::http_get_bytes(url, 3 * 1024 * 1024, 6500) {
            Ok(bytes) if bytes.len() >= 64 => return Ok(bytes),
            Ok(_) => last = "封面文件为空".to_string(),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn download_cover_for_appid(appid: &str) -> Result<String, String> {
    let bytes = download_appid_image_bytes(appid)?;
    save_cover_bytes(&bytes)
}

/// 搜索结果预览：按图片直链下载并解码成 160×90 RGBA（不落缓存文件）。
pub fn fetch_preview_by_url(url: &str) -> Result<(usize, usize, Vec<u8>), String> {
    let u = url.trim();
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return Err("封面地址无效".into());
    }
    let headers = [
        ("User-Agent", BROWSER_UA),
        ("Accept", "image/jpeg,image/png,image/bmp,image/*;q=0.8,*/*;q=0.5"),
    ];
    let (status, bytes) = native::http_get_text_with_headers(
        u,
        &headers,
        MAX_IMAGE_BYTES + 4096,
        9000,
    )
    .map_err(|e| format!("封面预览下载失败：{e}"))?;
    if status != 200 {
        return Err(format!("封面预览下载失败（HTTP {}）", status));
    }
    decode_bytes_to_raw(&bytes)
}

/// 搜索结果预览：Steam AppID 来源下载头图并解码成 160×90 RGBA（不落缓存文件）。
pub fn fetch_preview_by_appid(appid: &str) -> Result<(usize, usize, Vec<u8>), String> {
    let bytes = download_appid_image_bytes(appid.trim())?;
    decode_bytes_to_raw(&bytes)
}

fn first_existing_cover(urls: &[String]) -> Result<String, String> {
    let mut last = "封面下载失败".to_string();
    for u in urls {
        match fetch_cover_by_url(u) {
            Ok(p) => return Ok(p),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// 按游戏名（可带 Steam AppID 与 AI 给出的英文/常用发行名）自动刮削封面，返回本地缓存路径。
/// 顺序：Steam AppID 提示 → SteamGridDB（别名/主标题）→ Steam 商店搜索 → 通用联网来源。
pub fn scrape_cover(name: &str, appid_hint: Option<&str>, alias: Option<&str>) -> Result<String, String> {
    let mut last_err: Option<String> = None;
    if let Some(id) = appid_hint.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if let Ok(p) = download_cover_for_appid(id) {
            return Ok(p);
        }
    }
    // SteamGridDB：先试 AI 识别出的英文/发行名，再试游戏名本身
    let mut queries: Vec<String> = Vec::new();
    for raw in [alias.unwrap_or(""), name] {
        let q = clean_cover_query(raw);
        if !q.is_empty() && !queries.iter().any(|x| x.eq_ignore_ascii_case(&q)) {
            queries.push(q);
        }
    }
    for q in &queries {
        let items = sgdb_cover_items(q, 3);
        if !items.is_empty() {
            let urls: Vec<String> = items.iter().map(|it| it.image_url.clone()).collect();
            match first_existing_cover(&urls) {
                Ok(p) => return Ok(p),
                Err(e) => last_err = Some(e),
            }
        }
    }
    // Steam 商店搜索 + 官方 CDN
    let steam_items = match search_steam_covers(name.trim()) {
        Ok(v) => v,
        Err(e) => {
            if last_err.is_none() {
                last_err = Some(e);
            }
            Vec::new()
        }
    };
    let mut tried: HashSet<String> = HashSet::new();
    let mut tried_dl = 0usize;
    for it in &steam_items {
        if it.appid.is_empty() || !tried.insert(it.appid.clone()) {
            continue;
        }
        tried_dl += 1;
        match download_cover_for_appid(&it.appid) {
            Ok(p) => return Ok(p),
            Err(e) => last_err = Some(e),
        }
        if tried_dl >= 3 {
            break;
        }
    }
    let web_items = rank_items(web_cover_candidates(name.trim()), name.trim());
    let mut tried_url = 0usize;
    for it in &web_items {
        if it.image_url.is_empty() {
            continue;
        }
        tried_url += 1;
        match fetch_cover_by_url(&it.image_url) {
            Ok(p) => return Ok(p),
            Err(e) => last_err = Some(e),
        }
        if tried_url >= 4 {
            break;
        }
    }
    Err(last_err.unwrap_or_else(|| "未找到匹配的游戏封面，可手动搜索或上传".to_string()))
}

/// 按指定 AppID 下载封面（搜索结果选择时使用）。
pub fn fetch_cover_by_appid(appid: &str) -> Result<String, String> {
    download_cover_for_appid(appid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_json_parsing_handles_steam_shape() {
        let v: Value = serde_json::from_str(
            r#"{"total":2,"items":[{"type":"app","name":"Hades","id":1145360,"tiny_image":"x"},{"type":"sub","name":"DLC","id":9},{"type":"app","name":"Hollow Knight","id":367520}]}"#,
        )
        .unwrap();
        let items = parse_search_items(&v);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].appid, "1145360");
        assert_eq!(items[0].name, "Hades");
        assert_eq!(items[0].source, "Steam");
        assert_eq!(items[1].appid, "367520");
    }

    #[test]
    fn box_downscale_produces_expected_buffer_and_center_crop() {
        // 16x16 纯红图缩到 160×90 仍应全红
        let src = vec![255u8; 16 * 16 * 4]
            .chunks(4)
            .flat_map(|c| [c[0], 0, 0, c[3]])
            .collect::<Vec<u8>>();
        let out = box_downscale(&src, 16, 16);
        assert_eq!(out.len(), (COVER_W * COVER_H * 4) as usize);
        assert_eq!(out[0], 255);
        assert_eq!(out[1], 0);
    }

    #[test]
    fn ranking_prefers_exact_title_match() {
        let items = vec![
            CoverItem::steam("1".into(), "Hades II".into()),
            CoverItem::steam("2".into(), "Hades".into()),
            CoverItem::network(
                "王权陨落".into(),
                "https://example.com/a.jpg".into(),
                "维基百科",
            ),
        ];
        let ranked = rank_items(items, "hades");
        assert_eq!(ranked[0].appid, "2");
    }

    #[test]
    fn page_cover_meta_extraction_handles_attr_orders() {
        let html = r#"<html><head><meta content="https://img.example.com/cover.jpg" property="og:image"></head></html>"#;
        assert_eq!(
            extract_page_cover(html).as_deref(),
            Some("https://img.example.com/cover.jpg")
        );
        let html2 = r#"<html><head><meta name="twitter:image" content="https://img.example.com/t.png?x=1&amp;y=2"></head></html>"#;
        assert_eq!(
            extract_page_cover(html2).as_deref(),
            Some("https://img.example.com/t.png?x=1&y=2")
        );
        let html3 = r#"<html><head><link rel="image_src" href="https://img.example.com/i.jpg"></head></html>"#;
        assert_eq!(
            extract_page_cover(html3).as_deref(),
            Some("https://img.example.com/i.jpg")
        );
        let logo_only = r#"<html><head><meta property="og:image" content="https://img.example.com/logo.png"></head></html>"#;
        assert!(extract_page_cover(logo_only).is_none());
    }

    #[test]
    fn bing_image_titles_are_filtered_by_game_name() {
        assert!(relevant_name("Ace Combat Zero box art - IGN", "Ace Combat Zero"));
        assert!(!relevant_name("关于腾讯 ACE 暴力扫盘的那些说法", "Ace Combat Zero"));
        assert!(relevant_name("影之刃零 官方海报", "影之刃零"));
    }

    #[test]
    fn sgdb_autocomplete_parsing_works() {
        let raw = br#"{"success":true,"data":[{"id":4997889,"name":"Hades","verified":true,"types":["steam","egs"]},{"id":5376530,"name":"Hades II","verified":true,"types":["steam"]}]}"#;
        let games = parse_sgdb_autocomplete(raw);
        assert_eq!(games.len(), 2);
        assert_eq!(games[0].id, 4997889);
        assert_eq!(games[0].name, "Hades");
        assert!(games[0].verified);
        assert_eq!(games[0].kinds, vec!["steam".to_string(), "egs".to_string()]);
    }

    #[test]
    fn sgdb_assets_parsing_filters_animated_and_webp() {
        let raw = br#"{"success":true,"data":{"assets":[{"url":"https://cdn2.steamgriddb.com/grid/a.png","nsfw":false,"is_animated":false,"is_deleted":false},{"url":"https://cdn2.steamgriddb.com/grid/b.webp","nsfw":false,"is_animated":false,"is_deleted":false},{"url":"https://cdn2.steamgriddb.com/grid/c.mp4","nsfw":false,"is_animated":true,"is_deleted":false},{"url":"https://cdn2.steamgriddb.com/grid/d.jpg","nsfw":false,"is_animated":false,"is_deleted":false}]}}"#;
        let urls = parse_sgdb_assets(raw, 5);
        assert_eq!(urls, vec!["https://cdn2.steamgriddb.com/grid/a.png".to_string(), "https://cdn2.steamgriddb.com/grid/d.jpg".to_string()]);
    }

    #[test]
    fn clean_query_strips_junk_words() {
        assert_eq!(clean_cover_query("黑神话：悟空 游戏封面"), "黑神话：悟空");
        assert_eq!(clean_cover_query("  Hades™  "), "Hades");
        assert_eq!(clean_cover_query("游戏王：大师决斗"), "游戏王：大师决斗");
        assert_eq!(clean_cover_query("Undercover"), "Undercover");
        assert_eq!(clean_cover_query("Hades II cover art"), "Hades II");
    }

    #[test]
    fn url_encode_handles_chinese() {
        assert_eq!(url_encode("Hades II"), "Hades%20II");
        assert_eq!(url_encode("黑神话"), "%E9%BB%91%E7%A5%9E%E8%AF%9D");
    }
}