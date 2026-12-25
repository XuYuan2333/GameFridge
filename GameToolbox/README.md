# GameToolbox 游戏工具箱（v4.0 · Rust + egui）

由 GameFridge 游戏冰箱重构而来的 Windows 掌机工具箱：**深色掌机风格界面、单 exe 免安装、手柄 / 键盘 / 触屏都能操作**。v4.0 用 **Rust + egui（eframe glow 后端）** 全量重写 v3.0 的 WPF 实现：保留「游戏冰箱」与「帧率锁定」全部功能，界面改用 GPU 直接绘制、事件驱动刷新，并拆分为可扩展的后端 / UI 模块。

> 冻结逻辑来自 [HaloDeck](https://github.com/Lokilankaaa/HaloDeck)，帧率锁定思路参考 Handheld Companion / RTSS，按 **GPL-3.0** 发布。

## 相比 WPF v3.0 的效率优化

| 卡顿来源（WPF v3） | v4.0（Rust + egui） |
| --- | --- |
| 焦点变化触发 `DropShadowEffect` 整块重栅格化 | 全部纯色圆角绘制，无模糊/阴影特效；焦点描边动画只在动画期间重绘 |
| 250 ms 定时器驱动 UI 线程重算 + 重排 | 后台手柄 / 热键 / 异步任务线程通过 `egui::Context` 主动唤醒；无事件时心跳仅 500 ms（锁帧/冰箱运行中 200 ms） |
| UI 线程每 250 ms `EnumWindows` 扫描进程 | 后台 `XInput` 线程轮询；窗口扫描降频到 600 ms，仅对比结果变化触发刷新 |
| XAML 控件树 + 布局系统开销 | egui 立即模式 GPU 绘制，1200×730 帧开销低 |
| 单文件 175 KB + .NET Framework 4.8 运行时依赖 | 单个原生 exe（约 10 MB 内，LTO + strip），不依赖 .NET |

## 页面

| 页面 | 说明 |
| --- | --- |
| **总览** | 当前目标 Hero 卡（图标 / 标题 / PID / 内存 / 状态胶囊）+ 冻结 / 锁帧 / 刷新按钮 + 游戏冰箱、帧率锁定两张入口卡片 |
| **游戏冰箱** | 冻结记录卡、搜索框、进程列表（按 A 或点击指定目标，Y 恢复自动识别）、冻结 / 解冻按钮 |
| **帧率锁定** | 目标帧率（−/+ 步进 5 FPS、6 个预设 30/40/45/60/90/120）+ 锁帧引擎（内置引擎 / RTSS）+ 目标卡 + 实时帧率状态 + 记住锁帧开关 + 提示/错误 |
| **设置** | 两个全局热键录制（冻结 / 锁帧）、打开数据目录、关于、手柄键位说明 |

## 操作方式

| 输入 | 动作 |
| --- | --- |
| 方向键 / 左摇杆 / 十字键 | 空间导航移动焦点（后台线程 380 ms 起连发，加速到 120 ms） |
| `A` / `Enter` / `Space` | 确认 / 点击当前焦点 |
| `B` / `Esc` | 返回：录制弹窗中取消；搜索框聚焦时先清空/退出搜索；其它页面回总览 |
| `LB` / `RB`（`PageUp` / `PageDown` / `Tab`） | 切换页面（`1`–`4` 直接跳到对应页面） |
| `X` / `F5` | 刷新 |
| `Y` | 页面功能：冰箱页 = 恢复自动识别目标；锁帧页 = 切换引擎；总览 = 刷新 |
| `Start` | 打开 / 离开设置页 |
| `Back` | 回到总览 |
| 搜索框聚焦 | 可直接用键盘输入；鼠标点进来也会同步导航焦点 |
| 鼠标 / 触屏 | 所有按钮、列表行、预设、引擎卡片、开关都可点击；列表支持滚轮 |

## 功能说明

### 游戏冰箱（保留原功能）

1. `NtSuspendProcess` 挂起全部线程；2. 按 PID 静音（WASAPI 会话）；3. 最小化窗口；4. `K32EmptyWorkingSet` 回收工作集。
解冻：恢复线程 → 恢复原音量 → 还原窗口。**退出工具箱时自动解冻全部冻结的游戏**。
目标选择优先级：已冻结记录 → 手动选定 → 前台且像游戏 → 上次目标 → 首个像游戏 → 列表第一个。

### 帧率锁定

两种可插拔后端：

| 引擎 | 原理 | 适用范围 | 要求 |
| --- | --- | --- | --- |
| **内置引擎**（默认） | 把内嵌的 `gtlimiter_x64/x86.dll` 释放到 `bin` 后注入游戏进程，给 `IDXGISwapChain::Present / Present1`（以及 `IDirect3DDevice9::Present`）打补丁，每帧按 QPC 下一帧截止时间 Sleep + 自旋精确限帧；目标帧率、心跳、状态走共享内存 `Local\GameToolboxLimiter` | DXGI / D3D11 / D3D9 游戏 | 免安装；需要能向游戏进程注入（游戏以管理员运行时工具箱也要用管理员运行） |
| **RTSS** | 调用 `RTSSHooks64.dll` 的 `LoadProfile / SetProfileProperty("FramerateLimit") / SaveProfile / UpdateProfiles` 修改 RTSS **全局**配置的帧率上限 | 所有 RTSS 支持的游戏（含 Vulkan / OpenGL） | 需安装 RTSS；RTSS 必须先于游戏启动，否则会提示重启游戏生效 |

- 帧率范围 **10–240 FPS**，后台读取共享内存的帧计数差分得到平滑后的「实测 FPS」。
- **安全保护**：内置引擎检测到目标进程有反作弊特征时拒绝注入（目录 / 进程特征扫描）；游戏被冻结时不能锁帧，锁帧中的游戏不能冻结；心跳 9 秒超时会让钩子自动停止限帧。
- **自动恢复**（设置页可关「记住锁帧设置」）：开启锁帧后，下次运行同一个 exe 自动恢复上次的帧率与引擎；开启记忆时退出工具箱不会清除该记忆。
- **重复锁同一游戏**：钩子驻留在游戏进程里，再次锁同一游戏时复用共享内存，不会重复注入。

## 目录结构

```
GameToolbox/
├─ Cargo.toml                  crate 配置（egui/eframe 0.29、serde、windows 0.58；release: opt-level=s + LTO + panic=abort + strip）
├─ build-win.sh                Linux 下交叉编译 Windows x64 单 exe（自动处理 llvm-mingw 与 libgcc shim）
├─ native/
│  ├─ gtlimiter.c              内置锁帧引擎（注入游戏进程的 Present 钩子）
│  └─ build.sh                 重新交叉编译 gtlimiter DLL（产出到 resources/）
├─ resources/                  gtlimiter_x64.dll / gtlimiter_x86.dll（include_bytes! 内嵌进 exe，运行时释放到数据目录 bin）
└─ src/
   ├─ main.rs                  入口：单实例互斥 + eframe 启动（无边框 / 图标 / 1200×730 / 最小 1000×600）
   ├─ native.rs                Win32 FFI：进程 / 线程 / 窗口 / 内存 / 注册表 / 共享内存 / ShellExecute
   ├─ store.rs                 Settings 与 FrozenRecord（PascalCase，兼容旧 JSON；只写一次 / 原子写入由数据目录保证）
   ├─ audio.rs                 WASAPI 会话静音（windows crate COM 接口）
   ├─ fridge.rs                冰箱核心：保护名单 / 反作弊扫描 / 冻结 / 解冻 / 异步 FridgeService
   ├─ monitor.rs               窗口扫描、目标选择、过滤
   ├─ input.rs                 XInput 后台线程 + 全局热键隐藏窗口线程
   ├─ appicon.rs               程序化生成 64×64 图标
   ├─ limiter/
   │  ├─ mod.rs                锁帧状态机（启动 / 测量 / 看门狗 / 自动恢复 / 记忆）
   │  ├─ shm.rs                共享内存布局（与 gtlimiter.c 一致）
   │  ├─ inject.rs             LoadLibraryW 远程注入（按 WOW64 选 x86/x64）
   │  └─ rtss.rs               RTSS 检测与全局帧率上限读写
   └─ ui/
      ├─ mod.rs                壳层 App：标题栏 / 侧栏 / 状态栏 / 弹窗 / 手柄键盘输入 / 热键录制 / 重绘调度
      ├─ theme.rs              配色、字体（微软雅黑）、手绘矢量图标、几何焦点导航引擎 Nav
      ├─ widgets.rs            主题化控件：按钮、胶囊、开关、滚动条
      └─ pages.rs              总览 / 游戏冰箱 / 帧率锁定 / 设置 四页 + 热键录制遮罩
```

数据目录：`%LOCALAPPDATA%\GameToolbox`（`settings.json`、`frozen.json`、`bin\gtlimiter_*.dll`）；首次启动会自动读取旧版 `%LOCALAPPDATA%\GameFridge` 下的数据。

## 为后续功能扩展

- **加一个页面**：在 `ui/mod.rs` 的 `Page` 枚举和侧栏 `items` 数组各加一项，再在 `draw()` 的 `match self.page` 调对应的 `page_xxx(ui, content)`；`LB/RB` 循环切页、`1–4` 数字键、焦点导航、状态栏会自动接上。
- **加一个控件**：`ui/theme.rs` 负责几何焦点注册（`nav.register(id, rect)` + `focus_ring`），`ui/widgets.rs` 放通用按钮/开关样式；页面只描述布局和 `pending_actions.push(id)`，动作统一在 `handle_action(id, ctx)` 分发。
- **加一个后端服务**：参照 `FridgeService` / `FrameLimiter`：状态放 `App` 字段，耗时操作放后台线程 + `mpsc`，在 `poll_async(ctx)` 收结果并 `ctx.request_repaint()`。
- **新增锁帧后端**：在 `LimitBackend` 枚举加成员，补 `limiter/mod.rs` 的启动 / 停止 / 自检分支和 `pages.rs` 的引擎卡片即可。

## 构建

```bash
# 主程序（需要 stable Rust + x86_64-pc-windows-gnu 目标 + llvm-mingw）
cd GameToolbox
./build-win.sh
# 产物：target/x86_64-pc-windows-gnu/release/GameToolbox.exe

# 仅在改动 native/gtlimiter.c 后需要：重新交叉编译原生 DLL
cd native && ./build.sh     # 产出 ../resources/gtlimiter_x64.dll 与 gtlimiter_x86.dll
```

## 使用须知与已知限制

- 运行环境：Windows 10 1903+ / Windows 11，双击即用，不依赖 .NET。
- 游戏以管理员身份运行时，本工具也需「以管理员身份运行」。
- 内置引擎仅支持 D3D11 / D3D9（通过 DXGI / D3D9 的 Present）；**Vulkan 或 OpenGL 游戏请切到 RTSS 引擎**，或直接用游戏内置的帧率上限。
- 内置引擎对带反作弊的游戏主动拒绝注入；在线游戏请自行评估风险，优先使用 RTSS / 游戏内限帧。
- RTSS 后端修改的是 RTSS 的**全局**帧率上限：关闭工具箱锁帧时会写回 0，会覆盖你在 RTSS 里手动设的全局上限。
- 退出工具箱会关闭当前锁帧、解冻冰箱里的游戏（自动恢复设置保留）。
- 未签名单 exe，首次运行可能触发 SmartScreen，选择「仍要运行」即可。