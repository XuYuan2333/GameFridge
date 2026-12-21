# GameFridge（.NET Framework 4.8 版 · 约 64 KB）

与 `GameFridge-GUI`（.NET 8 自包含）功能完全一致，只是换了运行时宿主，用来把体积压到极限。

## 三档体积对比

| 版本 | 体积 | 目标机要求 | 适用场景 |
| --- | --- | --- | --- |
| 本版（net48） | **64 KB** | Win10 1903+ / Win11 自带 .NET Framework 4.8，**无需安装** | 首选，随拷随用 |
| 框架依赖（.NET 8） | 212 KB | 需装 .NET 8 Desktop Runtime（约 55 MB） | 机器上已有 .NET 8 时 |
| 自包含（.NET 8） | 68 MB | 无 | 老旧系统 / 不想装任何东西 |

Windows 11 与 Windows 10 2004 之后的所有版本，系统盘里都自带 .NET Framework 4.8，所以 64 KB 这个版本在目标机上**双击即可运行**，不会提示缺运行时。

## 1.2 掌机版改了什么

- **界面重做**：深色大色块 + 圆角大按钮，所有操作尺寸按掌机触屏放大；窗口大小随系统缩放自适应，逻辑分辨率很小的屏（如 1280×720 / 150%）会自动按可用工作区裁小，不会超出屏幕。
- **识别当前进程更准**：
  - 只看「有可见顶层窗口、非工具窗、非隐藏(UWP cloaked)、非最小化、宽高 ≥ 160×90」的进程，过滤 `\Windows\` 系统目录程序和一堆系统/外壳进程名；
  - 自动判断**全屏窗口**（窗口矩形贴满所在显示器）和**当前前台**；
  - 上一轮的冻结目标会记住（`settings.json` 里 `LastTargetName/LastTargetPath`），下次打开优先还原它；
  - 选择优先级：已冻结记录 → 手动选定的进程 → 当前前台且像游戏的窗口 → 上次目标 → 第一个像游戏的窗口（全屏，或不在非游戏名单且内存 ≥ 200 MB）。
  - 卡片上的小徽标会写明当前是「当前前台 / 手动选定 / 全屏窗口 / 自动选择 / 已冻结」。
- **不用打字也能操作**：
  - 下拉框换成**可见的进程列表**（大行高：图标 + 标题 + `进程名 · PID · 内存` + 右侧小徽标），点一行即选定，双击直接冻结/解冻；
  - **XInput 手柄**：十字键/左摇杆上下切换选中，**A 冻结/解冻**，**B / Start / Back 隐藏到托盘**，**X 刷新**，**Y 恢复自动识别**（清除手动固定）；只在窗口激活时轮询；
  - **键盘**：↑↓ 选行，Enter 冻结/解冻，Esc 清搜索或隐藏到托盘，F5 刷新；
  - 搜索框仍保留（`EM_SETCUEBANNER` 占位提示：搜索进程名 / 窗口标题 / PID）。
- **托盘**：关闭/收起/快捷键隐藏到托盘后，全局热键照常可用；托盘菜单：显示窗口 / 冻结·解冻 / 退出；隐藏时操作结果用气泡提示。
- 支持启动参数 `--minimized`（或 `--tray`）直接进托盘，适合做开机启动项。
- 程序图标 & 托盘图标改成自绘的蓝色雪花圆标，不再用系统默认图标。

## 功能（与窗口版一致）

- 卡片显示目标进程图标 + 窗口标题 + PID / 工作集 / 全屏或窗口 / 前台或后台 / exe 路径
- 单槽冻结：同时只冻一个，同一个大按钮完成冻结 ↔ 解冻
- 全局快捷键默认 Ctrl + Alt + F8，可录制修改
- 冻结 = 挂起全部线程 + 按进程会话静音 + 最小化窗口 + 回收工作集
- 退出程序时自动解冻

## 与 .NET 8 版的实现差异

只有运行时能力差异导致的等价替换：

1. `System.Text.Json` → `JavaScriptSerializer`（`System.Web.Extensions`，.NET Framework 内置）
2. 高 DPI：两个版本都用 `SetProcessDPIAware()` + 手动缩放（`GetDpiForSystem`，失败回退 `Graphics.DpiX`）
3. `Environment.ProcessId` → `Process.GetCurrentProcess().Id`；`string.Contains(x, StringComparison)` → `IndexOf(...) >= 0`

业务逻辑（`Fridge.cs` / `Native.cs` / `AudioMute.cs`）与原版逐行一致；界面代码（`MainForm.cs` / `Ui.cs` / `Gamepad.cs`）两边逐字相同。

## 源码构建

```powershell
dotnet build -c Release
```

产物 `bin\Release\net48\GameFridge.exe`。交叉编译依赖 `Microsoft.NETFramework.ReferenceAssemblies` 包，Windows 上不需要额外装 .NET Framework SDK。

## 注意

- 游戏以管理员运行时，本程序也需右键「以管理员身份运行」，否则拿不到进程句柄。
- `NtSuspendProcess` 是 ntdll 未文档化导出；本项目在 Linux 上交叉编译通过，**未在 Windows 实机跑过**，首次使用请先用记事本之类无害进程验证冻结/解冻是否正常。
- 手柄轮询依赖 XInput（`xinput1_4.dll`，失败回退 `xinput9_1_0.dll`）。如果掌机处于「桌面模式」把按键映射成键鼠，手柄事件可能收不到，这时直接用触屏或键盘路径即可。