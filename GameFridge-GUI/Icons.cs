using System.Drawing;

namespace GameFridge;

/// <summary>按 exe 路径提取并缓存进程图标，避免每次绘制都读文件。</summary>
internal static class Icons
{
    private static readonly Dictionary<string, Image?> Cache = new(StringComparer.OrdinalIgnoreCase);

    public static Image? Get(string? exePath, int size)
    {
        if (string.IsNullOrEmpty(exePath)) return null;

        string key = size + "|" + exePath;
        lock (Cache)
        {
            if (Cache.TryGetValue(key, out var cached)) return cached;
        }

        Image? image = null;
        try
        {
            using (var source = Icon.ExtractAssociatedIcon(exePath))
            {
                if (source is not null)
                {
                    using (var sized = new Icon(source, size, size))
                    {
                        image = sized.ToBitmap();
                    }
                }
            }
        }
        catch { }

        lock (Cache) Cache[key] = image;
        return image;
    }
}
