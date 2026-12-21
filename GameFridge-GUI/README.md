# GameFridge（窗口版 · .NET 8）

从 [HaloDeck](https://github.com/Lokilankaaa/HaloDeck) 的「游戏冰箱」抽出的独立工具，WinForms 单文件 exe。

## 1.2 掌机版界面

- **布局**：深色主题（背景 #121418、卡片 #1D2128、强调蓝 #3D7BFF、解冻绿 #27A862），从上到下：标题栏 → 当前目标卡片（68px 图标 + 标题 + 徽标 + PID/工作集/全屏/前台 + exe 路径）→ 80px 高的大开关按钮 → 进程列表（可见行，非下拉框）→ 搜索框 / 状态栏 / 热键 / 手柄提示。
- **自适应缩放**：`布局缩放 = min(系统 DPI 缩放, 屏幕放得下的缩放)`，字体按同一比例反向换算；6~7 寸 1280×720 / 150% 这类逻辑分辨率很小的掌机屏不会把窗口撑出屏幕。窗口可拖边调整大小（列表区随之伸缩）。
- **识别当前进程**：
  - 只枚举「可见、非工具窗、非 cloaked、非最小化、宽高 ≥ 160×90」的顶层窗口进程，按 PID 去重（取最大窗口），过滤 `\Windows\` 系统目录程序与系统/外壳进程名；
  - 自动判断**全屏窗口**（窗口矩形贴满所在显示器）与**当前前台**；
  - 记住上次冻结目标（`LastTargetName/LastTargetPath`）；
  - 选择优先级：已冻结记录 → 手动固定（点列表）→ 当前前台且「像游戏」→ 上次目标 → 第一个像游戏的窗口（全屏，或不在非游戏名单且工作集 ≥ 200 MB）。
- **操作方式**：
  - **触屏/鼠标**：点列表行选进程，双击该行直接冻结；点大按钮冻结/解冻；「刷新」「改热键」「收起」按钮。
  - **手柄（XInput）**：上下切换选中、A 冻结/解冻、B/Start/Back 隐藏到托盘、X 刷新、Y 恢复自动识别（清除手动固定）。只在窗口激活时轮询（60 ms，初始延迟 420 ms 后连发 130 ms）。
  - **键盘**：↑↓ 选行、Enter 冻结/解冻、Esc 清搜索或隐藏、F5 刷新；搜索框输入进程名/标题/PID 过滤。
  - 全局热键默认 **Ctrl + Alt + F8**，托盘/隐藏/全屏游戏时照常触发；录制修改的流程与上一版相同。
- **托盘**：左键单击/双击恢复窗口；菜单：显示窗口 / 冻结·解冻 / 退出；隐藏时的冻结/解冻结果用气泡提示。退出才解冻所有。
- **启动参数**：`--minimized` 或 `--tray` 直接收起到托盘启动。
- **图标**：程序与托盘使用自绘的蓝色雪花圆标。

## 冻结时做了什么

1. 校验系统进程保护名单，命中直接拒绝
2. 扫目标 exe 目录 2 层内的文件名，命中 EAC / BattlEye / Vanguard / ACE / EAAC 等反作弊特征则拒绝
3. WASAPI 按 PID 静音（只静这个游戏，不动系统主音量）
4. `EnumWindows` + `ShowWindowAsync(SW_MINIMIZE)` 最小化窗口（必须在挂起前）
5. `OpenProcess` + `NtSuspendProcess` 挂起进程内所有线程（挂起计数 +1）
6. `K32EmptyWorkingSet` 回收工作集（必须在挂起后，否则进程立刻把页踩回来）
7. 写 `%LOCALAPPDATA%\GameFridge\frozen.json`，记录 PID / 启动时间戳 / 释放内存 / **exe 路径**（防 PID 复用、冻结后界面仍能显示对应图标）

解冻：`NtResumeProcess`（最多 8 次，挂起计数是引用计数的）→ 校验全线程真的不再挂起 → 恢复声音 → 120 ms 后还原窗口并前置。

## 必须知道的限制

- **不减提交内存**：只腾出物理页，虚拟内存额度一分没少，救不了「内存不足」崩溃。
- **联机必掉线**：服务器照常运行，几秒判定离线，所以默认拒绝带反作弊的游戏。
- **只冻一个进程**：启动器与本体分离的游戏，只冻你选中的那个。
- **需要同等权限**：游戏以管理员运行时，本程序也必须以管理员运行。
- **不做快照**：断电重启后没有恢复状态。
- **`NtSuspendProcess` 是 ntdll 未文档化导出**，随 Windows 版本理论上可能变化。
- **手柄**：掌机「桌面模式」把按键映射成键鼠时 XInput 可能读不到，此时用触屏/键盘路径。

## 从源码构建

```powershell
dotnet publish -c Release -r win-x64 --self-contained true ^
  -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true ^
  -p:EnableCompressionInSingleFile=true -o dist
```

产物 `dist\GameFridge.exe`，约 68 MB（框架依赖版 `dist-fdd\GameFridge.exe` 约 212 KB）。

## 代码结构

```text
GameFridge-GUI/
├── Program.cs            启动、单实例互斥、--minimized 参数
├── MainForm.cs           界面、扫描目标选择、列表绘制、快捷键录制、托盘、手柄回调
├── Ui.cs                 Theme 配色、RoundButton、RoundPanel、FlickerFreeListBox
├── Gamepad.cs            XInput 轮询（xinput1_4 回退 xinput9_1_0）
├── Icons.cs              exe 图标提取与缓存
└── Core/
    ├── Fridge.cs         冻结/解冻主流程、反作弊粗筛、挂起状态判定
    ├── Native.cs         P/Invoke：进程挂起/回收、窗口枚举、ScanGameWindows
    ├── AudioMute.cs      WASAPI 按进程会话静音（COM 互操作）
    └── Store.cs          冻结记录与设置持久化（JSON）
```

## 未验证项

本项目在 Linux 上交叉编译通过，**没有在 Windows 实机运行过**。首次使用请先用记事本等无害进程验证冻结/解冻；若界面在高 DPI/小屏上有偏差，改 `MainForm.BuildUi` 里的基准 `Bounds`/`S(...)` 数值即可；若手柄无响应，先确认掌机当前是「手柄模式」且 XInput 控制器在线。