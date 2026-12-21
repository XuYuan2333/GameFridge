using System.Diagnostics;
using System.Web.Script.Serialization;

namespace GameFridge;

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

internal static class Store
{
    private static readonly JavaScriptSerializer Json = new JavaScriptSerializer();

    private static string Dir
    {
        get
        {
            return System.IO.Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "GameFridge");
        }
    }

    private static string FilePath => System.IO.Path.Combine(Dir, "frozen.json");

    public static List<FrozenRecord> Load()
    {
        try
        {
            if (!File.Exists(FilePath)) return new List<FrozenRecord>();
            var json = File.ReadAllText(FilePath);
            var list = Json.Deserialize<List<FrozenRecord>>(json);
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
    /// <summary>MOD_ALT | MOD_CONTROL</summary>
    public uint Mods { get; set; } = 0x0001 | 0x0002;
    /// <summary>VK_F8</summary>
    public uint Key { get; set; } = 0x77;
    public bool FollowForeground { get; set; } = true;
    public string LastTargetName { get; set; } = "";
    public string LastTargetPath { get; set; } = "";

    public string DisplayText => HotkeyText.Format(Mods, Key);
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

    private static string Dir
    {
        get
        {
            return System.IO.Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "GameFridge");
        }
    }

    private static string FilePath => System.IO.Path.Combine(Dir, "settings.json");

    public static AppSettings Load()
    {
        try
        {
            if (!File.Exists(FilePath)) return new AppSettings();
            var json = File.ReadAllText(FilePath);
            return Json.Deserialize<AppSettings>(json) ?? new AppSettings();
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
