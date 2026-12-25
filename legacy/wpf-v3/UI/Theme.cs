using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Effects;

namespace GameToolbox.UI;

/// <summary>视觉主题：颜色 / 字体 / 通用小工具（深色 + 蓝紫点缀，适配 7 寸掌机屏）。</summary>
internal static class Theme
{
    // 背景层次
    public static readonly Brush Bg = B("#0A0D13");
    public static readonly Brush SidebarBg = B("#0C1017");
    public static readonly Brush TitleBarBg = B("#0B0F16");
    public static readonly Brush Card = B("#131822");
    public static readonly Brush CardHover = B("#19222F");
    public static readonly Brush Card2 = B("#1A2231");
    public static readonly Brush Card3 = B("#212B3C");
    public static readonly Brush Border = B("#232D3E");
    public static readonly Brush BorderLight = B("#2E3A4F");
    public static readonly Brush FocusBorder = B("#93BEFF");

    // 文本
    public static readonly Brush Text = B("#EEF3FA");
    public static readonly Brush Text2 = B("#9AA7BA");
    public static readonly Brush Text3 = B("#6C798D");

    // 强调色
    public static readonly Brush Blue = B("#4C8DFF");
    public static readonly Brush BlueSoft = B("#1B2C4D");
    public static readonly Brush BlueBg = B("#16233B");
    public static readonly Brush Green = B("#2DBE7E");
    public static readonly Brush GreenBg = B("#12312A");
    public static readonly Brush Purple = B("#9B82FF");
    public static readonly Brush PurpleBg = B("#1F1B3D");
    public static readonly Brush Amber = B("#F2B441");
    public static readonly Brush AmberBg = B("#35290F");
    public static readonly Brush Red = B("#F26A6A");
    public static readonly Brush RedBg = B("#3A1B1F");

    public static readonly FontFamily Font = new("Segoe UI, Microsoft YaHei UI, Microsoft YaHei");

    public static SolidColorBrush B(string hex)
    {
        var c = (Color)ColorConverter.ConvertFromString(hex);
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    public static TextBlock T(string text, double size, Brush fg, bool semiBold = false, bool bold = false)
    {
        return new TextBlock
        {
            Text = text,
            FontSize = size,
            Foreground = fg,
            FontWeight = bold ? FontWeights.Bold : (semiBold ? FontWeights.SemiBold : FontWeights.Normal),
            TextTrimming = TextTrimming.CharacterEllipsis,
            VerticalAlignment = VerticalAlignment.Center
        };
    }

    public static DropShadowEffect FocusGlow()
    {
        return new DropShadowEffect
        {
            Color = Color.FromRgb(0x4C, 0x8D, 0xFF),
            BlurRadius = 16,
            ShadowDepth = 0,
            Opacity = 0.55
        };
    }

    public static Border Pill(string text, Brush bg, Brush fg, double fontSize = 11.5)
    {
        var tb = new TextBlock { Text = text, FontSize = fontSize, Foreground = fg, FontWeight = FontWeights.SemiBold };
        return new Border
        {
            Background = bg,
            CornerRadius = new CornerRadius(999),
            Padding = new Thickness(9, 3, 9, 3),
            VerticalAlignment = VerticalAlignment.Center,
            Child = tb
        };
    }

    public static Border CardBox(UIElement child, Thickness padding)
    {
        return new Border
        {
            Background = Card,
            BorderBrush = Border,
            BorderThickness = new Thickness(1.5),
            CornerRadius = new CornerRadius(14),
            Padding = padding,
            Child = child
        };
    }
}