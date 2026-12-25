using System.Web.Script.Serialization;
using GameToolbox.Limiter;

namespace GameToolbox;

internal sealed class FrozenRecord
{
    public int Pid { get; set; }
    public string ProcessName { get; set; } = "";
    public string DisplayName { get; set; } = "";
    public long StartTicksUtc { get; set; }
    public bool WasMutedBefore { get; set; }
    public bool MutedByFridge { get; set; }
    public int ReleasedRamMb { get; set; }
    public DateTime FrozenAtUtc { get; set; }
    public string ExePath { get; set; } = "";
}

/// <summary>数据目录：%LOCALAPPDATA%\GameToolbox（首次启动自动读取旧版 GameFridge 的数据做迁移）。</summary>
internal static class AppPaths
{
    public static string DataDir =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "GameToolbox");

    public static string LegacyDir =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "GameFridge");

    public static string BinDir => Path.Combine(DataDir, "bin");

    public static string FileInData(string name)
    {
        string p = Path.Combine(DataDir, name);
        if (!File.Exists(p))
        {
            string old = Path.Combine(LegacyDir, name);
            if (File.Exists(old)) return old;
        }
        return p;
    }
}

internal static class Store
{
    private static readonly JavaScriptSerializer Json = new JavaScriptSerializer();

    private static string Dir => AppPaths.DataDir;

    private static string FilePath => Path.Combine(Dir, "frozen.json");

    public static List<FrozenRecord> Load()
    {
        try
        {
            string p = AppPaths.FileInData("frozen.json");
            if (!File.Exists(p)) return new List<FrozenRecord>();
            var list = Json.Deserialize<List<FrozenRecord>>(File.ReadAllText(p));
            return list ?? new List<FrozenRecord>();
        }
        catch { return new List<FrozenRecord>(); }
    }

    public static void Save(List<FrozenRecord> records)
    {
        try
        {
            if (records.Count == 0)
            {
                if (File.Exists(FilePath)) File.Delete(FilePath);
                return;
            }
            Directory.CreateDirectory(Dir);
            File.WriteAllText(FilePath, Json.Serialize(records));
        }
        catch { }
    }

    /// <summary>丢弃已退出、进程名不符、或启动时间对不上的记录（防 PID 复用）。</summary>
    public static List<FrozenRecord> Prune(List<FrozenRecord> records)
    {
        var kept = new List<FrozenRecord>();
        foreach (var rec in records)
        {
            try
            {
                using (var p = Process.GetProcessById(rec.Pid))
                {
                    if (p.HasExited) continue;
                    if (!string.Equals(p.ProcessName, rec.ProcessName, StringComparison.OrdinalIgnoreCase)) continue;
                    if (rec.StartTicksUtc > 0)
                    {
                        long live = 0;
                        try { live = p.StartTime.ToUniversalTime().Ticks; } catch { }
                        if (live > 0 && Math.Abs(live - rec.StartTicksUtc) > TimeSpan.FromSeconds(5).Ticks) continue;
                    }
                    kept.Add(rec);
                }
            }
            catch { }
        }
        return kept;
    }
}

internal sealed class AppSettings
{
    // ---- 全局热键：游戏冰箱 ----
    /// <summary>MOD_ALT | MOD_CONTROL</summary>
    public uint FreezeMods { get; set; } = 0x0001 | 0x0002;
    /// <summary>VK_F8</summary>
    public uint FreezeKey { get; set; } = 0x77;

    // ---- 全局热键：帧率锁定开关 ----
    public uint LimitMods { get; set; } = 0x0001 | 0x0002;
    /// <summary>VK_F9</summary>
    public uint LimitKey { get; set; } = 0x78;

    public string LastTargetName { get; set; } = "";
    public string LastTargetPath { get; set; } = "";

    // ---- 帧率锁定 ----
    /// <summary>目标帧率（10–240）。</summary>
    public int LimitFps { get; set; } = 60;
    /// <summary>0 = 内置引擎，1 = RTSS。</summary>
    public int LimitBackend { get; set; } = 0;
    /// <summary>记住上次锁帧的游戏与帧率，该游戏再次运行时自动恢复锁帧。</summary>
    public bool LimitRemember { get; set; } = true;
    /// <summary>记忆的锁帧开关状态。</summary>
    public bool LimitEnabled { get; set; } = false;
    public string LimitExePath { get; set; } = "";
    public string LimitProcessName { get; set; } = "";

    public string FreezeHotkeyText => HotkeyText.Format(FreezeMods, FreezeKey);
    public string LimitHotkeyText => HotkeyText.Format(LimitMods, LimitKey);
}

internal static class HotkeyText
{
    public const uint MOD_ALT = 0x0001;
    public const uint MOD_CONTROL = 0x0002;
    public const uint MOD_SHIFT = 0x0004;
    public const uint MOD_WIN = 0x0008;

    public static string Format(uint mods, uint key)
    {
        var parts = new List<string>();
        if ((mods & MOD_CONTROL) != 0) parts.Add("Ctrl");
        if ((mods & MOD_ALT) != 0) parts.Add("Alt");
        if ((mods & MOD_SHIFT) != 0) parts.Add("Shift");
        if ((mods & MOD_WIN) != 0) parts.Add("Win");
        parts.Add(KeyName(key));
        return string.Join(" + ", parts);
    }

    private static string KeyName(uint vk)
    {
        if (vk >= 0x70 && vk <= 0x87) return "F" + (vk - 0x6F);
        if (vk >= 0x30 && vk <= 0x39) return ((char)vk).ToString();
        if (vk >= 0x41 && vk <= 0x5A) return ((char)vk).ToString();
        if (vk == 0x20) return "Space";
        if (vk == 0x0D) return "Enter";
        if (vk == 0x09) return "Tab";
        if (vk >= 0x60 && vk <= 0x69) return "Num" + (vk - 0x60);
        try { return ((System.Windows.Forms.Keys)vk).ToString(); } catch { return "0x" + vk.ToString("X2"); }
    }
}

internal static class Settings
{
    private static readonly JavaScriptSerializer Json = new JavaScriptSerializer();

    private static string Dir => AppPaths.DataDir;

    private static string FilePath => Path.Combine(Dir, "settings.json");

    public static AppSettings Load()
    {
        try
        {
            string p = AppPaths.FileInData("settings.json");
            if (!File.Exists(p)) return new AppSettings();
            var s = Json.Deserialize<AppSettings>(File.ReadAllText(p)) ?? new AppSettings();
            if (s.LimitFps < FrameLimitService.MinFps || s.LimitFps > FrameLimitService.MaxFps) s.LimitFps = 60;
            return s;
        }
        catch { return new AppSettings(); }
    }

    public static void Save(AppSettings settings)
    {
        try
        {
            Directory.CreateDirectory(Dir);
            File.WriteAllText(FilePath, Json.Serialize(settings));
        }
        catch { }
    }
}