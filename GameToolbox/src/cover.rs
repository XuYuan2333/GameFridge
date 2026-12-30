//! 存档同步用游戏封面：Steam 商店搜索 / 封面下载 + 本地图片（WIC 解码）统一缩略成
//! 160×90 RGBA 缓存文件（`%LOCALAPPDATA%\GameToolbox\covers\c_<hash>.rgba`，8 字节宽高头 + 像素）。
//! 界面只读很小尺寸的原始像素上传纹理，内存占用极低；网络与解码都在后台线程执行。
use crate::native;
use crate::store::data_dir;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const COVER_W: u32 = 160;
pub const COVER_H: u32 = 90;
const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct CoverItem {
    pub appid: String,
    pub name: String,
}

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

/// 存档里记录的封面路径必须位于工具箱自己的 covers 目录内。
pub fn is_valid_cover_path(path: &str) -> bool {
    if path.trim().is_empty() {
        return false;
    }
    let p = Path::new(path);
    let Some(parent) = p.parent() else {
        return false;
    };
    let Ok(dir) = fs::canonicalize(covers_dir()) else {
        // 目录还没建出来时按字面路径比较
        let want = covers_dir();
        return parent == want && p.is_file();
    };
    match fs::canonicalize(parent) {
        Ok(par) => par == dir && p.is_file(),
        Err(_) => false,
    }
}

/// 清理不再被任何存档条目引用的封面缓存 / 残留临时文件（启动时调用一次，低内存占用）。
pub fn gc_unreferenced(keep_paths: &[String]) {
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
    if !is_valid_cover_path(path) {
        return Err("封面文件无效".into());
    }
    let data = fs::read(path).map_err(|e| format!("读取封面失败：{e}"))?;
    if data.len() < 8 {
        return Err("封面缓存损坏".into());
    }
    let w = u16::from_le_bytes([data[0], data[1]]) as usize;
    let h = u16::from_le_bytes([data[2], data[3]]) as usize;
    if w == 0 || h == 0 || w > 240 || h > 160 {
        return Err("封面尺寸无效".into());
    }
    let pixels = &data[8..];
    if pixels.len() != w * h * 4 {
        return Err("封面像素长度不符".into());
    }
    Ok((w, h, pixels.to_vec()))
}

/// 把任意 jpg / png / bmp 图片字节解码并裁切缩略成 160×90 RGBA 缓存，返回缓存文件路径。
pub fn save_cover_bytes(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() < 64 {
        return Err("图片文件为空或已损坏".into());
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("图片文件过大".into());
    }
    let dir = covers_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("创建封面目录失败：{e}"))?;
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let tmp = dir.join(format!(
        "tmp_{}_{}.img",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&tmp, bytes).map_err(|e| format!("写入临时图片失败：{e}"))?;
    let res = decode_and_cache(&tmp);
    let _ = fs::remove_file(&tmp);
    res
}

/// 上传本地图片作为封面。
pub fn save_cover_from_file(path: &str) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|e| format!("读取图片失败：{e}"))?;
    if meta.len() as usize > MAX_IMAGE_BYTES {
        return Err("图片文件过大（上限 12MB）".into());
    }
    let bytes = fs::read(path).map_err(|e| format!("读取图片失败：{e}"))?;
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

fn write_raw_cache(out: &[u8]) -> Result<String, String> {
    let mut data = Vec::with_capacity(8 + out.len());
    data.extend_from_slice(&(COVER_W as u16).to_le_bytes());
    data.extend_from_slice(&(COVER_H as u16).to_le_bytes());
    data.extend_from_slice(out);
    let target = cover_file_for(&data);
    let dir = covers_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("创建封面目录失败：{e}"))?;
    if !target.is_file() {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let tmp = dir.join(format!(
            "tmpraw_{}_{}.bin",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&tmp, &data).map_err(|e| format!("写入封面缓存失败：{e}"))?;
        let _ = fs::rename(&tmp, &target);
    }
    Ok(target.to_string_lossy().into_owned())
}

#[cfg(windows)]
fn decode_and_cache(path: &Path) -> Result<String, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, IWICImagingFactory, WICBitmapDitherTypeNone,
        WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad, WICRect, GUID_WICPixelFormat32bppRGBA,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_DISABLE_OLE1DDE,
        COINIT_MULTITHREADED,
    };
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let (w, h, mut buf) = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED | COINIT_DISABLE_OLE1DDE);
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|_| "WIC 解码器不可用".to_string())?;
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnLoad,
            )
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
        if w == 0 || h == 0 || w > 16384 || h > 16384 {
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
        (w, h, buf)
    };
    let out = box_downscale(&buf, w, h);
    buf.clear();
    write_raw_cache(&out)
}

#[cfg(not(windows))]
fn decode_and_cache(_path: &Path) -> Result<String, String> {
    Err("当前系统不支持本地图片解码".into())
}

/// 将内存中的图片字节（JPEG / PNG / BMP）解码成 RGBA 像素（用于阿里云盘登录二维码）。
#[cfg(windows)]
pub fn decode_image_rgba(bytes: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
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
            .map_err(|_| "二维码图片数据无效".to_string())?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .map_err(|_| "二维码图片格式不支持".to_string())?;
        let frame = decoder
            .GetFrame(0)
            .map_err(|_| "二维码图片帧读取失败".to_string())?;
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
            .map_err(|_| "二维码图片格式转换失败".to_string())?;
        let (mut w, mut h) = (0u32, 0u32);
        converter
            .GetSize(&mut w, &mut h)
            .map_err(|_| "读取二维码尺寸失败".to_string())?;
        if w == 0 || h == 0 || w > 4096 || h > 4096 {
            return Err("二维码图片尺寸无效".to_string());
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
            .map_err(|_| "二维码图片解码失败".to_string())?;
        Ok((w as usize, h as usize, buf))
    }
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
        out.push(CoverItem { appid, name });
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

fn rank_items(mut items: Vec<CoverItem>, query: &str) -> Vec<CoverItem> {
    let qk = title_key(query);
    if qk.is_empty() {
        return items;
    }
    // 稳定排序：完全同名 > 前缀/包含 > 其它，避免搜「Hades」先命中「Hades II」的封面
    let score = |name: &str| -> u8 {
        let k = title_key(name);
        if k == qk {
            0
        } else if k.starts_with(&qk) || qk.starts_with(&k) {
            1
        } else if k.contains(&qk) {
            2
        } else {
            3
        }
    };
    items.sort_by_key(|it| score(&it.name));
    items
}

/// 用游戏名在 Steam 商店搜索候选游戏（用于自动刮削封面 / 手动搜索封面）。阻塞网络调用。
pub fn search_covers(query: &str) -> Result<Vec<CoverItem>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Err("请先输入游戏名称".into());
    }
    let url = format!(
        "https://store.steampowered.com/api/storesearch/?term={}&l=schinese&cc=CN",
        url_encode(q)
    );
    let bytes = native::http_get_bytes(&url, 1024 * 1024, 7000)
        .map_err(|_| "无法连接 Steam 商店（请检查网络）".to_string())?;
    let v: Value = serde_json::from_slice(&bytes).map_err(|_| "商店返回数据无法解析".to_string())?;
    Ok(rank_items(parse_search_items(&v), q))
}

fn download_cover_for_appid(appid: &str) -> Result<String, String> {
    if appid.is_empty() || !appid.bytes().all(|b| b.is_ascii_digit()) {
        return Err("游戏 ID 无效".into());
    }
    // Steam 新版游戏封面已经改成带哈希的 store_item_assets 路径，旧的固定 header.jpg 会 404：
    // 先查 appdetails 拿官方 header_image（中文商店优先），再用旧静态地址兜底。
    let mut urls: Vec<String> = Vec::new();
    for lang in ["schinese", "english"] {
        let api = format!(
            "https://store.steampowered.com/api/appdetails?appids={}&l={}&cc=CN",
            appid, lang
        );
        let Ok(bytes) = native::http_get_bytes(&api, 3 * 1024 * 1024, 8000) else {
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
        if !urls.iter().any(|x| x == &url) {
            urls.push(url);
        }
    }
    let mut last = "封面下载失败".to_string();
    for url in &urls {
        match native::http_get_bytes(url, 3 * 1024 * 1024, 8000) {
            Ok(bytes) => match save_cover_bytes(&bytes) {
                Ok(path) => return Ok(path),
                Err(e) => last = e,
            },
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// 按游戏名（可带 Steam AppID 提示）自动刮削封面，返回本地缓存路径。
pub fn scrape_cover(name: &str, appid_hint: Option<&str>) -> Result<String, String> {
    let mut tried: HashSet<String> = HashSet::new();
    let mut last_err: Option<String> = None;
    if let Some(id) = appid_hint.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        tried.insert(id.to_string());
        match download_cover_for_appid(id) {
            Ok(p) => return Ok(p),
            Err(e) => last_err = Some(e),
        }
    }
    let items = search_covers(name)?;
    if items.is_empty() {
        return Err("未找到匹配的游戏封面".into());
    }
    let mut tried_dl = 0usize;
    for it in &items {
        if !tried.insert(it.appid.clone()) {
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
    Err(last_err.unwrap_or_else(|| "封面下载失败，可手动上传".to_string()))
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
            CoverItem { appid: "1".into(), name: "Hades II".into() },
            CoverItem { appid: "2".into(), name: "Hades".into() },
        ];
        let ranked = rank_items(items, "hades");
        assert_eq!(ranked[0].appid, "2");
    }

    #[test]
    fn url_encode_handles_chinese() {
        assert_eq!(url_encode("Hades II"), "Hades%20II");
        assert_eq!(url_encode("黑神话"), "%E9%BB%91%E7%A5%9E%E8%AF%9D");
    }
}