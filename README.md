# GameToolbox 游戏工具箱（由 GameFridge 重构）

把 Windows 掌机（ROG Ally 等）最常用的游戏体验工具合进一个常驻托盘的单文件 exe；v4.1 起改为 **ROG Command Center 风格的右侧全高置顶面板**（约 32% 宽、100% 高、覆盖任务栏），点托盘图标或按呼出快捷键（v4.6 默认键盘 `Ctrl+Alt+T` 或手柄 `LB+RB+菜单`，可分别录制）时从屏幕右侧滑入：

- **游戏冰箱**（原有功能，逻辑来自 [HaloDeck](https://github.com/Lokilankaaa/HaloDeck)）：把游戏冻结进冰箱——挂起全部线程、静音、最小化并回收工作集内存；再点一下解冻，游戏从原地继续。
- **帧率锁定**：把游戏帧率稳定锁定到目标值（10–240 FPS，常用预设 30 / 40 / 45 / 60 / 90 / 120），降低掌机功耗、发热与风扇噪音。内置免安装的 Present 钩子引擎（D3D11 / D3D9），也支持切换到 RTSS 后端（兼容 Vulkan / OpenGL）。

**v4.x 使用 Rust + egui**：事件驱动刷新（手柄 / 热键 / 托盘线程主动唤醒）；面板隐藏时完全不绘制，只保留约 1 次/秒的心跳。旧的 WPF v3.0 源码归档在 [`legacy/wpf-v3/`](legacy/wpf-v3/)。

**v5.0 内存专项优化（界面不变）**：移除 eframe / glow(OpenGL) 与 GPU 驱动依赖，改用 **winit 0.30 + egui-winit + 自研 CPU 光栅渲染器**（u8 字模图集 + 32bpp DIB `BitBlt`，不再创建 OpenGL 上下文，exe 导入表已无 OPENGL32.dll）；系统字体由 `fs::read` 两份堆拷贝改为 **mmap 只读单份映射**（`FontData::from_static`，epaint/ab_glyph 直接引用映射内存）；界面零散字号收敛为 **14 档**（字模图集与 `FontImpl` 数量大减）；字模图集宽度限制为 2048；启动动画结束 / 面板收起后调用 `K32EmptyWorkingSet` 收缩工作集。后台内存目标由约 200MB 降到 **35–60MB 量级**（以 ROG Ally 真机任务管理器实测为准）。

**v5.1 面板打开时手柄独占**：面板展开期间，通过注入进目标游戏进程的 `gtpadblock_x64/x86.dll`（MinHook 钩 `XInputGetState / XInputGetStateEx / XInputGetKeystroke`）把游戏读到的手柄状态清零，手柄只操作工具箱，不再带动游戏角色 / 镜头 / 菜单；面板收起立即恢复，不装驱动、不改游戏文件。自动跳过反作弊进程与系统外壳 / 启动器；只拦截 XInput（DirectInput / Raw Input 等少数路径不在范围内）。

**v0.5.1 RTSS 锁帧修复 + 版本号重置**：自本版起版本号重新按 0.x 编号（上一版 5.1.0 即 0.5.1 的前身）。RTSS 后端改为由同 exe 的管理员辅助进程（`--rtss-helper`，首次启用/预启动弹一次 UAC）启动并控制 RTSS，写入 `FramerateLimit` 后读回 `Profiles\Global` 校验真实生效，失败不再假成功；辅助进程负责保活 RTSS、补回被重置的全局上限，并在停止锁帧 / 退出 / 主进程崩溃时恢复原值；已选 RTSS 且记住锁帧时会在工具箱启动阶段预启动 RTSS，保证它早于游戏启动。修复 RTSS → 内置引擎切换时未恢复 RTSS 全局上限的问题。
**v0.6.0 手柄操作细化 + 分层返回**：冰箱页手柄 **X = 切换自动**、**Y = 结束任务**（局部弹出确认框：**A 确认 / B 取消**，确认后 `TerminateProcess` 强制结束进程，冻结中的目标也可结束）；磁贴页手柄 **Y = 进入/退出编辑模式**，每个磁贴变成上方「编辑」/ 下方「删除」两个大按钮（普通模式整块点击直接执行，右上角保留「编辑」入口给触屏 / 鼠标）；**Esc / 手柄 B 改为按层级返回上一级**（弹窗 → 编辑页 → 磁贴编辑模式 → 顶层页面逐级后退），只有最外层页面才收起工具箱；点击面板外仍直接收起。
**v0.7.0 游戏识别增强（参考 HaloDeck RunningGameTracker / Handheld Companion ProcessManager）**：后台扫描 Steam（多库）/ Epic / GOG / Xbox 已安装游戏库并按 exe 路径匹配，窗口化、小体量、最小化的游戏也能稳定识别；`ApplicationFrameHost` 托管的 UWP / Xbox 全屏体验窗口解析为真正的应用进程；扩充启动器、浏览器、Xbox / Game Bar 外壳、办公与工具忽略名单，取消「全屏即游戏」；切到桌面 / 工具箱时不丢上一个存活游戏的目标；呼出面板前抓前景并放宽到 64 MB；找不到目标时显示「未检测到游戏」而不再随便抓列表第一项；目标卡 / 列表标注 `Steam / Epic / GOG / Xbox` 来源与「已最小化」。
**v0.7.1 界面文案精简**：删除首页 / 冰箱 / 锁帧 / 设置 / 磁贴 / 文件编辑 / 启动与录制遮罩里的说明性小字、操作提示卡与装饰性副标题；目标与列表元信息收敛为「平台 · 最小化 · 内存」，保留按钮、状态和必要数据；空出空间同步收紧卡片、弹窗与列表布局。

新增 **按进程静音**（只静音当前游戏）与 **自定义宏磁贴**（v4.2：小磁贴可增删，每个磁贴可绑定全局快捷键、鼠标或手柄组合键触发，顺序执行键盘组合键 / 鼠标点击滚轮 / 延迟；手柄无驱只能作触发）。界面参照 ROG 控制中心：深蓝灰底、大号方形磁贴、ROG 红高亮；v4.3 全局字体放大 1.2× 并重排布局；v4.4 移除 ROG 控制中心联动，改为独立的键盘 / 手柄呼出热键，新增可开关的滑入滑出 / 页面 / 按钮 / 弹窗动画，面板覆盖底部任务栏并置顶；v4.6 默认手柄呼出改为 `LB+RB+菜单`（只保留一套）、移除冻结 / 锁帧全局快捷键、去掉各页顶部标题行，并给磁贴新增**添加文件**（点击 = 双击打开文件）；v4.7 起**点击面板外任意位置直接关闭面板**（v0.6.0 起 Esc / 手柄 B 改为按层级返回上一级，只有最外层页面才收起；录制热键时仍只取消录制）；**v4.8 移除毛玻璃与透明度功能（恢复纯色不透明界面，设置页同步删除两行），并把启动提示动画改为在 eframe 主窗口内用 egui 绘制，修复 1080P 150% 缩放下动画全屏且不消失的问题**；**v4.9 新增长按冻结 3 秒 → 冻结完成后自动进入 3 秒全屏透明遮罩（中央大圆形倒计时 + 下方取消按钮，任意触屏 / 鼠标 / 键盘 / 手柄键取消）→ 倒计时结束自动系统睡眠**；底部五页导航（控制台 / 冰箱 / 锁帧 / 磁贴 / 设置），**触屏 / 手柄 / 键盘都可操作**（方向键或左摇杆 + A 确认 + B 返回上一级/最外层关闭 + LB·RB 切页 + X 刷新/冰箱切换自动 + Y 页面功能 + 数字 1–5）。启动时右下角播放「掌机拓展工具箱 已启动」提示动画后驻留托盘。

> 冻结逻辑来自 HaloDeck（GPL-3.0），因此同样以 **GPL-3.0** 发布，见 [LICENSE](LICENSE)。

## 目录结构

| 目录 | 说明 |
| --- | --- |
| [`GameToolbox/`](GameToolbox/) | **v0.7.1（当前版本；自 0.5.1 起按 0.x 编号）**：Rust + egui + winit + 自研 CPU 光栅，掌机拓展工具箱（托盘驻留 + 右侧约 32% 全高置顶面板 + 键盘/手柄呼出热键 + Esc/B 分层返回 + 点击外部直接关闭 + 可开关动画 + 面板打开时手柄独占 + 长按冻结 3 秒自动休眠倒计时遮罩），五页：控制台 / 游戏冰箱（X 切换自动、Y 结束任务）/ 帧率锁定 / 磁贴（快捷键 + 文件，Y 编辑模式：上编辑下删除）/ 设置，单 exe，锁帧 + 手柄独占 DLL 内嵌。详见 [GameToolbox/README.md](GameToolbox/README.md) |
| [`legacy/wpf-v3/`](legacy/wpf-v3/) | v3.0 归档：.NET Framework 4.8 + WPF 实现（保留备查） |
| [`GameFridge-Net48/`](GameFridge-Net48/) | v1.2，.NET Framework 4.8 + WinForms 手绘界面（历史版本） |
| [`GameFridge-GUI/`](GameFridge-GUI/) | v1.2，.NET 8 WinForms（历史版本） |
| [`GameFridge/`](GameFridge/) | 最早的命令行版（CLI，历史版本） |

## 构建

需要 Rust 工具链（stable）与 `x86_64-pc-windows-gnu` 目标，以及 llvm-mingw（Linux 云主机交叉编译）；脚本会自动处理 libgcc shim。

```bash
# 主程序（v0.6.0 GameToolbox，Rust + egui + 自研 CPU 光栅）
cd GameToolbox
./build-win.sh
# 产物：target/x86_64-pc-windows-gnu/release/GameToolbox.exe（单 exe，已内嵌 gtlimiter 与 gtpadblock 的 x64/x86 DLL）

# 仅在修改 native/gtlimiter.c 或 native/gtpadblock.c 后需要：重新交叉编译原生 DLL
cd GameToolbox/native && ./build.sh
```

## 使用须知

- 运行环境：Windows 10 1903+ / Windows 11，双击即用（不依赖 .NET）。
- 游戏以管理员身份运行时，本工具也需要「以管理员身份运行」。
- 冻结：挂起线程不会把数据写到虚拟内存，也不读写硬盘；内存吃紧时 Windows 可能把挂起进程的页面分页到页面文件，属系统正常行为。退出 / 关机 / 注销时自动解冻全部进程。
- 锁帧内置引擎只支持 D3D11 / D3D9，Vulkan / OpenGL 游戏请切到 RTSS 引擎；检测到反作弊特征的游戏会被内置引擎拒绝注入。RTSS 后端需安装 RTSS（RTSS 必须在游戏启动前运行）：首次选择/启用时会请求一次管理员授权（UAC）拉起 RTSS 辅助进程并自动启动 RTSS；之后保活、校验写入并在停止/退出时恢复原全局上限。
- 宏磁贴：支持快捷键 / 文件两类磁贴（文件磁贴点击 = 双击打开该文件）；手柄只能作触发、不能作输出（无驱限制）；键盘 / 鼠标输出走 `SendInput`，对 DirectInput / 反作弊游戏可能无效；鼠标左右键作触发会与日常点击叠加，推荐侧键或修饰键；`Alt+Tab` / `Win+D` 等请用动作弹窗预设，自定义录制可能抓不到系统组合。
- 数据目录：`%LOCALAPPDATA%\GameToolbox`（含 `macros.json`；首次启动自动读取旧版 `%LOCALAPPDATA%\GameFridge` 的设置与冻结记录；JSON 字段与旧版兼容）。
- v0.6.0 关闭 / 返回方式：点击工具箱外任意位置直接收起；Esc / 手柄 B 在二级页面、编辑页、弹窗、磁贴编辑模式中先返回上一级，只有在最外层顶层页面才收起面板；录制热键时 Esc / B 仍只取消录制。冰箱页 X 切换自动、Y 弹出结束任务确认（A 确认 / B 取消）；磁贴页 Y 进入编辑模式（磁贴上方「编辑」、下方「删除」，B 退出），普通模式整块点击执行。
- v4.6 呼出热键：键盘全局热键 `Ctrl+Alt+T`，手柄 **`LB+RB+菜单`**（只保留一套），均可在设置页分别录制；冻结 / 锁帧不再绑定全局快捷键；显隐 / 页面 / 按钮 / 弹窗有轻量动画，可在设置页一键关闭。面板高度覆盖任务栏并持续置顶。
- v4.8 移除了毛玻璃 / 透明度与对应设置行，界面恢复纯色不透明；启动提示动画改为与主面板同一个 eframe 窗口渲染（DPI 缩放一致、计时结束由主循环收回屏外），不再使用单独的后台 Win32 窗口。详细见 [GameToolbox/README.md](GameToolbox/README.md)。
- v4.9 长按冻结 3 秒 → 自动休眠：首页「游戏冰箱」磁贴或冰箱页「冻结」按钮支持鼠标 / 触屏、手柄 A、键盘 Enter/Space 长按 3 秒，冻结完成后弹出 3 秒全屏透明遮罩（整屏压暗 + 中央大圆形倒计时 + 下方取消按钮），期间点击屏幕任意处或按任意鼠标 / 键盘 / 手柄键即取消（游戏保持冻结），3 秒结束进入系统睡眠；取消不自动打开面板。
- v0.5.1 RTSS 锁帧：不再要求你手动先打开 RTSS——工具箱在主进程保持普通权限的前提下，通过一次 UAC 拉起 `--rtss-helper` 管理员辅助进程来启动/保活 RTSS、写入并校验全局帧率上限；如果游戏启动早于 RTSS，会在锁帧状态卡持续以琥珀色提示「重启游戏后生效」。
- v5.1 手柄独占：工具箱面板打开时，注入目标游戏进程的 `gtpadblock_*.dll` 会用 MinHook 把游戏读到的 XInput 状态清零（手柄只操作工具箱，不移动角色/镜头/不触发游戏菜单），B / Esc / 点击外部收起面板后立即恢复；不需要驱动、不改游戏文件。自动跳过带反作弊特征的游戏；游戏以管理员运行时工具箱也需管理员权限（首次打开会提示）。仅覆盖 XInput 游戏，DirectInput / Raw Input / 厂商桌面映射不在范围内。
- v5.0 内存优化：移除 eframe/glow(OpenGL) 改用自研 CPU 光栅（32bpp DIB `BitBlt`）；系统字体 mmap 只读单份映射；字号档位 30+ → 14 档；图集宽 2048；面板收起 / 启动动画结束后 `K32EmptyWorkingSet` 收缩工作集。界面布局、配色、全部功能与快捷键保持不变；由于改为 CPU 绘制，动画与静置重绘均走内存位图，不再占用显存与显卡驱动内存。发布包中不含显卡驱动依赖，首次打开若文字/动画位置异常请反馈真机截图。
- 未签名的 exe，首次运行可能触发 SmartScreen，选择「仍要运行」即可。

## 致谢

- 冻结机制、线程挂起、WASAPI 静音思路来自 [Lokilankaaa/HaloDeck](https://github.com/Lokilankaaa/HaloDeck)；
- 帧率锁定方案参考 Handheld Companion（RTSS 接口用法）与 RivaTuner Statistics Server；
- 界面基于 [egui](https://github.com/emilk/egui) 与 [winit](https://github.com/rust-windowing/winit)，v5.0 起使用自研 CPU 光栅渲染；
- v5.1 手柄独占使用 [MinHook](https://github.com/TsudaKageyu/minhook)（BSD-2-Clause，许可证随源码放在 `GameToolbox/native/minhook/LICENSE.txt`）。