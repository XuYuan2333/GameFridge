# GameFridge 游戏冰箱

一个从 [HaloDeck](https://github.com/Lokilankaaa/HaloDeck) 抽出来的独立 Windows 小工具：把你正在玩的游戏「冻」起来——挂起它全部线程、静音、最小化并回收工作集内存，把内存腾给别的程序；再点一下解冻，游戏从原地恢复。

面向掌机（如 ROG Ally / 各种 Windows 掌机）和小屏触屏：**深色 WPF 界面、约 83 KB 单 exe、免安装、手柄 / 键盘 / 触屏都能操作**。

> 本项目的冻结逻辑来自 HaloDeck（GPL-3.0），因此同样以 **GPL-3.0** 发布。

## 界面与功能（v2.1，WPF 版）

- **当前目标卡片**：64px 进程图标 + 窗口标题 + PID / 工作集 / 全屏或窗口 / 前台或后台 + exe 路径，以及状态徽标（当前前台 / 手动选定 / 全屏窗口 / 自动选择 / 已冻结）。
- **进程列表**：只列出可见、非系统、非最小化的窗口进程（按 PID 去重），每行显示 34px 图标 + 标题 + `进程名 · PID · 内存` + 徽标；点一行选定，双击直接冻结 / 解冻，搜索框支持进程名 / 窗口标题 / PID。
- **一个 84px 高的大按钮**：冻结 ↔ 解冻；冻结后变绿并显示「解冻并恢复」。
- **自动识别目标**：优先「当前前台的、像游戏的窗口」→ 上次冻结的目标（按 exe 路径 / 进程名记忆）→ 第一个像游戏的窗口（全屏，或不在非游戏名单且内存 ≥ 200 MB）。手动选定后会固定该进程，按 `Y` 恢复自动识别。
- **全局热键**：默认 `Ctrl + Alt + F8`，可录制修改；热键挂在独立隐藏消息窗口上，窗口状态变化不影响。
- **不上托盘**：关窗即退出；退出 / 关机 / 注销时自动把冻结的进程全部解冻。
- **单实例**：重复启动会提示已有实例在运行。

### 操作方式

| 输入 | 动作 |
| --- | --- |
| 点击列表行 / 触摸 | 选定目标 |
| 点击大按钮 / 双击行 / `Enter` / 手柄 `A` | 冻结 ↔ 解冻 |
| `/` | 聚焦搜索框；`Esc` 清空搜索，再按退出程序 |
| `↑` `↓` | 切换列表选中行（列表聚焦时用 WPF 默认行为） |
| `F5` | 立即刷新 |
| 手柄十字键 / 左摇杆 | 切换选中行（带连发） |
| 手柄 `X` / `Y` | 刷新 / 恢复自动识别 |
| 手柄 `B` | 退出 |
| 标题栏「退出」/ 窗口 `×` | 退出并自动解冻 |

## 冻结到底做了什么

1. `NtSuspendProcess` 挂起目标进程的全部线程；
2. 按该进程的 PID 会话静音（WASAPI / Core Audio）；
3. 最小化它的窗口；
4. `EmptyWorkingSet` 回收它的工作集内存（所以任务管理器里它占用的物理内存会大幅下降，进程本身仍在后台挂着）。

解冻：恢复线程 → 恢复原音量状态 → 还原窗口。数据（冻结记录、设置）保存在 `%LOCALAPPDATA%\GameFridge\{frozen.json,settings.json}`。

## 目录结构

| 目录 | 说明 |
| --- | --- |
| [`GameFridge-Wpf/`](GameFridge-Wpf/) | **v2.1（当前版本）**，.NET Framework 4.8 + WPF 界面，单 exe 约 83 KB。发布包见右侧 Releases |
| [`GameFridge-Net48/`](GameFridge-Net48/) | v1.2，.NET Framework 4.8 + WinForms 手绘界面，单 exe 约 64 KB（含托盘/收起） |
| [`GameFridge-GUI/`](GameFridge-GUI/) | v1.2，.NET 8 WinForms（自包含约 68 MB / 框架依赖约 212 KB） |
| [`GameFridge/`](GameFridge/) | 最早的命令行版（CLI） |

## 构建

需要 .NET SDK（8 即可）与 NuGet 联网还原引用程序集。

```bash
# WPF 版（v2.1）
cd GameFridge-Wpf
dotnet build -c Release
# 产物：bin/Release/net48/GameFridge.exe

# v1.2 WinForms net48 版
cd GameFridge-Net48
dotnet build -c Release

# v1.2 WinForms .NET 8 版
cd GameFridge-GUI
dotnet publish -c Release
```

WPF 版工程仅引用 .NET Framework 自带的 `PresentationCore / PresentationFramework / WindowsBase / System.Xaml`，不需要第三方包（`Microsoft.NETFramework.ReferenceAssemblies` 仅用于在非 Windows 上编译）。

## 使用须知

- 运行环境：Windows 10 1903+ / Windows 11（系统自带 .NET Framework 4.8，双击即用）。
- 游戏以管理员身份运行时，本工具也需要「以管理员身份运行」，否则挂起 / 恢复线程会被拒绝。
- 挂起线程不会把数据写到虚拟内存，也不读写硬盘；内存吃紧时 Windows 可能把挂起进程的页面分页到页面文件，这与工具无关，是系统正常行为。
- 本仓库 Release 里的 exe 未签名，首次运行可能触发 SmartScreen 提示，选择「仍要运行」即可。

## 致谢

- 冻结机制、线程挂起、WASAPI 静音思路来自 [Lokilankaaa/HaloDeck](https://github.com/Lokilankaaa/HaloDeck)，在此致谢；按 GPL-3.0 要求，本项目同样以 GPL-3.0 开源（见 [LICENSE](LICENSE)）。