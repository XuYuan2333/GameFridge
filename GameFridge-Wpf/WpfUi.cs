using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace GameFridge;

/// <summary>WPF 版配色。</summary>
internal static class Theme
{
    public static readonly Color Bg = Color.FromRgb(0x0E, 0x11, 0x16);
    public static readonly Color Panel = Color.FromRgb(0x17, 0x1B, 0x22);
    public static readonly Color PanelHover = Color.FromRgb(0x20, 0x26, 0x30);
    public static readonly Color Input = Color.FromRgb(0x11, 0x15, 0x1B);
    public static readonly Color Border = Color.FromRgb(0x2A, 0x31, 0x3C);
    public static readonly Color Text = Color.FromRgb(0xF3, 0xF5, 0xF9);
    public static readonly Color Sub = Color.FromRgb(0x98, 0xA2, 0xB3);
    public static readonly Color Muted = Color.FromRgb(0x6B, 0x76, 0x86);
    public static readonly Color Accent = Color.FromRgb(0x4C, 0x8D, 0xFF);
    public static readonly Color AccentHover = Color.FromRgb(0x69, 0xA0, 0xFF);
    public static readonly Color AccentPressed = Color.FromRgb(0x3B, 0x78, 0xE6);
    public static readonly Color Green = Color.FromRgb(0x2D, 0xB5, 0x74);
    public static readonly Color GreenHover = Color.FromRgb(0x3D, 0xC9, 0x84);
    public static readonly Color GreenPressed = Color.FromRgb(0x23, 0x9B, 0x63);
    public static readonly Color Disabled = Color.FromRgb(0x2A, 0x31, 0x3C);
    public static readonly Color Danger = Color.FromRgb(0xF1, 0x6A, 0x6A);

    public static readonly Color ChipGreenBg = Color.FromRgb(0x17, 0x3D, 0x2B);
    public static readonly Color ChipGreenFg = Color.FromRgb(0x63, 0xDB, 0x90);
    public static readonly Color ChipOrangeBg = Color.FromRgb(0x3E, 0x32, 0x14);
    public static readonly Color ChipOrangeFg = Color.FromRgb(0xF2, 0xC1, 0x4E);
    public static readonly Color ChipBlueBg = Color.FromRgb(0x1B, 0x31, 0x57);
    public static readonly Color ChipBlueFg = Color.FromRgb(0x86, 0xB2, 0xFF);

    public static readonly SolidColorBrush BgB = Freeze(new SolidColorBrush(Bg));
    public static readonly SolidColorBrush PanelB = Freeze(new SolidColorBrush(Panel));
    public static readonly SolidColorBrush BorderB = Freeze(new SolidColorBrush(Border));
    public static readonly SolidColorBrush TextB = Freeze(new SolidColorBrush(Text));
    public static readonly SolidColorBrush SubB = Freeze(new SolidColorBrush(Sub));
    public static readonly SolidColorBrush MutedB = Freeze(new SolidColorBrush(Muted));
    public static readonly SolidColorBrush AccentB = Freeze(new SolidColorBrush(Accent));
    public static readonly SolidColorBrush DangerB = Freeze(new SolidColorBrush(Danger));

    public static SolidColorBrush Freeze(SolidColorBrush b)
    {
        b.Freeze();
        return b;
    }

    public static SolidColorBrush Brush(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }
}

/// <summary>圆角实心按钮（Border 自绘，鼠标交互；键盘/手柄由窗口全局处理）。</summary>
internal sealed class FlatButton : Border
{
    private readonly TextBlock _text = new TextBlock
    {
        HorizontalAlignment = HorizontalAlignment.Center,
        VerticalAlignment = VerticalAlignment.Center,
        TextAlignment = TextAlignment.Center
    };
    private readonly SolidColorBrush _fill = new SolidColorBrush();

    private Color _normal;
    private Color _hover;
    private Color _pressed;
    private Color _disabled;
    private Color _fg;
    private Color _fgDisabled;
    private bool _isHover;
    private bool _isPressed;

    public bool Active { get; private set; } = true;
    public event EventHandler? Clicked;

    public FlatButton(string text, Color normal, Color hover, Color pressed, Color disabled,
        Color fg, Color fgDisabled, double radius, double fontSize, FontWeight weight, Thickness padding)
    {
        _normal = normal;
        _hover = hover;
        _pressed = pressed;
        _disabled = disabled;
        _fg = fg;
        _fgDisabled = fgDisabled;

        Child = _text;
        Background = _fill;
        CornerRadius = new CornerRadius(radius);
        Padding = padding;
        Cursor = Cursors.Hand;
        SnapsToDevicePixels = true;
        _text.Text = text;
        _text.FontSize = fontSize;
        _text.FontWeight = weight;
        _text.FontFamily = new FontFamily("Microsoft YaHei UI");

        MouseEnter += (_, __) => { _isHover = true; Refresh(); };
        MouseLeave += (_, __) => { _isHover = false; _isPressed = false; Refresh(); };
        MouseLeftButtonDown += (_, __) => { _isPressed = true; Refresh(); };
        MouseLeftButtonUp += (_, __) =>
        {
            bool fire = _isPressed && IsMouseOver && Active;
            _isPressed = false;
            Refresh();
            if (fire) { var h = Clicked; if (h != null) h(this, EventArgs.Empty); }
        };

        Refresh();
    }

    public string Text
    {
        get { return _text.Text; }
        set { _text.Text = value; }
    }

    public void SetActive(bool active)
    {
        if (Active == active) return;
        Active = active;
        Cursor = active ? Cursors.Hand : Cursors.Arrow;
        Refresh();
    }

    public void SetColors(Color normal, Color hover, Color pressed)
    {
        _normal = normal;
        _hover = hover;
        _pressed = pressed;
        Refresh();
    }

    public void SetFontSize(double size) { _text.FontSize = size; }

    public void SetTextColor(Color c) { _fg = c; Refresh(); }

    private void Refresh()
    {
        Color c = !Active ? _disabled : (_isPressed ? _pressed : (_isHover ? _hover : _normal));
        _fill.Color = c;
        _text.Foreground = Theme.Brush(Active ? _fg : _fgDisabled);
    }
}