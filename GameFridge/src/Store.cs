using System.Diagnostics;
using System.Text.Json;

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
}

internal static class Store
{
    private static string Dir => System.IO.Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "GameFridge");

    private static string FilePath => System.IO.Path.Combine(Dir, "frozen.json");

    public static List<FrozenRecord> Load()
    {
        try
        {
            if (!File.Exists(FilePath)) return new List<FrozenRecord>();
            var json = File.ReadAllText(FilePath);
            return JsonSerializer.Deserialize<List<FrozenRecord>>(json) ?? new List<FrozenRecord>();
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
            File.WriteAllText(FilePath, JsonSerializer.Serialize(records, new JsonSerializerOptions { WriteIndented = true }));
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
                using var p = Process.GetProcessById(rec.Pid);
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
            catch { }
        }
        return kept;
    }
}
