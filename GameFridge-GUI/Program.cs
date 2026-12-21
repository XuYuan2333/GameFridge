using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;

namespace GameFridge;

internal static class Program
{
    [DllImport("user32.dll")]
    private static extern bool SetProcessDPIAware();

    [STAThread]
    private static void Main(string[] args)
    {
        using (var mutex = new Mutex(true, "GameFridge_SingleInstance_9F2A31", out bool created))
        {
            if (!created)
            {
                MessageBox.Show("GameFridge 已经在运行了，请查看任务栏或托盘图标。", "GameFridge",
                    MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }

            try { SetProcessDPIAware(); } catch { }
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);

            bool minimized = false;
            if (args != null)
            {
                foreach (var a in args)
                {
                    if (string.Equals(a, "--minimized", StringComparison.OrdinalIgnoreCase) ||
                        string.Equals(a, "--tray", StringComparison.OrdinalIgnoreCase))
                    {
                        minimized = true;
                    }
                }
            }

            Application.Run(new MainForm(minimized));
            GC.KeepAlive(mutex);
        }
    }
}