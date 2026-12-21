using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media.Imaging;

namespace GameFridge;

/// <summary>WPF 版的图标工具：exe 图标提取（缓存）、程序雪花图标绘制。</summary>
internal static class AppIcons
{
    private static readonly Dictionary<string, BitmapSource?> Cache = new(StringComparer.OrdinalIgnoreCase);

    public static BitmapSource? FromExe(string? exePath, int pixelSize)
    {
        if (string.IsNullOrEmpty(exePath) || pixelSize <= 0) return null;
        string key = pixelSize + "|" + exePath;
        lock (Cache)
        {
            if (Cache.TryGetValue(key, out var cached)) return cached;
        }

        BitmapSource? bmp = null;
        try
        {
            using (var src = Icon.ExtractAssociatedIcon(exePath))
            {
                if (src != null)
                {
                    using (var sized = new Icon(src, pixelSize, pixelSize))
                    {
                        bmp = FromIconHandle(sized.Handle);
                    }
                }
            }
        }
        catch { }

        lock (Cache) Cache[key] = bmp;
        return bmp;
    }

    public static BitmapSource? FromIconHandle(IntPtr hIcon)
    {
        if (hIcon == IntPtr.Zero) return null;
        try
        {
            var src = Imaging.CreateBitmapSourceFromHIcon(hIcon, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
            src.Freeze();
            return src;
        }
        catch { return null; }
    }

    /// <summary>自绘 32x32 蓝色圆底白色雪花，用作窗口/托盘图标。</summary>
    public static Icon CreateAppTrayIcon()
    {
        try
        {
            using (var bmp = new Bitmap(32, 32, System.Drawing.Imaging.PixelFormat.Format32bppArgb))
            {
                using (var g = Graphics.FromImage(bmp))
                {
                    g.SmoothingMode = SmoothingMode.AntiAlias;
                    using (var bg = new SolidBrush(System.Drawing.Color.FromArgb(0x4C, 0x8D, 0xFF)))
                        g.FillEllipse(bg, 0, 0, 31, 31);
                    using (var pen = new Pen(System.Drawing.Color.White, 2.2f))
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
}