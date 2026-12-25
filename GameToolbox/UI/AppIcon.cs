using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media.Imaging;

namespace GameToolbox.UI;

/// <summary>用 GDI+ 自绘程序图标：蓝紫渐变圆角方块 + 白色工具箱，无需外部 ico 资源。</summary>
internal static class AppIcon
{
    public static BitmapSource? Create(int size = 64)
    {
        try
        {
            using (var bmp = new Bitmap(size, size, PixelFormat.Format32bppArgb))
            using (var g = Graphics.FromImage(bmp))
            {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.Clear(Color.Transparent);

                var rect = new RectangleF(2, 2, size - 4, size - 4);
                using (var path = RoundRect(rect, size * 0.24f))
                using (var grad = new LinearGradientBrush(rect, Color.FromArgb(0xFF, 0x4C, 0x8D, 0xFF),
                           Color.FromArgb(0xFF, 0x8B, 0x6C, 0xFF), 45f))
                {
                    g.FillPath(grad, path);
                }

                using (var white = new SolidBrush(Color.White))
                using (var pen = new Pen(Color.White, size * 0.055f) { LineJoin = LineJoin.Round, StartCap = LineCap.Round, EndCap = LineCap.Round })
                {
                    float cx = size / 2f;
                    float bw = size * 0.50f;
                    float bh = size * 0.30f;
                    float bx = cx - bw / 2f;
                    float by = size * 0.44f;

                    using (var body = RoundRect(new RectangleF(bx, by, bw, bh), size * 0.06f))
                        g.FillPath(white, body);

                    // 提手
                    g.DrawLine(pen, cx - size * 0.11f, by + 1.5f, cx - size * 0.11f, size * 0.335f);
                    g.DrawLine(pen, cx - size * 0.11f, size * 0.335f, cx + size * 0.11f, size * 0.335f);
                    g.DrawLine(pen, cx + size * 0.11f, size * 0.335f, cx + size * 0.11f, by + 1.5f);

                    // 搭扣
                    using (var latch = new SolidBrush(Color.FromArgb(0xFF, 0x4C, 0x8D, 0xFF)))
                        g.FillRectangle(latch, cx - size * 0.05f, by + bh * 0.34f, size * 0.10f, bh * 0.34f);
                }

                IntPtr h = bmp.GetHicon();
                var src = Imaging.CreateBitmapSourceFromHIcon(h, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
                src.Freeze();
                return src;
            }
        }
        catch { return null; }
    }

    private static GraphicsPath RoundRect(RectangleF r, float radius)
    {
        float d = radius * 2f;
        var p = new GraphicsPath();
        p.AddArc(r.X, r.Y, d, d, 180, 90);
        p.AddArc(r.Right - d, r.Y, d, d, 270, 90);
        p.AddArc(r.Right - d, r.Bottom - d, d, d, 0, 90);
        p.AddArc(r.X, r.Bottom - d, d, d, 90, 90);
        p.CloseFigure();
        return p;
    }
}