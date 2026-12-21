using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Runtime.InteropServices;
using System.Windows.Forms;

namespace GameFridge;

internal sealed class MainForm : Form
{
    private const int HOTKEY_ID = 0xA1;
    private const int WM_HOTKEY = 0x0312;
    private const int EM_SETCUEBANNER = 0x1501;

    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool RegisterHotKey(nint hWnd, int id, uint fsModifiers, uint vk);

    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool UnregisterHotKey(nint hWnd, int id);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern nint SendMessage(nint hWnd, int msg, nint wParam, string lParam);

    [DllImport("user32.dll", EntryPoint = "GetDpiForSystem")]
    private static extern uint GetDpiForSystem();

    /// <summary>不出现在候选列表里的系统/外壳进程名。</summary>
    private static readonly HashSet<string> HiddenNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "system", "idle", "registry", "memcompression", "smss", "csrss", "wininit", "winlogon",
        "services", "lsass", "svchost", "dwm", "explorer", "fontdrvhost", "sihost", "taskhostw",
        "ctfmon", "conhost", "audiodg", "dllhost", "runtimebroker", "searchhost", "searchapp",
        "shellexperiencehost", "startmenuexperiencehost", "textinputhost", "applicationframehost",
        "lockapp", "widgets", "widgetservice", "systemsettings", "gamefridge", "backgroundtaskhost",
        "taskmgr", "cmd", "powershell", "pwsh", "windowsterminal", "openconsole"
    };

    /// <summary>常见“不是游戏”的进程名：自动识别时不优先选它们。</summary>
    private static readonly HashSet<string> NonGameNames = new(StringComparer.OrdinalIgnoreCase)
    {
        "chrome", "msedge", "firefox", "opera", "brave", "vivaldi", "iexplore", "360chrome", "qqbrowser",
        "steam", "steamwebhelper", "epicgameslauncher", "eadesktop", "origin", "ubisoftconnect", "upc",
        "battlenet", "weixin", "wechat", "qq", "telegram", "discord", "kook", "yy", "dingtalk",
        "wemeet", "feishu", "lark", "notepad", "wordpad", "winword", "excel", "powerpnt", "wps", "et", "wpp",
        "code", "devenv", "notepad++", "everything", "7zfm", "winrar", "thunder", "baidunetdisk",
        "gamefridge", "halodeck", "armourycrate", "armourycratese", "acse", "myasus", "xbox", "xboxapp"
    };

    // ---- DPI / 字体 ----
    private float _scale = 1f;
    private float _dpiScale = 1f;
    private float _fontRatio = 1f;
    private Font _fHeader = null!;
    private Font _fName = null!;
    private Font _fBadge = null!;
    private Font _fMeta = null!;
    private Font _fPath = null!;
    private Font _fButton = null!;
    private Font _fSection = null!;
    private Font _fRowTitle = null!;
    private Font _fRowSub = null!;
    private Font _fRowChip = null!;
    private Font _fSmall = null!;
    private Font _fStatus = null!;

    // ---- 状态 ----
    private readonly AppSettings _settings;
    private readonly Icon _appIcon;
    private readonly bool _startMinimized;

    private List<WindowEntry> _entries = new List<WindowEntry>();
    private int _manualPid;          // 非 0 = 用户手动固定了这个进程
    private int _targetPid;          // 当前卡片显示的进程
    private bool _busy;              // 正在冻结/解冻
    private bool _recording;         // 正在录制热键
    private bool _hotkeyOk;
    private bool _quitRequested;
    private bool _suppressListEvents;
    private bool _uiReady;
    private string _lastListSig = "";
    private DateTime _statusExpire = DateTime.MinValue;

    // ---- 控件 ----
    private readonly System.Windows.Forms.Timer _scanTimer = new System.Windows.Forms.Timer();
    private readonly GamepadPoller _pad = new GamepadPoller();
    private readonly NotifyIcon _tray = new NotifyIcon();
    private readonly ContextMenuStrip _trayMenu = new ContextMenuStrip();

    private readonly Label _lblTitle = new Label();
    private readonly RoundButton _btnHide = new RoundButton();
    private readonly RoundPanel _card = new RoundPanel();
    private readonly PictureBox _picIcon = new PictureBox();
    private readonly Label _lblName = new Label();
    private readonly Label _lblBadge = new Label();
    private readonly Label _lblMeta = new Label();
    private readonly Label _lblPath = new Label();
    private readonly RoundButton _btnToggle = new RoundButton();
    private readonly Label _lblListTitle = new Label();
    private readonly RoundButton _btnRefresh = new RoundButton();
    private readonly TextBox _txtSearch = new TextBox();
    private readonly RoundPanel _listFrame = new RoundPanel();
    private readonly FlickerFreeListBox _lst = new FlickerFreeListBox();
    private readonly Label _lblEmpty = new Label();
    private readonly Label _lblStatus = new Label();
    private readonly Label _lblHotkey = new Label();
    private readonly RoundButton _btnRecord = new RoundButton();
    private readonly Label _lblPadHint = new Label();

    public MainForm(bool startMinimized)
    {
        _startMinimized = startMinimized;
        _settings = Settings.Load();
        ComputeScale();
        _appIcon = CreateAppIcon();

        BuildUi();
        InitTray();

        _scanTimer.Interval = 700;
        _scanTimer.Tick += (_, __) => { if (!_busy) ScanAndRefresh(); };
        _scanTimer.Start();

        _pad.Pressed += OnPadPressed;

        ScanAndRefresh();
    }

    // ------------------------------------------------------------------ 基础工具

    private static float DetectDpiScale()
    {
        try
        {
            uint sysDpi = GetDpiForSystem();
            if (sysDpi >= 96) return Math.Min(sysDpi / 96f, 3.5f);
        }
        catch { }
        try
        {
            using (var g = Graphics.FromHwnd(IntPtr.Zero))
            {
                float dpi = g.DpiX;
                if (dpi >= 96f) return Math.Min(dpi / 96f, 3.5f);
            }
        }
        catch { }
        return 1f;
    }

    /// <summary>
    /// 布局缩放 = min(系统 DPI 缩放, 屏幕放得下的缩放)。
    /// 掌机常见 6~7 寸 1280x720/150% 这类"逻辑分辨率很小"的屏幕，按 DPI 直接放大窗口会超出屏幕，
    /// 所以要再按可用工作区裁一次；字体按同样比例反向换算，保证整体比例一致不会挤爆。
    /// </summary>
    private void ComputeScale()
    {
        _dpiScale = DetectDpiScale();
        float fit = 1f;
        try
        {
            Rectangle wa = Screen.PrimaryScreen.WorkingArea;
            float fw = (wa.Width - 16) / 644f;
            float fh = (wa.Height - 16) / 642f;
            fit = Math.Min(fw, fh);
            if (fit < 0.6f) fit = 0.6f;
            if (fit > 3.5f) fit = 3.5f;
        }
        catch { fit = 1f; }
        _scale = Math.Min(_dpiScale, fit);
        _fontRatio = _dpiScale > 0.01f ? _scale / _dpiScale : 1f;
    }

    private int S(int v) { return (int)Math.Round(v * _scale); }

    private Font F(float pt, FontStyle style) { return new Font("Microsoft YaHei UI", Math.Max(6f, pt * _fontRatio), style); }

    private static string FormatBytes(long bytes)
    {
        if (bytes <= 0) return "0 MB";
        double mb = bytes / 1048576.0;
        if (mb >= 1024) return (mb / 1024.0).ToString("0.00") + " GB";
        if (mb >= 100) return mb.ToString("0") + " MB";
        return mb.ToString("0.0") + " MB";
    }

    private static Icon CreateAppIcon()
    {
        try
        {
            using (var bmp = new Bitmap(32, 32))
            {
                using (var g = Graphics.FromImage(bmp))
                {
                    g.SmoothingMode = SmoothingMode.AntiAlias;
                    using (var bg = new SolidBrush(Theme.Accent))
                        g.FillEllipse(bg, 0, 0, 31, 31);
                    using (var pen = new Pen(Color.White, 2.2f))
                    {
                        pen.StartCap = LineCap.Round;
                        pen.EndCap = LineCap.Round;
                        float cx = 15.5f, cy = 15.5f;
                        for (int i = 0; i < 3; i++)
                        {
                            double a = Math.PI / 2 + i * Math.PI / 3;
                            float dx = (float)Math.Cos(a) * 9f;
                            float dy = (float)Math.Sin(a) * 9f;
                            g.DrawLine(pen, cx - dx, cy - dy, cx + dx, cy + dy);
                            double a2 = a + Math.PI / 4;
                            float bx = (float)Math.Cos(a2) * 5f;
                            float by = (float)Math.Sin(a2) * 5f;
                            float ex = cx + dx * 0.62f;
                            float ey = cy + dy * 0.62f;
                            g.DrawLine(pen, ex, ey, ex + bx, ey + by);
                            g.DrawLine(pen, ex, ey, ex - bx, ey - by);
                        }
                    }
                }
                IntPtr h = bmp.GetHicon();
                return Icon.FromHandle(h);
            }
        }
        catch
        {
            return SystemIcons.Application;
        }
    }

    // ------------------------------------------------------------------ 界面搭建

    private void BuildUi()
    {
        AutoScaleMode = AutoScaleMode.None;
        Text = "GameFridge 游戏冰箱";
        BackColor = Theme.Bg;
        ForeColor = Theme.TextMain;
        Font = F(9f, FontStyle.Regular);
        ClientSize = new Size(S(620), S(598));
        MinimumSize = new Size(S(560), S(540));
        StartPosition = FormStartPosition.CenterScreen;
        FormBorderStyle = FormBorderStyle.Sizable;
        MaximizeBox = false;
        KeyPreview = true;
        Icon = _appIcon;
        DoubleBuffered = true;

        _fHeader = F(13.5f, FontStyle.Bold);
        _fName = F(13.5f, FontStyle.Bold);
        _fBadge = F(8.5f, FontStyle.Bold);
        _fMeta = F(9.5f, FontStyle.Regular);
        _fPath = F(8.5f, FontStyle.Regular);
        _fButton = F(15f, FontStyle.Bold);
        _fSection = F(9.5f, FontStyle.Regular);
        _fRowTitle = F(10.5f, FontStyle.Bold);
        _fRowSub = F(8.5f, FontStyle.Regular);
        _fRowChip = F(8f, FontStyle.Bold);
        _fSmall = F(9f, FontStyle.Regular);
        _fStatus = F(9f, FontStyle.Regular);

        // ---- 顶栏 ----
        _lblTitle.Text = "游戏冰箱";
        _lblTitle.Font = _fHeader;
        _lblTitle.ForeColor = Theme.TextMain;
        _lblTitle.BackColor = Theme.Bg;
        _lblTitle.TextAlign = ContentAlignment.MiddleLeft;
        _lblTitle.Bounds = new Rectangle(S(18), S(8), S(300), S(36));

        _btnHide.Text = "收起";
        _btnHide.Font = _fSmall;
        _btnHide.Fill = Theme.Card;
        _btnHide.FillHover = Theme.CardHover;
        _btnHide.BorderColor = Theme.Border;
        _btnHide.Radius = S(8);
        _btnHide.Bounds = new Rectangle(S(538), S(10), S(66), S(30));
        _btnHide.Anchor = AnchorStyles.Top | AnchorStyles.Right;
        _btnHide.Click += (_, __) => HideToTray(false);

        // ---- 当前目标卡片 ----
        _card.Fill = Theme.Card;
        _card.BorderColor = Theme.Border;
        _card.Radius = S(14);
        _card.Bounds = new Rectangle(S(16), S(50), S(588), S(122));
        _card.Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right;

        _picIcon.Bounds = new Rectangle(S(18), S(26), S(68), S(68));
        _picIcon.SizeMode = PictureBoxSizeMode.Zoom;
        _picIcon.BackColor = Theme.Card;

        _lblName.Font = _fName;
        _lblName.ForeColor = Theme.TextMain;
        _lblName.BackColor = Theme.Card;
        _lblName.AutoEllipsis = true;
        _lblName.TextAlign = ContentAlignment.MiddleLeft;
        _lblName.Bounds = new Rectangle(S(100), S(12), S(380), S(34));

        _lblBadge.Font = _fBadge;
        _lblBadge.BackColor = Theme.ChipBlueBg;
        _lblBadge.ForeColor = Theme.ChipBlueFg;
        _lblBadge.TextAlign = ContentAlignment.MiddleCenter;
        _lblBadge.Visible = false;

        _lblMeta.Font = _fMeta;
        _lblMeta.ForeColor = Theme.TextSub;
        _lblMeta.BackColor = Theme.Card;
        _lblMeta.AutoEllipsis = true;
        _lblMeta.TextAlign = ContentAlignment.MiddleLeft;
        _lblMeta.Bounds = new Rectangle(S(100), S(48), S(474), S(24));

        _lblPath.Font = _fPath;
        _lblPath.ForeColor = Color.FromArgb(0x6F, 0x79, 0x89);
        _lblPath.BackColor = Theme.Card;
        _lblPath.AutoEllipsis = true;
        _lblPath.TextAlign = ContentAlignment.MiddleLeft;
        _lblPath.Bounds = new Rectangle(S(100), S(74), S(474), S(22));

        _card.Controls.Add(_picIcon);
        _card.Controls.Add(_lblName);
        _card.Controls.Add(_lblBadge);
        _card.Controls.Add(_lblMeta);
        _card.Controls.Add(_lblPath);

        // ---- 大按钮：冻结 / 解冻 ----
        _btnToggle.Font = _fButton;
        _btnToggle.ForeColor = Color.White;
        _btnToggle.Fill = Theme.Accent;
        _btnToggle.FillHover = Theme.AccentHover;
        _btnToggle.BorderColor = Color.Transparent;
        _btnToggle.Radius = S(14);
        _btnToggle.Bounds = new Rectangle(S(16), S(184), S(588), S(80));
        _btnToggle.Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right;
        _btnToggle.Click += (_, __) => ToggleFridge();

        // ---- 列表标题 / 刷新 ----
        _lblListTitle.Text = "可冻结的进程（点一行或按上下键选择）";
        _lblListTitle.Font = _fSection;
        _lblListTitle.ForeColor = Theme.TextSub;
        _lblListTitle.BackColor = Theme.Bg;
        _lblListTitle.TextAlign = ContentAlignment.MiddleLeft;
        _lblListTitle.Bounds = new Rectangle(S(20), S(274), S(480), S(24));

        _btnRefresh.Text = "刷新";
        _btnRefresh.Font = _fSmall;
        _btnRefresh.Fill = Theme.Card;
        _btnRefresh.FillHover = Theme.CardHover;
        _btnRefresh.BorderColor = Theme.Border;
        _btnRefresh.Radius = S(8);
        _btnRefresh.Bounds = new Rectangle(S(520), S(270), S(84), S(32));
        _btnRefresh.Anchor = AnchorStyles.Top | AnchorStyles.Right;
        _btnRefresh.Click += (_, __) => RefreshNow();

        // ---- 搜索框 ----
        _txtSearch.BackColor = Theme.InputBg;
        _txtSearch.ForeColor = Theme.TextMain;
        _txtSearch.BorderStyle = BorderStyle.FixedSingle;
        _txtSearch.Font = _fMeta;
        _txtSearch.Bounds = new Rectangle(S(16), S(308), S(588), S(34));
        _txtSearch.Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right;
        _txtSearch.TextChanged += (_, __) => RebuildList();
        _txtSearch.HandleCreated += (_, __) =>
        {
            try { SendMessage(_txtSearch.Handle, EM_SETCUEBANNER, (nint)1, "搜索进程名 / 窗口标题 / PID"); } catch { }
        };

        // ---- 进程列表 ----
        _listFrame.Fill = Theme.Card;
        _listFrame.BorderColor = Theme.Border;
        _listFrame.Radius = S(10);
        _listFrame.Bounds = new Rectangle(S(16), S(352), S(588), S(180));
        _listFrame.Anchor = AnchorStyles.Top | AnchorStyles.Bottom | AnchorStyles.Left | AnchorStyles.Right;

        _lst.BorderStyle = BorderStyle.None;
        _lst.BackColor = Theme.Card;
        _lst.ForeColor = Theme.TextMain;
        _lst.DrawMode = DrawMode.OwnerDrawFixed;
        _lst.ItemHeight = S(60);
        _lst.Bounds = new Rectangle(S(4), S(4), S(580), S(172));
        _lst.Anchor = AnchorStyles.Top | AnchorStyles.Bottom | AnchorStyles.Left | AnchorStyles.Right;
        _lst.DrawItem += DrawRow;
        _lst.SelectedIndexChanged += OnListSelectionChanged;
        _lst.DoubleClick += (_, __) => { if (!_busy) ToggleFridge(); };
        _lst.GotFocus += (_, __) => { _lst.Invalidate(); _lastListSig = ""; };
        _lst.LostFocus += (_, __) => { _lst.Invalidate(); _lastListSig = ""; };

        _lblEmpty.BackColor = Theme.Card;
        _lblEmpty.ForeColor = Theme.TextSub;
        _lblEmpty.Font = _fMeta;
        _lblEmpty.TextAlign = ContentAlignment.MiddleCenter;
        _lblEmpty.Bounds = _lst.Bounds;
        _lblEmpty.Anchor = AnchorStyles.Top | AnchorStyles.Bottom | AnchorStyles.Left | AnchorStyles.Right;
        _lblEmpty.Visible = false;

        _listFrame.Controls.Add(_lst);
        _listFrame.Controls.Add(_lblEmpty);
        _lblEmpty.BringToFront();

        // ---- 底部 ----
        _lblStatus.Font = _fStatus;
        _lblStatus.ForeColor = Theme.TextSub;
        _lblStatus.BackColor = Theme.Bg;
        _lblStatus.AutoEllipsis = true;
        _lblStatus.TextAlign = ContentAlignment.MiddleLeft;
        _lblStatus.Bounds = new Rectangle(S(20), S(540), S(580), S(22));
        _lblStatus.Anchor = AnchorStyles.Bottom | AnchorStyles.Left | AnchorStyles.Right;

        _lblHotkey.Font = _fSmall;
        _lblHotkey.ForeColor = Theme.TextMain;
        _lblHotkey.BackColor = Theme.Bg;
        _lblHotkey.TextAlign = ContentAlignment.MiddleLeft;
        _lblHotkey.Bounds = new Rectangle(S(20), S(564), S(205), S(26));
        _lblHotkey.Anchor = AnchorStyles.Bottom | AnchorStyles.Left;

        _btnRecord.Text = "改热键";
        _btnRecord.Font = _fSmall;
        _btnRecord.Fill = Theme.Card;
        _btnRecord.FillHover = Theme.CardHover;
        _btnRecord.BorderColor = Theme.Border;
        _btnRecord.Radius = S(8);
        _btnRecord.Bounds = new Rectangle(S(232), S(562), S(82), S(30));
        _btnRecord.Anchor = AnchorStyles.Bottom | AnchorStyles.Left;
        _btnRecord.Click += (_, __) => ToggleRecord();

        _lblPadHint.Text = "手柄: A 冻结/解冻 · B 隐藏\r\nX 刷新 · Y 恢复自动识别";
        _lblPadHint.Font = _fRowSub;
        _lblPadHint.ForeColor = Theme.TextSub;
        _lblPadHint.BackColor = Theme.Bg;
        _lblPadHint.TextAlign = ContentAlignment.MiddleRight;
        _lblPadHint.Bounds = new Rectangle(S(330), S(546), S(274), S(44));
        _lblPadHint.Anchor = AnchorStyles.Bottom | AnchorStyles.Right;

        Controls.AddRange(new Control[]
        {
            _lblTitle, _btnHide, _card, _btnToggle, _lblListTitle, _btnRefresh,
            _txtSearch, _listFrame, _lblStatus, _lblHotkey, _btnRecord, _lblPadHint
        });

        Resize += (_, __) => { if (_uiReady) UpdateCardOnly(); };

        _uiReady = true;
    }

    private void InitTray()
    {
        _trayMenu.Items.Add("显示窗口", null, (_, __) => ShowFromTray());
        _trayMenu.Items.Add(new ToolStripSeparator());
        _trayMenu.Items.Add("冻结 / 解冻", null, (_, __) => ToggleFromHotkey());
        _trayMenu.Items.Add(new ToolStripSeparator());
        _trayMenu.Items.Add("退出", null, (_, __) => ExitApp());

        _tray.Icon = _appIcon;
        _tray.Text = "GameFridge 游戏冰箱";
        _tray.ContextMenuStrip = _trayMenu;
        _tray.Visible = true;
        _tray.MouseClick += (_, e) => { if (e.Button == MouseButtons.Left) ShowFromTray(); };
        _tray.DoubleClick += (_, __) => ShowFromTray();
    }

    // ------------------------------------------------------------------ 生命周期

    protected override void OnShown(EventArgs e)
    {
        base.OnShown(e);
        ApplyHotkey();
        if (_startMinimized) HideToTray(true);
        else ScanAndRefresh();
    }

    protected override void OnActivated(EventArgs e)
    {
        base.OnActivated(e);
        _pad.Active = true;
    }

    protected override void OnDeactivate(EventArgs e)
    {
        base.OnDeactivate(e);
        _pad.Active = false;
    }

    protected override void OnVisibleChanged(EventArgs e)
    {
        base.OnVisibleChanged(e);
        _scanTimer.Interval = Visible ? 700 : 1500;
        if (!Visible) _pad.Active = false;
    }

    protected override void OnFormClosing(FormClosingEventArgs e)
    {
        if (e.CloseReason == CloseReason.UserClosing && !_quitRequested)
        {
            e.Cancel = true;
            HideToTray(false);
            return;
        }

        try { _scanTimer.Stop(); } catch { }
        try { UnregisterHotKey(Handle, HOTKEY_ID); } catch { }
        try { _pad.Dispose(); } catch { }
        try { _tray.Visible = false; _tray.Dispose(); } catch { }
        try { Fridge.ThawAll(); } catch { }
        base.OnFormClosing(e);
    }

    private void ExitApp()
    {
        _quitRequested = true;
        Close();
    }

    private void HideToTray(bool silent)
    {
        if (_recording) CancelRecord();
        ShowInTaskbar = false;
        Hide();
        if (!silent)
        {
            try
            {
                _tray.ShowBalloonTip(2000, "GameFridge",
                    "已收起到托盘。按 " + _settings.DisplayText + " 仍可冻结 / 解冻。", ToolTipIcon.Info);
            }
            catch { }
        }
    }

    private void ShowFromTray()
    {
        ShowInTaskbar = true;
        Show();
        if (WindowState == FormWindowState.Minimized) WindowState = FormWindowState.Normal;
        Activate();
        BringToFront();
        ScanAndRefresh();
    }

    // ------------------------------------------------------------------ 热键

    private void ApplyHotkey()
    {
        if (!IsHandleCreated) return;
        try { UnregisterHotKey(Handle, HOTKEY_ID); } catch { }
        bool ok = false;
        try { ok = RegisterHotKey(Handle, HOTKEY_ID, _settings.Mods, _settings.Key); } catch { }
        _hotkeyOk = ok;
        _lblHotkey.Text = "热键  " + _settings.DisplayText;
        _lblHotkey.ForeColor = ok ? Theme.TextMain : Theme.Danger;
        if (!ok) SetStatus("热键 " + _settings.DisplayText + " 注册失败（可能被其它程序占用），点「改热键」更换", true, 8000);
    }

    private void ToggleRecord()
    {
        if (_recording) { CancelRecord(); return; }
        _recording = true;
        try { UnregisterHotKey(Handle, HOTKEY_ID); } catch { }
        _hotkeyOk = false;
        _btnRecord.Text = "按键中…";
        SetStatus("请按下新组合键（必须含 Ctrl / Alt / Shift），Esc 取消", false, 0);
    }

    private void CancelRecord()
    {
        _recording = false;
        _btnRecord.Text = "改热键";
        ApplyHotkey();
        SetStatus("已取消修改热键", false, 2000);
    }

    protected override bool ProcessCmdKey(ref Message msg, Keys keyData)
    {
        if (_recording)
        {
            Keys k = keyData & Keys.KeyCode;
            Keys m = keyData & Keys.Modifiers;

            if (k == Keys.Escape && m == Keys.None)
            {
                CancelRecord();
                return true;
            }
            if (k == Keys.ControlKey || k == Keys.Menu || k == Keys.ShiftKey || k == Keys.LWin || k == Keys.RWin)
                return true;
            if (m == Keys.None)
            {
                SetStatus("热键必须包含至少一个修饰键（Ctrl / Alt / Shift）", true, 3000);
                return true;
            }

            uint mods = 0;
            if ((m & Keys.Control) != 0) mods |= HotkeyText.MOD_CONTROL;
            if ((m & Keys.Alt) != 0) mods |= HotkeyText.MOD_ALT;
            if ((m & Keys.Shift) != 0) mods |= HotkeyText.MOD_SHIFT;

            _settings.Mods = mods;
            _settings.Key = (uint)k;
            Settings.Save(_settings);
            _recording = false;
            _btnRecord.Text = "改热键";
            ApplyHotkey();
            SetStatus("热键已改为 " + _settings.DisplayText, false, 3000);
            return true;
        }

        Keys key = keyData & Keys.KeyCode;
        Keys mods2 = keyData & Keys.Modifiers;
        if (mods2 == Keys.None)
        {
            if (key == Keys.Up && !_txtSearch.Focused) { MoveSelection(-1); return true; }
            if (key == Keys.Down && !_txtSearch.Focused) { MoveSelection(1); return true; }
            if (key == Keys.Enter)
            {
                if (_txtSearch.Focused) { _lst.Focus(); return true; }
                if (ActiveControl is Button) return base.ProcessCmdKey(ref msg, keyData);
                if (!_busy) { ToggleFridge(); return true; }
            }
            if (key == Keys.Escape)
            {
                if (_txtSearch.Focused && _txtSearch.Text.Length > 0)
                {
                    _txtSearch.Text = "";
                    return true;
                }
                HideToTray(false);
                return true;
            }
            if (key == Keys.F5) { RefreshNow(); return true; }
        }

        return base.ProcessCmdKey(ref msg, keyData);
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == WM_HOTKEY && (int)m.WParam == HOTKEY_ID && !_recording)
        {
            ToggleFromHotkey();
            return;
        }
        base.WndProc(ref m);
    }

    private void ToggleFromHotkey()
    {
        if (_busy) return;
        FrozenRecord? rec = null;
        try { rec = Store.Prune(Store.Load()).FirstOrDefault(); } catch { }
        if (rec == null) ScanAndRefresh();
        ToggleFridge();
    }

    // ------------------------------------------------------------------ 手柄

    private void OnPadPressed(PadButton b)
    {
        if (InvokeRequired)
        {
            try { BeginInvoke(new Action<PadButton>(OnPadPressed), b); } catch { }
            return;
        }

        switch (b)
        {
            case PadButton.Up: MoveSelection(-1); break;
            case PadButton.Down: MoveSelection(1); break;
            case PadButton.A: if (!_busy) ToggleFridge(); break;
            case PadButton.B: HideToTray(false); break;
            case PadButton.X: RefreshNow(); break;
            case PadButton.Y: ClearManualPick(); break;
            case PadButton.Start: HideToTray(false); break;
            case PadButton.Back: HideToTray(false); break;
        }
    }

    private void ClearManualPick()
    {
        _manualPid = 0;
        ScanAndRefresh();
        SetStatus("已恢复自动识别（优先选当前前台的游戏）", false, 2500);
    }

    // ------------------------------------------------------------------ 扫描与目标选择

    private static bool IsLikelyGame(WindowEntry e)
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

    private void ScanAndRefresh()
    {
        List<WindowEntry> entries;
        try { entries = Native.ScanGameWindows(HiddenNames); }
        catch { entries = new List<WindowEntry>(); }
        _entries = entries;

        FrozenRecord? frozen = null;
        try { frozen = Store.Prune(Store.Load()).FirstOrDefault(); } catch { }

        if (_manualPid > 0 && !entries.Any(e => e.Pid == _manualPid))
            _manualPid = 0;

        if (frozen != null)
        {
            _targetPid = frozen.Pid;
        }
        else if (_manualPid > 0)
        {
            _targetPid = _manualPid;
        }
        else
        {
            WindowEntry? fg = entries.FirstOrDefault(e => e.IsForeground);
            if (fg != null && IsLikelyGame(fg))
            {
                _targetPid = fg.Pid;
            }
            else
            {
                WindowEntry? last = FindLastTarget(entries);
                if (last != null) _targetPid = last.Pid;
                else
                {
                    WindowEntry? likely = entries.FirstOrDefault(IsLikelyGame);
                    if (likely == null && entries.Count > 0) likely = entries[0];
                    _targetPid = likely != null ? likely.Pid : 0;
                }
            }
        }

        RebuildList();
        UpdateCard(entries, frozen);

        if (DateTime.UtcNow >= _statusExpire)
        {
            string defaultStatus = "就绪 · 可冻结进程 " + entries.Count + " 个";
            if (!_hotkeyOk && IsHandleCreated) defaultStatus += " · 热键未注册";
            _lblStatus.Text = defaultStatus;
            _lblStatus.ForeColor = Theme.TextSub;
        }
    }

    private static bool Matches(WindowEntry e, string filter)
    {
        if (filter.Length == 0) return true;
        if (e.Name.IndexOf(filter, StringComparison.OrdinalIgnoreCase) >= 0) return true;
        if (e.Title.IndexOf(filter, StringComparison.OrdinalIgnoreCase) >= 0) return true;
        if (e.Pid.ToString().IndexOf(filter, StringComparison.OrdinalIgnoreCase) >= 0) return true;
        return false;
    }

    private string ComputeListSignature(List<WindowEntry> shown)
    {
        var sb = new System.Text.StringBuilder();
        sb.Append(_targetPid).Append('|').Append(_lst.Focused ? '1' : '0').Append('|');
        foreach (var e in shown)
        {
            sb.Append(e.Pid).Append(',').Append(e.Name).Append(',').Append(e.Title).Append(',')
              .Append(e.Ws / (8L * 1024 * 1024)).Append(',')
              .Append(e.Fullscreen ? '1' : '0').Append(e.IsForeground ? '1' : '0').Append(';');
        }
        return sb.ToString();
    }

    private void RebuildList()
    {
        string filter = _txtSearch.Text.Trim();
        var shown = new List<WindowEntry>();
        foreach (var e in _entries) if (Matches(e, filter)) shown.Add(e);

        string sig = ComputeListSignature(shown);
        if (sig == _lastListSig)
        {
            _lblEmpty.Visible = shown.Count == 0;
            return;
        }
        _lastListSig = sig;

        int top = -1;
        try { top = _lst.TopIndex; } catch { }

        _suppressListEvents = true;
        int selIndex = -1;
        _lst.BeginUpdate();
        try
        {
            _lst.Items.Clear();
            for (int i = 0; i < shown.Count; i++)
            {
                _lst.Items.Add(shown[i]);
                if (shown[i].Pid == _targetPid) selIndex = i;
            }
            _lst.SelectedIndex = selIndex;
        }
        finally
        {
            _lst.EndUpdate();
        }

        try
        {
            if (shown.Count == 0)
            {
                _lst.TopIndex = 0;
            }
            else
            {
                int itemH = Math.Max(1, _lst.ItemHeight);
                int visible = Math.Max(1, (_lst.ClientSize.Height + itemH - 1) / itemH);
                int newTop = Math.Max(0, Math.Min(top < 0 ? 0 : top, shown.Count - 1));
                if (selIndex >= 0)
                {
                    if (selIndex < newTop) newTop = selIndex;
                    if (selIndex >= newTop + visible) newTop = selIndex - visible + 1;
                }
                newTop = Math.Max(0, Math.Min(newTop, Math.Max(0, shown.Count - visible)));
                _lst.TopIndex = newTop;
            }
        }
        catch { }
        _suppressListEvents = false;

        _lblEmpty.Visible = shown.Count == 0;
        _lblEmpty.Text = _entries.Count == 0
            ? "没有发现可冻结的窗口进程\r\n请先启动游戏，再点右上角「刷新」"
            : "没有匹配的进程\r\n请修改搜索关键字";
    }

    private void OnListSelectionChanged(object? sender, EventArgs e)
    {
        if (_suppressListEvents) return;
        if (_lst.SelectedItem is WindowEntry item)
        {
            if (item.Pid != _manualPid || _targetPid != item.Pid)
            {
                _manualPid = item.Pid;
                _targetPid = item.Pid;
                string title = string.IsNullOrWhiteSpace(item.Title) ? item.Name : item.Title;
                try
                {
                    BeginInvoke(new Action(() =>
                    {
                        ScanAndRefresh();
                        SetStatus("已选定「" + title + "」（按 Y 恢复自动识别）", false, 2500);
                    }));
                }
                catch { }
            }
        }
    }

    private void MoveSelection(int delta)
    {
        int count = _lst.Items.Count;
        if (count == 0) return;
        int cur = _lst.SelectedIndex;
        int next;
        if (cur < 0) next = delta > 0 ? 0 : count - 1;
        else next = Math.Max(0, Math.Min(count - 1, cur + delta));
        if (next == cur) return;
        _lst.SelectedIndex = next;
    }

    // ------------------------------------------------------------------ 界面刷新

    private void RefreshNow()
    {
        ScanAndRefresh();
        SetStatus("已刷新", false, 1500);
    }

    private void SetStatus(string text, bool error, int holdMs)
    {
        _lblStatus.Text = text;
        _lblStatus.ForeColor = error ? Theme.Danger : Theme.TextSub;
        _statusExpire = holdMs <= 0 ? DateTime.MaxValue : DateTime.UtcNow.AddMilliseconds(holdMs);
    }

    private void SetBadge(string text, Color bg, Color fg, bool visible)
    {
        if (!visible)
        {
            _lblBadge.Visible = false;
            return;
        }
        var sz = TextRenderer.MeasureText(text, _fBadge);
        int w = sz.Width + S(16);
        int h = S(24);
        _lblBadge.Text = text;
        _lblBadge.BackColor = bg;
        _lblBadge.ForeColor = fg;
        _lblBadge.Bounds = new Rectangle(_card.ClientSize.Width - w - S(12), S(14), w, h);
        _lblBadge.Visible = true;
    }

    private void UpdateCardOnly()
    {
        FrozenRecord? frozen = null;
        try { frozen = Store.Prune(Store.Load()).FirstOrDefault(); } catch { }
        UpdateCard(_entries, frozen);
    }

    private void UpdateCard(List<WindowEntry> entries, FrozenRecord? frozen)
    {
        if (!_uiReady) return;

        if (frozen != null)
        {
            WindowEntry? live = entries.FirstOrDefault(e => e.Pid == frozen.Pid);
            string path = frozen.ExePath ?? "";
            if (path.Length == 0 && live != null) path = live.ExePath;

            _lblName.Text = string.IsNullOrWhiteSpace(frozen.DisplayName) ? frozen.ProcessName : frozen.DisplayName;
            int mins = (int)Math.Max(0, (DateTime.UtcNow - frozen.FrozenAtUtc).TotalMinutes);
            long ws = 0;
            try { using (var pr = Process.GetProcessById(frozen.Pid)) { ws = pr.WorkingSet64; } } catch { }
            _lblMeta.Text = "PID " + frozen.Pid + "  ·  当前工作集 " + FormatBytes(ws) +
                            "  ·  已冻结 " + mins + " 分钟  ·  已释放 " + frozen.ReleasedRamMb + " MB";
            _lblPath.Text = path.Length > 0 ? path : "（进程已退出或路径不可读）";
            _picIcon.Image = Icons.Get(path, S(68));
            SetBadge("已冻结", Theme.ChipBlueBg, Theme.ChipBlueFg, true);

            _btnToggle.Text = _busy ? "正在解冻…" : "解冻并恢复";
            _btnToggle.Fill = Theme.Green;
            _btnToggle.FillHover = Theme.GreenHover;
            _btnToggle.Enabled = !_busy;
            return;
        }

        _btnToggle.Text = _busy ? "正在冻结…" : "冻结游戏";
        _btnToggle.Fill = Theme.Accent;
        _btnToggle.FillHover = Theme.AccentHover;
        _btnToggle.Enabled = !_busy && _targetPid > 0;

        WindowEntry? target = entries.FirstOrDefault(e => e.Pid == _targetPid);
        if (target == null)
        {
            _lblName.Text = "未检测到游戏进程";
            _lblMeta.Text = "请先启动游戏，或在下方列表中点击选择进程";
            _lblPath.Text = "";
            _picIcon.Image = null;
            SetBadge("", Theme.ChipBlueBg, Theme.ChipBlueFg, false);
            return;
        }

        _lblName.Text = string.IsNullOrWhiteSpace(target.Title) ? target.Name : target.Title;
        _lblMeta.Text = "PID " + target.Pid + "  ·  工作集 " + FormatBytes(target.Ws) +
                        (target.Fullscreen ? "  ·  全屏" : "  ·  窗口") +
                        (target.IsForeground ? "  ·  当前前台" : "  ·  后台");
        _lblPath.Text = target.ExePath;
        _picIcon.Image = Icons.Get(target.ExePath, S(68));

        if (_manualPid == target.Pid && _manualPid > 0)
            SetBadge("手动选定", Theme.ChipOrangeBg, Theme.ChipOrangeFg, true);
        else if (target.IsForeground)
            SetBadge("当前前台", Theme.ChipGreenBg, Theme.ChipGreenFg, true);
        else if (target.Fullscreen)
            SetBadge("全屏窗口", Theme.ChipGreenBg, Theme.ChipGreenFg, true);
        else
            SetBadge("自动选择", Theme.ChipBlueBg, Theme.ChipBlueFg, true);
    }

    private void DrawRow(object? sender, DrawItemEventArgs e)
    {
        if (e.Index < 0 || e.Index >= _lst.Items.Count) return;
        var item = _lst.Items[e.Index] as WindowEntry;
        if (item == null) return;

        var g = e.Graphics;
        Rectangle bounds = e.Bounds;
        bool selected = (e.State & DrawItemState.Selected) != 0;

        using (var bg = new SolidBrush(selected ? Theme.RowSel : Theme.Card))
            g.FillRectangle(bg, bounds);
        using (var sep = new Pen(Theme.Separator))
            g.DrawLine(sep, bounds.Left + S(8), bounds.Bottom - 1, bounds.Right - S(8), bounds.Bottom - 1);

        int iconSize = S(36);
        int x = bounds.Left + S(12);
        int iconY = bounds.Top + (bounds.Height - iconSize) / 2;
        Image? icon = Icons.Get(item.ExePath, iconSize);
        if (icon != null)
        {
            g.InterpolationMode = InterpolationMode.HighQualityBicubic;
            g.DrawImage(icon, new Rectangle(x, iconY, iconSize, iconSize));
        }
        x += iconSize + S(12);

        // 右侧小徽标
        string chipText = "";
        Color chipBg = Theme.ChipBlueBg;
        Color chipFg = Theme.ChipBlueFg;
        if (item.Pid == _targetPid)
        {
            bool fgAuto = item.IsForeground && _manualPid == 0;
            chipText = fgAuto ? "当前前台" : "已选";
            chipBg = fgAuto ? Theme.ChipGreenBg : Theme.ChipBlueBg;
            chipFg = fgAuto ? Theme.ChipGreenFg : Theme.ChipBlueFg;
        }
        else if (item.IsForeground)
        {
            chipText = "前台";
            chipBg = Theme.ChipGreenBg;
            chipFg = Theme.ChipGreenFg;
        }
        else if (item.Fullscreen)
        {
            chipText = "全屏";
        }

        int rightReserve = 0;
        if (chipText.Length > 0)
        {
            Size chipSize = TextRenderer.MeasureText(chipText, _fRowChip);
            int cw = chipSize.Width + S(14);
            int ch = S(22);
            var chipRect = new Rectangle(bounds.Right - cw - S(12), bounds.Top + (bounds.Height - ch) / 2, cw, ch);
            using (var path = Theme.RoundRect(chipRect, S(11)))
            using (var brush = new SolidBrush(chipBg))
                g.FillPath(brush, path);
            TextRenderer.DrawText(g, chipText, _fRowChip, chipRect, chipFg,
                TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix);
            rightReserve = cw + S(20);
        }

        int maxW = Math.Max(S(40), bounds.Right - rightReserve - x - S(4));

        string title = string.IsNullOrWhiteSpace(item.Title) ? item.Name : item.Title;
        var titleRect = new Rectangle(x, bounds.Top + S(7), maxW, S(26));
        TextRenderer.DrawText(g, title, _fRowTitle, titleRect, Theme.TextMain,
            TextFormatFlags.Left | TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis | TextFormatFlags.NoPrefix);

        string sub = item.Name + "  ·  PID " + item.Pid + "  ·  " + FormatBytes(item.Ws);
        var subRect = new Rectangle(x, bounds.Top + S(32), maxW, S(20));
        TextRenderer.DrawText(g, sub, _fRowSub, subRect, Theme.TextSub,
            TextFormatFlags.Left | TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis | TextFormatFlags.NoPrefix);

        if (selected && _lst.Focused)
        {
            using (var pen = new Pen(Theme.Accent))
                g.DrawRectangle(pen, bounds.Left, bounds.Top, bounds.Width - 1, bounds.Height - 2);
        }
    }

    // ------------------------------------------------------------------ 冻结 / 解冻

    private void Toast(string msg)
    {
        if (Visible && Form.ActiveForm == this) return;
        try { _tray.ShowBalloonTip(2000, "GameFridge", msg, ToolTipIcon.Info); } catch { }
    }

    private void PostUi(Action action)
    {
        try
        {
            if (IsDisposed) return;
            BeginInvoke(action);
        }
        catch { }
    }

    private void ToggleFridge()
    {
        if (_busy) return;

        FrozenRecord? rec = null;
        try { rec = Store.Prune(Store.Load()).FirstOrDefault(); } catch { }

        if (rec != null)
        {
            FrozenRecord frozenRec = rec;
            _busy = true;
            UpdateCardOnly();
            SetStatus("正在解冻…", false, 0);
            Task.Run(() =>
            {
                bool ok = false;
                try { ok = Fridge.Thaw(frozenRec, true); } catch { }
                string msg = ok
                    ? "已解冻"
                    : "解冻失败：进程可能已退出，或需要管理员权限";
                PostUi(() =>
                {
                    _busy = false;
                    if (ok) { SetStatus(msg, false, 3000); Toast(msg); }
                    else SetStatus(msg, true, 5000);
                    ScanAndRefresh();
                    UpdateCardOnly();
                });
            });
            return;
        }

        WindowEntry? target = _entries.FirstOrDefault(e => e.Pid == _targetPid);
        if (target == null)
        {
            SetStatus("没有可冻结的进程：请先启动游戏，或在下方的列表中点击选择", true, 3500);
            return;
        }

        int pid = target.Pid;
        string name = target.Name;
        string path = target.ExePath;
        string title = string.IsNullOrWhiteSpace(target.Title) ? target.Name : target.Title;

        _busy = true;
        UpdateCardOnly();
        SetStatus("正在冻结…", false, 0);

        Task.Run(() =>
        {
            bool ok = false;
            string msg = "";
            try
            {
                foreach (var other in Store.Prune(Store.Load())) Fridge.Thaw(other, false);
                Fridge.Freeze(pid, true, true, true, false, out msg);
                ok = true;
            }
            catch (Exception ex)
            {
                msg = ex.Message;
            }

            PostUi(() =>
            {
                if (ok)
                {
                    _settings.LastTargetName = name;
                    _settings.LastTargetPath = path;
                    Settings.Save(_settings);
                }

                _busy = false;
                if (ok)
                {
                    SetStatus("已冻结「" + title + "」：" + msg, false, 4000);
                    Toast("已冻结「" + title + "」");
                }
                else
                {
                    SetStatus("冻结失败：" + msg, true, 5000);
                }
                ScanAndRefresh();
                UpdateCardOnly();
            });
        });
    }
}