# GameToolbox 掌机拓展工具箱（v4.3 · Rust + egui）

面向 ROG Ally 等 Windows 掌机的**控制中心右侧拓展面板**：常驻托盘、不占桌面，点托盘图标或呼出 ROG 控制中心时从屏幕右侧展开（约 32% 宽、100% 高、置顶），视觉风格参照 **ROG Command Center（奥创控制中心）**——深蓝灰底、大号方形磁贴、ROG 红高亮。在原有「游戏冰箱」「帧率锁定」「按进程静音」之外，v4.2 新增 **自定义宏磁贴**：可绑全局快捷键、可增删的小磁贴，每个磁贴支持键盘 / 鼠标 / 手柄组合键触发，并按顺序执行键盘组合键、鼠标点击 / 滚轮与延迟。v4.3 把全局字体放大到 **1.2×** 并重排了全部页面（面板略加宽到约 32%），同时新增 **联动共存模式**：与 ROG 控制中心并排显示时，右侧面板不抢焦点、持续压在置顶带最上层，鼠标 / 触摸 / 手柄 / 后台键盘都能操作，不再被控制中心的覆盖层拦截。

> 冻结逻辑来自 [HaloDeck](https://github.com/Lokilankaaa/HaloDeck)，帧率锁定思路参考 Handheld Companion / RTSS，按 **GPL-3.0** 发布。

## v4.1 交互模型（与 v4.0 的区别）

v4.0 是一个整窗应用；v4.1 改为**「托盘 + 右侧停靠面板」**的掌机扩展形态：

1. **启动**：双击 `GameToolbox.exe` → 右下角淡入「**掌机拓展工具箱 已启动**」提示动画（约 2 秒，带红色进度条），同时系统托盘弹出气泡；随后只留一个小托盘图标，不占任务栏、不抢焦点。
2. **模式一 · 托盘呼出**：左键单击托盘图标 → 右侧 30% 宽、100% 高（工作区高度）的置顶面板展开（小屏保底 440px、最大 720px），并作为首页「控制台」；再点托盘或点面板右上角 `×` 收起。右键托盘 → 「显示 / 隐藏右侧工具箱」「退出掌机拓展工具箱」。
3. **模式二 · 联动 ROG 控制中心**：按 ROG Ally 左侧的控制中心键呼出 Armoury Crate SE 控制中心时，工具箱自动在**右侧并排展开**（左侧是 ROG 控制中心，右侧是拓展面板）；控制中心关闭时自动收起。托盘手动展开的面板不会被联动收起。
4. **ROG 控制中心没有的扩展**：游戏冰箱（挂起 / 静音 / 回收内存）、帧率锁定（内置引擎 / RTSS）、按进程静音、自定义宏磁贴。
5. **v4.3 联动共存（解决「联动后被控制中心劫持」）**：联动展开时面板使用 `WS_EX_NOACTIVATE` + `SWP_NOACTIVATE`，点击 / 触摸右侧面板不会把前台焦点从控制中心抢走（避免控制中心被顶掉或自动关闭）；同时每 130 ms 重新 `SetWindowPos(HWND_TOPMOST)`，保证右侧面板始终压在控制中心的全屏透明覆盖层之上。键盘导航改由后台 **Raw Input（RIDEV_INPUTSINK）** 接收——面板没有焦点时方向键 / Enter / Esc / Tab / PageUp·PageDown / F5 / Y / 数字 1–5 仍然有效。

> 面板内可用 **鼠标 / 触屏** 直接点按，也可用 **手柄**（方向 / 左摇杆移动焦点，A 确认，B 返回，LB / RB 切页，X 刷新，Y 页面功能，Start 切到设置，Back 回控制台）或 **键盘**（方向键 / Enter / Esc / PageUp / PageDown / Tab / F5 / Y / 数字 1–5）。
> 托盘模式下打开面板时窗口会被激活，可直接用键盘；控制中心联动模式下弹出与点击都不抢焦点（不打断控制中心），键盘由后台 Raw Input 接管，触屏 / 鼠标直接点按，手柄由后台 XInput 线程读取。

## 页面（底部五页导航）

| 页面 | 说明 |
| --- | --- |
| **控制台（首页）** | 当前目标卡（图标 / 游戏名 / PID / 内存 / 状态胶囊：已冻结·锁帧中·已静音·全屏·前台）+ 2×2 快捷磁贴：**游戏冰箱**（冻结 / 已冻结点按解冻，琥珀高亮）、**帧率锁定**（开启 / 锁帧中，ROG 红高亮）、**帧率设置**（显示当前目标 FPS 与引擎，点按进锁帧页）、**游戏静音**（只静音当前游戏 / 恢复，蓝色高亮）；下方「刷新识别」「设置」与联动状态提示 |
| **游戏冰箱** | 顶部冻结记录卡（「游戏名」· 进程 · PID · 释放内存，右侧「解冻」按钮）或目标卡（右侧「冻结」主按钮）；下方目标列表（点按行切换手动目标，带「当前目标 / 前台」徽标，滚轮滚动，右上「刷新 / 恢复自动」）；无搜索框 |
| **帧率锁定** | 大号目标帧率（−/+ 步进 5 FPS、6 个预设 30/40/45/60/90/120）+ 两张引擎磁贴（内置引擎 / RTSS）+ 主操作按钮（开启锁帧 / 停止锁帧 / 改锁到当前目标）+ 状态卡（实时 FPS / 目标 FPS、当前锁定游戏、提示或错误信息） |
| **磁贴（v4.2）** | 2 列宏磁贴网格，可滚动：点磁贴立即执行；右上角 `−` 删除；右下角「编辑」进入编辑页；右上角「添加」（或手柄 Y）新建。编辑页：顶部「返回」；**触发方式**三 Tab——键盘（录制全局快捷键，或直接点磁贴测试）、鼠标（左 / 右 / 中 / 侧键4 / 侧键5 + Ctrl / Alt / Shift / Win 修饰键）、手柄（LB / RB / LT / RT / L3 / R3 / Back / Start / A / B / X / Y 共 12 键，至少 2 键或单独 L3 / R3）；**执行操作**最多 5 条——键盘（10 个预设：Alt+Tab、Alt+F4、Win+D、Win+G、Win+E、Win+Tab、Ctrl+Shift+Esc、Enter、Space、Esc，或自定义录制）、鼠标（左 / 右 / 中键、滚轮上 / 下、侧键4 / 侧键5）、延迟（−/+ 20ms、预设 100/200/300/500ms，范围 0–2000ms）；底部「立即执行此磁贴」 |
| **设置** | 联动 ROG 控制中心开关（联动时自动置顶、不抢焦点）+ 诊断行（已识别进程 / 联动共存模式 / 最近 Armoury 窗口 `进程 · 标题 · 宽高% @位置`）、两个全局热键录制（冻结 / 锁帧，下拉式卡片，录制遮罩带 Esc 取消）、自动恢复锁帧开关、关于、打开数据目录、退出工具箱 |

## 相比 WPF v3.0 的效率优化（Rust + egui 自 v4.0 起）

| 卡顿来源（WPF v3） | v4.x（Rust + egui） |
| --- | --- |
| 焦点变化触发 `DropShadowEffect` 整块重栅格化 | 全部纯色圆角绘制，无模糊/阴影特效；焦点描边只在焦点变化时重绘 |
| 250 ms 定时器驱动 UI 线程重算 + 重排 | 后台手柄 / 热键 / 托盘 / 控制中心侦测线程通过 `egui::Context` 主动唤醒；**面板隐藏时完全不绘制**，只保留 900 ms 心跳（锁帧/冰箱忙碌时 250 ms），锁帧保活与热键始终在线 |
| UI 线程每 250 ms `EnumWindows` 扫描进程 | 后台 `XInput` 线程轮询；窗口扫描降频到 600 ms（隐藏时 900 ms），仅对比结果变化触发刷新 |
| XAML 控件树 + 布局系统开销 | egui 立即模式 GPU 绘制，384 pt 窄面板帧开销极低；静态界面 450 ms 刷新，操作后 200 ms |
| 单文件 175 KB + .NET Framework 4.8 运行时依赖 | 单个原生 exe（约 3.5 MB，LTO + strip + panic abort），不依赖 .NET |

## 大字体布局（v4.3）

- `ui/theme.rs` 的 `FONT_SCALE = 1.2`：所有字号统一走 `theme::prop()` / `theme::bold()`，全局放大 20%；`theme::pill` 等也同步生效。
- 面板宽度由 30% 调整为约 **32%**（1920×1080 @150% 下约为 409 pt 逻辑宽度），内容宽约 381 pt。
- 页头 52 pt、底部导航 64 pt；首页磁贴高度约 128 pt；冰箱行高 68 pt；锁帧卡片 164 pt + 引擎磁贴 96 pt；设置页热键行 58 pt、卡片 74/138/66 pt；磁贴磁贴 118 pt，编辑页触发卡 180 pt、5 条操作行 40 pt（步进 44 pt），弹窗同步放大。

## 控制中心联动说明（真机需验证）

ROG Ally 的 Command Center 是硬件按钮呼出的 **Armoury Crate SE 覆盖层**，华硕未公开其窗口类名/进程名，因此 `src/companion.rs` 采用启发式侦测：

- 后台每 220 ms（命中时 90 ms）检查：① 前台窗口；② `EnumWindows` 扫描所有可见的 Armoury Crate 家族进程窗口（进程名含 `armoury` / `acse` / `acsw`，如 `ArmouryCrateSE.exe`、`ArmouryCrate.UserSessionHelper.exe`）。
- 命中条件：窗口标题含 `Command Center` / `控制中心`（且进程属于 Armoury 家族或符合覆盖层几何特征），或非主程序的 Armoury 窗口呈**左侧停靠覆盖层**几何（宽 20%–70%、高 ≥45%、靠左 ≤12% 屏宽、非全屏）。
- 设置页「联动检测」行会显示当前可见的最大 Armoury 窗口信息（`进程 · 标题 · W%×H% @(x,y)`）。**如果真机上呼出控制中心时面板没有联动弹出，请把这行文字反馈给开发者**，据此把实际进程名 / 标题 / 几何特征加入白名单。
- 可在设置页关闭「联动 ROG 控制中心」，关闭后只在托盘手动展开。
- **联动共存模式（v4.3）**：检测到控制中心时，右侧面板通过 `WS_EX_NOACTIVATE` 保持非激活、并每 130 ms 重新置顶，避免「控制中心铺了一层全屏透明窗口，把右侧的点击 / 触摸都劫走」以及「点一下面板就把控制中心顶掉 / 面板跟着收起」。控制中心在桌面模式下会把右摇杆映射成鼠标、RB 是左键、RT 是右键，此时可直接用虚拟鼠标点右侧面板；游戏手柄模式下 XInput 后台线程照常读取；键盘则走后台 Raw Input。如果个别机型上仍被拦截，可在设置页把「联动检测」行文字反馈给开发者。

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

### 宏磁贴（v4.2 新增）

- **三种触发方式**（每个磁贴选一种，全局生效，面板收起时也工作）：
  - **键盘**：`RegisterHotKey` 全局快捷键。F1–F24 可单键绑定，其它键需搭配 Ctrl / Alt / Shift / Win 至少一个修饰键；录制时面板会临时激活，Esc 取消。
  - **鼠标**：左键 / 右键 / 中键 / 侧键4 / 侧键5（可再叠加修饰键）。`GetAsyncKeyState` 轮询边沿触发。
  - **手柄**：XInput 原始按键位，支持 LB、RB、LT、RT、L3、R3、Back、Start、A、B、X、Y；为避免误触，需至少 2 键组合，L3 / R3 可单键。滑杆与方向键不参与。
- **执行操作**（按顺序执行，最多 5 条）：键盘组合键（`SendInput`，含扩展键与扫描码）、鼠标点击 / 滚轮、延迟（0–2000ms，执行时单条上限 3000ms）。
- **内置 3 个默认磁贴**（首次启动生成，可删除或修改）：① 手柄 L3+R3 → Alt+Tab；② 手柄 LT+RT → Win+D；③ 鼠标侧键4 → Alt+Left（后退）。
- **存储**：`%LOCALAPPDATA%\GameToolbox\macros.json`（修改即时生效，无需重启）。
- **限制说明**：
  - 手柄**只能作触发方式**，不能作输出动作——Windows 下无驱模拟手柄需要 ViGEm / 虚拟总线驱动，与「单 exe 免安装、无驱」定位冲突，故未实现。
  - 键盘动作通过 `SendInput` 注入：对使用 DirectInput 的老游戏、带反作弊的网游可能无效或被拦截；部分游戏以管理员运行时本工具也需管理员权限。
  - `Alt+Tab`、`Win+D` 等系统组合已被 shell 处理，自定义录制可能抓不到，请直接用动作弹窗里的预设；Win 键组合若录制不到，建议改用 Ctrl / Alt / Shift + F 键。
  - 鼠标左 / 右键作触发会与日常点击同时触发（点哪都会带上宏），推荐侧键4 / 侧键5 / 中键，或叠加修饰键。
  - 手柄触发若使用面板导航键（A / B / LB / RB / Back 等），按下时可能同时触发一次面板导航；工具箱在宏触发后 260ms 内会忽略手柄导航，但仍建议优先用 LT / RT / L3 / R3 参与组合（如默认磁贴）。
  - 同一全局快捷键被系统或其它程序占用时会在面板顶部提示「磁贴快捷键被占用或无效」。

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
   ├─ main.rs                  入口：单实例互斥 + eframe 启动（无边框面板窗口 / 初始停屏外）
   ├─ native.rs                Win32 FFI：进程 / 线程 / 窗口 / 内存 / 注册表 / 共享内存 / ShellExecute
   ├─ store.rs                 Settings 与 FrozenRecord（PascalCase，兼容旧 JSON；只写一次 / 原子写入由数据目录保证）
   ├─ audio.rs                 WASAPI 会话静音（windows crate COM 接口）
   ├─ fridge.rs                冰箱核心：保护名单 / 反作弊扫描 / 冻结 / 解冻 / 异步 FridgeService
   ├─ monitor.rs               窗口扫描、目标选择、过滤
   ├─ input.rs                 XInput 后台线程 + 全局热键（冻结 / 锁帧 / 最多 64 个磁贴快捷键）/ 系统托盘隐藏窗口线程（启动气泡、右键菜单、后台 Raw Input 键盘）
   ├─ macros.rs                宏磁贴：模型与存储（macros.json）/ 手柄与鼠标触发引擎线程 / SendInput 动作执行
   ├─ companion.rs             ROG 控制中心联动侦测（前台 + EnumWindows + 几何启发式 + 诊断 probe）
   ├─ splash.rs                启动提示动画（Win32 分层窗口 + GDI，淡入淡出「掌机拓展工具箱 已启动」）
   ├─ appicon.rs               程序化生成 64×64 图标
   ├─ limiter/
   │  ├─ mod.rs                锁帧状态机（启动 / 测量 / 看门狗 / 自动恢复 / 记忆）
   │  ├─ shm.rs                共享内存布局（与 gtlimiter.c 一致）
   │  ├─ inject.rs             LoadLibraryW 远程注入（按 WOW64 选 x86/x64）
   │  └─ rtss.rs               RTSS 检测与全局帧率上限读写
   └─ ui/
      ├─ mod.rs                壳层 App：右侧停靠面板显隐 / 控制中心联动状态机 / 顶部标题 / 底部导航 / Toast / 热键录制遮罩 / 手柄键盘输入 / 重绘调度
      ├─ theme.rs              配色、字体（微软雅黑）、手绘矢量图标、几何焦点导航引擎 Nav
      ├─ widgets.rs            主题化控件：按钮、磁贴 tile、胶囊、开关、预设、滚动条
      ├─ pages.rs              控制台 / 游戏冰箱 / 帧率锁定 / 设置（窄版 384 pt 布局）
      └─ macro_page.rs         磁贴页：磁贴网格 / 编辑页（触发方式 + 操作列表）/ 动作选择弹窗 / 延迟弹窗
```

数据目录：`%LOCALAPPDATA%\GameToolbox`（`settings.json`、`frozen.json`、`macros.json`、`bin\gtlimiter_*.dll`）；首次启动会自动读取旧版 `%LOCALAPPDATA%\GameFridge` 下的数据。

## 为后续功能扩展

- **加一个页面**：在 `ui/mod.rs` 的 `Page` 枚举和 `draw_bottom_nav` 的 `items` 数组各加一项，再在 `draw()` 的 `match self.page` 调对应的 `page_xxx(ui, content)`；`LB/RB` 循环切页、焦点导航、Toast 会自动接上（v4.2 的 `Page::Macros` 与 `ui/macro_page.rs` 即按此接入，动态控件 id 用 `ids::dyn_off` 分段管理）。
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
- **Windows 11 默认会把新托盘图标收进任务栏溢出区（`^`）**：首次启动若没看到右下角图标，请点开 `^` 把工具箱图标拖到任务栏上；启动气泡也可能被「专注助手 / 通知设置」拦截，启动动画卡片不受影响。
- 面板为无边框置顶工具窗口：位置固定贴主显示器右侧工作区，不占任务栏、不进 Alt+Tab；关机 / 退出时自动把冰箱内游戏全部解冻并停止锁帧。
- 游戏以管理员身份运行时，本工具也需「以管理员身份运行」。
- 内置引擎仅支持 D3D11 / D3D9（通过 DXGI / D3D9 的 Present）；**Vulkan 或 OpenGL 游戏请切到 RTSS 引擎**，或直接用游戏内置的帧率上限。
- 内置引擎对带反作弊的游戏主动拒绝注入；在线游戏请自行评估风险，优先使用 RTSS / 游戏内限帧。
- RTSS 后端修改的是 RTSS 的**全局**帧率上限：关闭工具箱锁帧时会写回 0，会覆盖你在 RTSS 里手动设的全局上限。
- 退出工具箱会关闭当前锁帧、解冻冰箱里的游戏（自动恢复设置保留）；退出后已绑定的磁贴全局快捷键随之注销。
- 宏磁贴的全局快捷键在录制期间全部暂停，录制结束自动恢复；宏触发与输出依赖 Windows `RegisterHotKey` / `XInput` / `SendInput`，不同游戏 / 反作弊下的兼容性需按上面「限制说明」实测。
- 联动共存依赖 `WS_EX_NOACTIVATE` + 定时置顶 + 后台 Raw Input；若 ROG 控制中心被关闭时你正在录制热键，面板会保留而不自动收起，录制完成后再按需关闭即可。
- 未签名单 exe，首次运行可能触发 SmartScreen，选择「仍要运行」即可。