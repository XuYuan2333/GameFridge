using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Shapes;
using Path = System.Windows.Shapes.Path;

namespace GameToolbox.UI;

/// <summary>矢量图标（Material 路径 + 少量手绘描边），按需染色，不依赖图标字体。</summary>
internal static class Icons
{
    private static readonly Dictionary<string, string> FillPaths = new()
    {
        ["home"] = "M10 20v-6h4v6h5v-8h3L12 3 2 12h3v8z",
        ["gamepad"] = "M21.58 16.09l-1.09-7.66C20.21 6.46 18.52 5 16.53 5H7.47C5.48 5 3.79 6.46 3.51 8.43l-1.09 7.66C2.2 17.63 3.39 19 4.94 19c.68 0 1.32-.27 1.8-.75L9 16h6l2.25 2.25c.48.48 1.13.75 1.8.75 1.56 0 2.75-1.37 2.53-2.91zM11 11H9v2H8v-2H6v-1h2V8h1v2h2v1zm4-1c-.55 0-1-.45-1-1s.45-1 1-1 1 .45 1 1-.45 1-1 1zm2 3c-.55 0-1-.45-1-1s.45-1 1-1 1 .45 1 1-.45 1-1 1z",
        ["lock"] = "M18 8h-1V6c0-2.76-2.24-5-5-5S7 3.24 7 6v2H6c-1.1 0-2 .9-2 2v10c0 1.1.9 2 2 2h12c1.1 0 2-.9 2-2V10c0-1.1-.9-2-2-2zm-6 9c-1.1 0-2-.9-2-2s.9-2 2-2 2 .9 2 2-.9 2-2 2zm3.1-9H8.9V6c0-1.71 1.39-3.1 3.1-3.1 1.71 0 3.1 1.39 3.1 3.1v2z",
        ["refresh"] = "M17.65 6.35A7.95 7.95 0 0 0 12 4a8 8 0 1 0 7.73 10h-2.08A6 6 0 1 1 12 6c1.66 0 3.14.69 4.22 1.78L13 11h7V4l-2.35 2.35z",
        ["close"] = "M19 6.41L17.59 5 12 10.59 6.41 5 5 6.41 10.59 12 5 17.59 6.41 19 12 13.41 17.59 19 19 17.59 13.41 12z",
        ["maximize"] = "M7 14H5v5h5v-2H7v-3zm-2-4h2V7h3V5H5v5zm12 7h-3v2h5v-5h-2v3zM14 5v2h3v3h2V5h-5z",
        ["restore"] = "M5 16h3v3h2v-5H5v2zm3-8H5v2h5V5H8v3zm6 11h2v-3h3v-2h-5v5zm2-11V5h-2v5h5V8h-3z",
        ["folder"] = "M10 4H4c-1.1 0-1.99.9-1.99 2L2 18c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2h-8l-2-2z",
        ["power"] = "M13 3h-2v10h2V3zm4.83 2.17l-1.42 1.42A6.92 6.92 0 0 1 19 12c0 3.87-3.13 7-7 7s-7-3.13-7-7c0-2.07.9-3.92 2.34-5.19L6.17 5.17A8.95 8.95 0 0 0 4 12c0 4.97 4.03 9 9 9s9-4.03 9-9c0-2.74-1.23-5.18-3.17-6.83z",
        ["check"] = "M9 16.17L4.83 12l-1.42 1.41L9 19 21 7l-1.41-1.41z",
        ["bolt"] = "M7 2v11h3v9l7-12h-4l4-8z",
        ["monitor"] = "M21 3H3c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h5v2h8v-2h5c1.1 0 2-.9 2-2V5c0-1.1-.9-2-2-2zm0 14H3V5h18v12z",
        ["exit"] = "M17 7l-1.41 1.41L18.17 11H8v2h10.17l-2.58 2.58L17 17l5-5zM4 5h8V3H4c-1.1 0-2 .9-2 2v14c0 1.1.9 2 2 2h8v-2H4V5z",
        ["extension"] = "M20.5 11H19V7c0-1.1-.9-2-2-2h-4V3.5C13 2.12 11.88 1 10.5 1S8 2.12 8 3.5V5H4c-1.1 0-1.99.9-2 2v3.8H3.5c1.49 0 2.7 1.21 2.7 2.7s-1.21 2.7-2.7 2.7H2V20c0 1.1.9 2 2 2h3.8v-1.5c0-1.49 1.21-2.7 2.7-2.7 1.49 0 2.7 1.21 2.7 2.7V22H17c1.1 0 2-.9 2-2v-4h1.5c1.38 0 2.5-1.12 2.5-2.5S21.88 11 20.5 11z",
        ["info"] = "M11 7h2v2h-2zm0 4h2v6h-2zm1-9C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm0 18c-4.41 0-8-3.59-8-8s3.59-8 8-8 8 3.59 8 8-3.59 8-8 8z",
        ["search"] = "M15.5 14h-.79l-.28-.27C15.41 12.59 16 11.11 16 9.5 16 5.91 13.09 3 9.5 3S3 5.91 3 9.5 5.91 16 9.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z",
        ["play"] = "M8 5v14l11-7z",
        ["stop"] = "M6 6h12v12H6z",
        ["tune"] = "M3 17v2h6v-2H3zM3 5v2h10V5H3zm10 16v-2h8v-2h-8v-2h-2v6h2zM7 9v2H3v2h4v2h2V9H7zm14 4v-2H11v2h10zm-6-4h2V7h4V5h-4V3h-2v6z"
    };

    private static readonly Dictionary<string, string> StrokePaths = new()
    {
        ["chevronRight"] = "M9 5L16 12L9 19",
        ["chevronLeft"] = "M15 5L8 12L15 19",
        ["chevronUp"] = "M5 15L12 8L19 15",
        ["chevronDown"] = "M5 9L12 16L19 9",
        ["plus"] = "M12 5V19 M5 12H19",
        ["minus"] = "M5 12H19",
        ["minimize"] = "M5 12H19",
        ["snow"] = "M12 2.5V21.5 M4.2 7.3L19.8 16.7 M19.8 7.3L4.2 16.7 M9.5 3.7L12 6L14.5 3.7 M9.5 20.3L12 18L14.5 20.3"
    };

    public static FrameworkElement Get(string name, Brush brush, double size = 20)
    {
        var viewbox = new Viewbox
        {
            Width = size,
            Height = size,
            Stretch = Stretch.Uniform,
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center
        };

        if (name == "settings")
        {
            viewbox.Child = BuildSliders(brush);
        }
        else if (name == "gauge")
        {
            viewbox.Child = BuildGauge(brush);
        }
        else if (StrokePaths.TryGetValue(name, out string? strokeData))
        {
            viewbox.Child = Stroke(strokeData, brush, name == "snow" ? 2.0 : 2.3);
        }
        else if (FillPaths.TryGetValue(name, out string? fillData))
        {
            viewbox.Child = new Path
            {
                Data = Geometry.Parse(fillData),
                Fill = brush,
                Width = 24,
                Height = 24,
                Stretch = Stretch.Uniform
            };
        }
        else
        {
            viewbox.Child = new Path
            {
                Data = Geometry.Parse(FillPaths["info"]),
                Fill = brush,
                Width = 24,
                Height = 24,
                Stretch = Stretch.Uniform
            };
        }
        return viewbox;
    }

    private static Path Stroke(string data, Brush brush, double thickness)
    {
        return new Path
        {
            Data = Geometry.Parse(data),
            Stroke = brush,
            StrokeThickness = thickness,
            StrokeStartLineCap = PenLineCap.Round,
            StrokeEndLineCap = PenLineCap.Round,
            StrokeLineJoin = PenLineJoin.Round
        };
    }

    private static Canvas BuildSliders(Brush brush)
    {
        var c = new Canvas { Width = 24, Height = 24 };
        c.Children.Add(Stroke("M3 6.5H7.2 M12.8 6.5H21 M3 12H14.4 M20 12H21 M3 17.5H5.6 M11.4 17.5H21", brush, 2.0));
        AddDot(c, brush, 10, 6.5, 2.6);
        AddDot(c, brush, 17.2, 12, 2.6);
        AddDot(c, brush, 8.5, 17.5, 2.6);
        return c;
    }

    private static Canvas BuildGauge(Brush brush)
    {
        var c = new Canvas { Width = 24, Height = 24 };
        c.Children.Add(Stroke("M4 17A8 8 0 0 1 20 17", brush, 2.1));
        c.Children.Add(Stroke("M12 16L16 10.8", brush, 2.1));
        AddDot(c, brush, 12, 16, 1.9);
        return c;
    }

    private static void AddDot(Canvas c, Brush brush, double cx, double cy, double r)
    {
        var e = new Ellipse { Width = r * 2, Height = r * 2, Fill = brush };
        Canvas.SetLeft(e, cx - r);
        Canvas.SetTop(e, cy - r);
        c.Children.Add(e);
    }
}