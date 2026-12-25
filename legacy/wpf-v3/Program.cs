using System.Runtime.InteropServices;
using System.Threading;
using System.Windows;
using GameToolbox.UI;

namespace GameToolbox;

internal static class Program
{
    [DllImport("user32.dll")]
    private static extern bool SetProcessDPIAware();

    [STAThread]
    private static void Main(string[] args)
    {
        using (var mutex = new Mutex(true, "GameToolbox_SingleInstance_9F2A31", out bool created))
        {
            if (!created)
            {
                MessageBox.Show("游戏工具箱已经在运行了，请在任务栏中找到它的窗口。", "游戏工具箱",
                    MessageBoxButton.OK, MessageBoxImage.Information);
                return;
            }

            try { SetProcessDPIAware(); } catch { }

            var app = new Application { ShutdownMode = ShutdownMode.OnMainWindowClose };
            var window = new MainWindow();
            app.SessionEnding += (_, __) => window.OnSessionEnding();
            app.Run(window);
            GC.KeepAlive(mutex);
        }
    }
}