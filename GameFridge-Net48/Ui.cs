using System.Drawing;
using System.Drawing.Drawing2D;
using System.Windows.Forms;

namespace GameFridge;

internal static class Theme
{
    public static readonly Color Bg = Color.FromArgb(0x12, 0x14, 0x18);
    public static readonly Color Card = Color.FromArgb(0x1D, 0x21, 0x28);
    public static readonly Color CardHover = Color.FromArgb(0x26, 0x2B, 0x34);
    public static readonly Color DisabledBg = Color.FromArgb(0x2A, 0x30, 0x3A);
    public static readonly Color Border = Color.FromArgb(0x2D, 0x33, 0x3D);
    public static readonly Color Separator = Color.FromArgb(0x26, 0x2B, 0x34);
    public static readonly Color TextMain = Color.FromArgb(0xF2, 0xF4, 0xF8);
    public static readonly Color TextSub = Color.FromArgb(0x94, 0x9D, 0xAB);
    public static readonly Color Accent = Color.FromArgb(0x3D, 0x7B, 0xFF);
    public static readonly Color AccentHover = Color.FromArgb(0x55, 0x8D, 0xFF);
    public static readonly Color Green = Color.FromArgb(0x27, 0xA8, 0x62);
    public static readonly Color GreenHover = Color.FromArgb(0x30, 0xBD, 0x70);
    public static readonly Color Danger = Color.FromArgb(0xF0, 0x6C, 0x6C);
    public static readonly Color ChipGreenBg = Color.FromArgb(0x18, 0x3A, 0x28);
    public static readonly Color ChipGreenFg = Color.FromArgb(0x61, 0xD9, 0x8B);
    public static readonly Color ChipOrangeBg = Color.FromArgb(0x3D, 0x31, 0x13);
    public static readonly Color ChipOrangeFg = Color.FromArgb(0xF0, 0xC0, 0x4A);
    public static readonly Color ChipBlueBg = Color.FromArgb(0x1B, 0x2F, 0x55);
    public static readonly Color ChipBlueFg = Color.FromArgb(0x7F, 0xAE, 0xFF);
    public static readonly Color RowSel = Color.FromArgb(0x1F, 0x33, 0x57);
    public static readonly Color InputBg = Color.FromArgb(0x17, 0x1B, 0x21);

    public static GraphicsPath RoundRect(Rectangle r, int radius)
    {
        var path = new GraphicsPath();
        if (radius <= 0 || r.Width <= 0 || r.Height <= 0)
        {
            if (r.Width > 0 && r.Height > 0) path.AddRectangle(r);
            return path;
        }
        int d = Math.Min(radius * 2, Math.Min(r.Width, r.Height));
        path.AddArc(r.Left, r.Top, d, d, 180, 90);
        path.AddArc(r.Right - d, r.Top, d, d, 270, 90);
        path.AddArc(r.Right - d, r.Bottom - d, d, d, 0, 90);
        path.AddArc(r.Left, r.Bottom - d, d, d, 90, 90);
        path.CloseFigure();
        return path;
    }
}

/// <summary>圆角实心按钮（自绘）。</summary>
internal sealed class RoundButton : Button
{
    public Color Fill { get; set; } = Theme.Card;
    public Color FillHover { get; set; } = Theme.CardHover;
    public Color BorderColor { get; set; } = Theme.Border;
    public int Radius { get; set; } = 10;

    private bool _hover;

    public RoundButton()
    {
        SetStyle(ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint |
                 ControlStyles.OptimizedDoubleBuffer | ControlStyles.ResizeRedraw, true);
        FlatStyle = FlatStyle.Flat;
        FlatAppearance.BorderSize = 0;
        ForeColor = Theme.TextMain;
        BackColor = Theme.Bg;
        Cursor = Cursors.Hand;
    }

    protected override void OnMouseEnter(EventArgs e) { _hover = true; Invalidate(); base.OnMouseEnter(e); }
    protected override void OnMouseLeave(EventArgs e) { _hover = false; Invalidate(); base.OnMouseLeave(e); }
    protected override void OnEnabledChanged(EventArgs e) { Invalidate(); base.OnEnabledChanged(e); }

    protected override void OnPaint(PaintEventArgs pevent)
    {
        var g = pevent.Graphics;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.Clear(Theme.Bg);

        var rect = new Rectangle(0, 0, Width - 1, Height - 1);
        Color fill = !Enabled ? Theme.DisabledBg : (_hover ? FillHover : Fill);

        using (var path = Theme.RoundRect(rect, Radius))
        using (var brush = new SolidBrush(fill))
        {
            g.FillPath(brush, path);
            if (BorderColor != Color.Transparent)
            {
                using (var pen = new Pen(BorderColor)) g.DrawPath(pen, path);
            }
        }

        TextRenderer.DrawText(g, Text, Font, rect, Enabled ? ForeColor : Theme.TextSub,
            TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix);
    }
}

/// <summary>圆角卡片面板。</summary>
internal sealed class RoundPanel : Panel
{
    public Color Fill { get; set; } = Theme.Card;
    public Color BorderColor { get; set; } = Theme.Border;
    public int Radius { get; set; } = 14;

    public RoundPanel()
    {
        SetStyle(ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer |
                 ControlStyles.ResizeRedraw | ControlStyles.UserPaint, true);
        BackColor = Theme.Card;
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        var g = e.Graphics;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.Clear(Theme.Bg);
        var rect = new Rectangle(0, 0, Width - 1, Height - 1);
        using (var path = Theme.RoundRect(rect, Radius))
        using (var brush = new SolidBrush(Fill))
        {
            g.FillPath(brush, path);
            using (var pen = new Pen(BorderColor)) g.DrawPath(pen, path);
        }
    }
}

internal sealed class FlickerFreeListBox : ListBox
{
    public FlickerFreeListBox()
    {
        DoubleBuffered = true;
        SetStyle(ControlStyles.OptimizedDoubleBuffer | ControlStyles.AllPaintingInWmPaint, true);
        IntegralHeight = false;
    }
}