# GameToolbox 游戏工具箱（由 GameFridge 重构）

把 Windows 掌机上最常用的两个「游戏体验」工具合进一个单文件 exe：

- **游戏冰箱**（原有功能，逻辑来自 [HaloDeck](https://github.com/Lokilankaaa/HaloDeck)）：把游戏冻结进冰箱——挂起全部线程、静音、最小化并回收工作集内存；再点一下解冻，游戏从原地继续。
- **帧率锁定**：把游戏帧率稳定锁定到目标值（10–240 FPS，常用预设 30 / 40 / 45 / 60 / 90 / 120），降低掌机功耗、发热与风扇噪音。内置免安装的 Present 钩子引擎（D3D11 / D3D9），也支持切换到 RTSS 后端（兼容 Vulkan / OpenGL）。

**v4.0 起改用 Rust + egui 重写界面**：GPU 直接绘制、事件驱动刷新（后台手柄/热键线程主动唤醒）、去掉 WPF 的模糊阴影与高频 UI 线程重算，空闲时只有约 2 次/秒的心跳，操作滑动与页面切换更跟手。旧的 WPF v3.0 源码归档在 [`legacy/wpf-v3/`](legacy/wpf-v3/)。

界面仍是深色单 exe，按 7 寸掌机屏与手柄操作设计：**触屏 / 手柄 / 键盘都可操作**，几何焦点导航（方向键或左摇杆 + A 确认 / B 返回 / LB·RB 切页 / X 刷新 / Y 页面功能），小屏启动自动铺满工作区。

> 冻结逻辑来自 HaloDeck（GPL-3.0），因此同样以 **GPL-3.0** 发布，见 [LICENSE](LICENSE)。

## 目录结构

| 目录 | 说明 |
| --- | --- |
| [`GameToolbox/`](GameToolbox/) | **v4.0（当前版本）**：Rust + egui/eframe，多页面工具箱（总览 / 游戏冰箱 / 帧率锁定 / 设置），单 exe，锁帧 DLL 内嵌。详见 [GameToolbox/README.md](GameToolbox/README.md) |
| [`legacy/wpf-v3/`](legacy/wpf-v3/) | v3.0 归档：.NET Framework 4.8 + WPF 实现（保留备查） |
| [`GameFridge-Net48/`](GameFridge-Net48/) | v1.2，.NET Framework 4.8 + WinForms 手绘界面（历史版本） |
| [`GameFridge-GUI/`](GameFridge-GUI/) | v1.2，.NET 8 WinForms（历史版本） |
| [`GameFridge/`](GameFridge/) | 最早的命令行版（CLI，历史版本） |

## 构建

需要 Rust 工具链（stable）与 `x86_64-pc-windows-gnu` 目标，以及 llvm-mingw（Linux 云主机交叉编译）；脚本会自动处理 libgcc shim。

```bash
# 主程序（v4.0 GameToolbox，Rust + egui）
cd GameToolbox
./build-win.sh
# 产物：target/x86_64-pc-windows-gnu/release/GameToolbox.exe（单 exe，已内嵌 gtlimiter_x64/x86.dll）

# 仅在修改 native/gtlimiter.c 后需要：重新交叉编译 gtlimiter DLL
cd GameToolbox/native && ./build.sh
```

## 使用须知

- 运行环境：Windows 10 1903+ / Windows 11，双击即用（不依赖 .NET）。
- 游戏以管理员身份运行时，本工具也需要「以管理员身份运行」。
- 冻结：挂起线程不会把数据写到虚拟内存，也不读写硬盘；内存吃紧时 Windows 可能把挂起进程的页面分页到页面文件，属系统正常行为。退出 / 关机 / 注销时自动解冻全部进程。
- 锁帧内置引擎只支持 D3D11 / D3D9，Vulkan / OpenGL 游戏请切到 RTSS 引擎；检测到反作弊特征的游戏会被内置引擎拒绝注入。RTSS 后端需安装 RTSS 并先于游戏启动。
- 数据目录：`%LOCALAPPDATA%\GameToolbox`（首次启动自动读取旧版 `%LOCALAPPDATA%\GameFridge` 的设置与冻结记录；JSON 字段与旧版兼容）。
- 未签名的 exe，首次运行可能触发 SmartScreen，选择「仍要运行」即可。

## 致谢

- 冻结机制、线程挂起、WASAPI 静音思路来自 [Lokilankaaa/HaloDeck](https://github.com/Lokilankaaa/HaloDeck)；
- 帧率锁定方案参考 Handheld Companion（RTSS 接口用法）与 RivaTuner Statistics Server；
- 界面基于 [egui / eframe](https://github.com/emilk/egui)。