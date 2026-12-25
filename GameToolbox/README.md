# GameToolbox 游戏工具箱（v3.0）

由 GameFridge 游戏冰箱重构而来的 Windows 掌机工具箱：**深色 WPF 界面、单 exe 免安装、手柄 / 键盘 / 触屏都能操作**。v3.0 保留「游戏冰箱」冻结功能，新增「帧率锁定」功能，并换成可扩展的多页面工具箱框架。

> 冻结逻辑来自 [HaloDeck](https://github.com/Lokilankaaa/HaloDeck)，帧率锁定思路参考 Handheld Companion / RTSS，按 **GPL-3.0** 发布。

## 页面

| 页面 | 说明 |
| --- | --- |
| **总览** | 当前目标大卡片（标题 / PID / 内存 / 状态标签）+ 两个快捷按钮（冻结 / 锁帧）+ 游戏冰箱、帧率锁定两张入口卡片 |
| **游戏冰箱** | 原 v2.1 完整功能：目标卡片、大按钮、搜索 / 刷新 / 自动识别、进程列表（点一行选定目标） |
| **帧率锁定** | 目标卡片 + 目标帧率（`−1` / `+1` 步进，按住连发；常用预设 30 / 40 / 45 / 60 / 90 / 120）+ 引擎选择（内置引擎 / RTSS）+ 开启 / 关闭 / 改锁按钮 + 实时帧率与服务端提示条 |
| **设置** | 两个全局热键录制（冻结 / 锁帧）、锁帧记忆开关、打开数据目录、关于、退出 |

## 操作方式

| 输入 | 动作 |
| --- | --- |
| 方向键 / 左摇杆 / 十字键 | 空间导航移动焦点（按住连发，越按越快） |
| `A` / `Enter` / `Space` | 确认 / 点击当前焦点 |
| `B` / `Esc` | 返回上一页（弹窗中为关闭弹窗；总览按 B 弹出退出确认） |
| `LB` / `RB`（`PageUp` / `PageDown` / `Tab`） | 切换页面（`1`–`4` 直接跳到对应页面） |
| `X` / `F5` | 刷新 |
| `Y` | 页面功能：总览 / 冰箱 = 恢复自动识别目标；锁帧页 = 切换引擎 |
| `Start` | 打开 / 离开设置页 |
| `Back` | 回到总览 |
| 搜索框聚焦 | 可直接用键盘输入；`Enter` / `A` 跳到列表第一行，`Esc` / `B` 先清空文字；手柄左右键移动光标，上下键离开搜索框 |
| 鼠标 / 触屏 | 所有按钮、列表行、预设、分段选择器都可点击 |

## 功能说明

### 游戏冰箱（保留原功能）

1. `NtSuspendProcess` 挂起全部线程；2. 按 PID 静音；3. 最小化窗口；4. `EmptyWorkingSet` 回收工作集。
解冻：恢复线程 → 恢复原音量 → 还原窗口。退出 / 关机时自动解冻。
目标选择优先级：已冻结记录 → 手动选定 → 前台且像游戏 → 上次目标 → 首个像游戏 → 列表第一个。

### 帧率锁定（新增）

两种可插拔后端：

| 引擎 | 原理 | 适用范围 | 要求 |
| --- | --- | --- | --- |
| **内置引擎**（默认） | 把 `gtlimiter_x64/x86.dll` 注入游戏进程，给 `IDXGISwapChain::Present / Present1`（以及 `IDirect3DDevice9::Present`）打补丁，每帧按 QPC 下一帧截止时间 Sleep + 自旋精确限帧；目标帧率、心跳、状态走共享内存 `Local\GameToolboxLimiter` | DXGI / D3D11 / D3D9 游戏 | 免安装；需要能向游戏进程注入（游戏以管理员运行时工具箱也要用管理员运行） |
| **RTSS** | 与 Handheld Companion 相同：调用 `RTSSHooks64.dll` 的 `LoadProfile / SetProfileProperty("FramerateLimit") / SaveProfile / UpdateProfiles` 修改 RTSS **全局**配置的帧率上限 | 所有 RTSS 支持的游戏（含 Vulkan / OpenGL） | 需安装 RTSS；RTSS 必须先于游戏启动，否则会提示重启游戏生效 |

- 帧率范围 **10–240 FPS**，服务层实时读取共享内存的帧计数差分得到「实测 FPS」。
- **安全保护**：内置引擎检测到目标进程有反作弊特征时拒绝注入（与冰箱共用的 `Fridge.DetectAntiCheat`），页面提示改用 RTSS；游戏被冻结时不能锁帧，锁帧中的游戏不能冻结；退出工具箱时关闭当前锁帧并写回共享内存（心跳 5 秒超时也会让钩子自动停止限帧）。
- **自动恢复**（设置页可关）：开启锁帧后，下次运行同一个 exe（或重新打开工具箱时游戏还在运行）自动恢复上次的帧率与引擎；「记住」开启时退出工具箱不会清除该记忆。
- **重复锁同一游戏**：钩子会一直驻留在游戏进程里，再次锁同一游戏时自动复用，不会重复注入。

## 目录结构

```
GameToolbox/
├─ Program.cs                 入口（单实例 + 启动窗口）
├─ GameToolbox.csproj         net48 + WPF，内嵌 gtlimiter_x64/x86.dll
├─ Core/
│  ├─ Store.cs                frozen.json / settings.json 读写（兼容迁移旧版 GameFridge 数据）
│  ├─ GameMonitor.cs          窗口扫描 + 目标选择
│  ├─ FridgeService.cs        冻结 / 解冻异步流程
│  ├─ Fridge.cs / AudioMute.cs / Native.cs   原 v2.1 的冻结底层（保留）
│  ├─ Gamepad.cs              XInput 读取
│  └─ Limiter/
│     ├─ FrameLimitService.cs 锁帧状态机（启动 / 测量 / 看门狗 / 自动恢复）
│     ├─ LimiterSharedMemory.cs  共享内存布局（与 gtlimiter.c 一致）
│     ├─ Injector.cs          CreateRemoteThread + LoadLibraryW 注入（按目标位数选 DLL）
│     ├─ LimiterNative.cs     Win32 P/Invoke
│     └─ RtssLimiter.cs       RTSS 后端
├─ Native/
│  ├─ gtlimiter.c             内置锁帧引擎（MinGW 交叉编译出 Resources 下两个 DLL）
│  └─ build.sh                重新编译 DLL 的脚本
├─ Resources/                 编译产物 gtlimiter_x64.dll / gtlimiter_x86.dll（已内置进 exe）
└─ UI/
   ├─ MainWindow.cs           壳层：标题栏 / 侧栏 / 状态栏 / 弹窗 / 手柄+键盘输入 / 热键
   ├─ Focus.cs                IFocusable + 几何焦点导航 FocusEngine（支持弹窗 scope 栈）
   ├─ Controls.cs             主题化控件：FlatButton / TileButton / SegmentedControl / ToggleSwitch / EntryCardButton / ProcessRow / SearchBox / HotkeyRow / NavButton
   ├─ HomePage.cs / FridgePage.cs / LimiterPage.cs / SettingsPage.cs
   ├─ ToolboxContext.cs       页面上下文 + ToolPage 基类
   └─ Theme.cs / Icons.cs / AppIcon.cs
```

数据目录：`%LOCALAPPDATA%\GameToolbox`（`settings.json`、`frozen.json`、`bin\gtlimiter_*.dll`）；首次启动会自动读取旧版 `%LOCALAPPDATA%\GameFridge` 下的数据。

## 为后续功能扩展

- 新增一个功能 = 新建一个 `ToolPage` 子类（实现 `Id / Title / Subtitle / IconName / BuildCore / GetFocusables`），在 `MainWindow.BuildServicesAndUi()` 里 `_pages.Add(new XxxPage())`。侧边栏导航、`LB/RB` 切换、`Y` 键提示、焦点导航、状态栏都会自动接上；页面里用 `Ctx.Focus.Refresh()` 在动态增删可聚焦控件后同步焦点。
- 跨页面服务（游戏扫描、冰箱、锁帧）都挂在 `ToolboxContext` 上，新服务照此添加即可。

## 构建

```bash
# 1) 主程序（.NET SDK 8 即可，非 Windows 上靠 Microsoft.NETFramework.ReferenceAssemblies 引用程序集）
cd GameToolbox
dotnet build -c Release
# 产物：bin/Release/net48/GameToolbox.exe（单 exe，已内嵌两个锁帧 DLL）

# 2) 仅在改动 Native/gtlimiter.c 后需要：重新交叉编译原生 DLL
cd GameToolbox/Native
./build.sh          # 需要 llvm-mingw（x86_64-w64-mingw32-gcc / i686-w64-mingw32-gcc）
```

## 使用须知与已知限制

- 运行环境：Windows 10 1903+ / Windows 11（系统自带 .NET Framework 4.8，双击即用）；Win11 下窗口圆角生效。
- 游戏以管理员身份运行时，本工具也需「以管理员身份运行」。
- 内置引擎仅支持 D3D11 / D3D9（通过 DXGI / D3D9 的 Present）；**Vulkan 或 OpenGL 游戏请切到 RTSS 引擎**，或直接用游戏内置的帧率上限。
- 内置引擎对带反作弊的游戏主动拒绝注入；在线游戏请自行评估风险，优先使用 RTSS / 游戏内限帧。
- RTSS 后端修改的是 RTSS 的**全局**帧率上限：关闭工具箱锁帧时会写回 0，会覆盖你在 RTSS 里手动设的全局上限。
- 退出工具箱会关闭当前锁帧、解冻冰箱里的游戏（自动恢复设置保留）。
- 未签名单 exe，首次运行可能触发 SmartScreen，选择「仍要运行」即可。