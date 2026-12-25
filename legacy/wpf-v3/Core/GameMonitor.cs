namespace GameToolbox;

/// <summary>
/// 游戏进程扫描 + 当前目标选择。原 GameFridge 的扫描/目标逻辑原样抽出来，
/// 供所有页面（总览 / 冰箱 / 锁帧）共用同一份「当前目标」。
/// </summary>
internal sealed class GameMonitor
{
    public static readonly HashSet<string> HiddenNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "system", "idle", "registry", "memcompression", "smss", "csrss", "wininit", "winlogon",
        "services", "lsass", "svchost", "dwm", "explorer", "fontdrvhost", "sihost", "taskhostw",
        "ctfmon", "conhost", "audiodg", "dllhost", "runtimebroker", "searchhost", "searchapp",
        "shellexperiencehost", "startmenuexperiencehost", "textinputhost", "applicationframehost",
        "lockapp", "widgets", "widgetservice", "systemsettings", "gamefridge", "gametoolbox",
        "backgroundtaskhost", "taskmgr", "cmd", "powershell", "pwsh", "windowsterminal", "openconsole"
    };

    public static readonly HashSet<string> NonGameNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "chrome", "msedge", "firefox", "opera", "brave", "vivaldi", "iexplore", "360chrome", "qqbrowser",
        "steam", "steamwebhelper", "epicgameslauncher", "eadesktop", "origin", "ubisoftconnect", "upc",
        "battlenet", "weixin", "wechat", "qq", "telegram", "discord", "kook", "yy", "dingtalk",
        "wemeet", "feishu", "lark", "notepad", "wordpad", "winword", "excel", "powerpnt", "wps", "et", "wpp",
        "code", "devenv", "notepad++", "everything", "7zfm", "winrar", "thunder", "baidunetdisk",
        "gamefridge", "gametoolbox", "halodeck", "armourycrate", "armourycratese", "acse", "myasus", "xbox", "xboxapp"
    };

    private readonly AppSettings _settings;
    private string _lastSig = "";

    public List<WindowEntry> Entries { get; private set; } = new();
    public FrozenRecord? Frozen { get; private set; }
    public int ManualPid { get; private set; }
    public int TargetPid { get; private set; }
    public WindowEntry? Target { get; private set; }

    public event Action? Changed;

    public GameMonitor(AppSettings settings)
    {
        _settings = settings;
    }

    public static bool IsLikelyGame(WindowEntry e)
    {
        if (e.Fullscreen) return true;
        if (NonGameNames.Contains(e.Name)) return false;
        return e.Ws >= 200L * 1024 * 1024;
    }

    private WindowEntry? FindLastTarget(List<WindowEntry> entries)
    {
        string lastName = _settings.LastTargetName ?? "";
        string lastPath = _settings.LastTargetPath ?? "";
        if (lastName.Length == 0 && lastPath.Length == 0) return null;

        WindowEntry? fallback = null;
        foreach (var e in entries)
        {
            if (lastPath.Length > 0 && string.Equals(e.ExePath, lastPath, StringComparison.OrdinalIgnoreCase)) return e;
            if (lastName.Length > 0 && string.Equals(e.Name, lastName, StringComparison.OrdinalIgnoreCase))
            {
                if (fallback == null) fallback = e;
            }
        }
        return fallback;
    }

    public void Refresh(bool force = false)
    {
        List<WindowEntry> entries;
        try { entries = Native.ScanGameWindows(HiddenNames); }
        catch { entries = new List<WindowEntry>(); }
        Entries = entries;

        FrozenRecord? frozen = null;
        try { frozen = Store.Prune(Store.Load()).FirstOrDefault(); } catch { }
        Frozen = frozen;

        if (ManualPid > 0 && !entries.Any(e => e.Pid == ManualPid))
            ManualPid = 0;

        if (frozen != null)
        {
            TargetPid = frozen.Pid;
        }
        else if (ManualPid > 0)
        {
            TargetPid = ManualPid;
        }
        else
        {
            WindowEntry? fg = entries.FirstOrDefault(e => e.IsForeground);
            if (fg != null && IsLikelyGame(fg))
            {
                TargetPid = fg.Pid;
            }
            else
            {
                WindowEntry? last = FindLastTarget(entries);
                if (last != null)
                {
                    TargetPid = last.Pid;
                }
                else
                {
                    WindowEntry? likely = entries.FirstOrDefault(IsLikelyGame);
                    if (likely == null && entries.Count > 0) likely = entries[0];
                    TargetPid = likely != null ? likely.Pid : 0;
                }
            }
        }

        Target = entries.FirstOrDefault(e => e.Pid == TargetPid);

        string sig = ComputeSignature();
        if (force || sig != _lastSig)
        {
            _lastSig = sig;
            Changed?.Invoke();
        }
    }

    private string ComputeSignature()
    {
        var sb = new System.Text.StringBuilder();
        sb.Append(TargetPid).Append('|').Append(ManualPid).Append('|')
          .Append(Frozen != null ? Frozen.Pid + ":" + Frozen.ReleasedRamMb : "-").Append('|');
        foreach (var e in Entries)
        {
            sb.Append(e.Pid).Append(',').Append(e.Name).Append(',').Append(e.Title).Append(',')
              .Append(e.Ws / (8L * 1024 * 1024)).Append(',')
              .Append(e.Fullscreen ? '1' : '0').Append(e.IsForeground ? '1' : '0').Append(';');
        }
        return sb.ToString();
    }

    public void SelectManual(int pid)
    {
        if (pid <= 0 || ManualPid == pid) return;
        ManualPid = pid;
        Refresh(true);
    }

    public void ClearManual()
    {
        if (ManualPid == 0) return;
        ManualPid = 0;
        Refresh(true);
    }

    public void RememberTarget(WindowEntry e)
    {
        _settings.LastTargetName = e.Name;
        _settings.LastTargetPath = e.ExePath;
        Settings.Save(_settings);
    }

    public static bool Matches(WindowEntry e, string filter)
    {
        if (filter.Length == 0) return true;
        if (e.Name.IndexOf(filter, StringComparison.OrdinalIgnoreCase) >= 0) return true;
        if (e.Title.IndexOf(filter, StringComparison.OrdinalIgnoreCase) >= 0) return true;
        return e.Pid.ToString().IndexOf(filter, StringComparison.OrdinalIgnoreCase) >= 0;
    }
}