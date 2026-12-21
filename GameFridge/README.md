# GameFridge

从 [HaloDeck](https://github.com/Lokilankaaa/HaloDeck) 的「游戏冰箱」抽出核心逻辑做成的独立命令行工具，无任何第三方依赖，单个 exe 直接跑。

## 它到底做了什么

冻结一个进程 = 把它**所有线程挂起**，仅此而已。其余都是配套动作：

| 步骤 | 动作 | 说明 |
| --- | --- | --- |
| 1 | 白名单校验 | `explorer / dwm / csrss / winlogon / svchost` 等系统进程拒绝冻结 |
| 2 | 反作弊粗筛 | 扫目标 exe 目录 2 层内的文件名，命中 EAC / BattlEye / Vanguard / ACE / EAAC 等则拒绝 |
| 3 | WASAPI 静音 | 只静该 PID 的音频会话，不动系统主音量 |
| 4 | 最小化窗口 | `EnumWindows` + `ShowWindowAsync(SW_MINIMIZE)`，必须在挂起之前 |
| 5 | 挂起 | `OpenProcess` + `NtSuspendProcess`，进程内每个线程挂起计数 +1 |
| 6 | 回收工作集 | `K32EmptyWorkingSet`，必须在挂起之后，否则进程立刻把页踩回来 |
| 7 | 记账 | 写 `%LOCALAPPDATA%\GameFridge\frozen.json`，记录启动时间防 PID 复用 |

解冻时反过来：`NtResumeProcess`（最多 8 次，因为挂起计数是引用计数的）→ 校验全线程真的不再挂起 → 恢复声音 → 120ms 后还原窗口。

## 用法

```text
GameFridge                    双击或无参数：有冻结记录就全部解冻，否则冻结当前游戏
GameFridge freeze [PID]       冻结（省略 PID 用前台窗口进程）
GameFridge thaw   [PID]       解冻（省略 PID 全部解冻）
GameFridge list               列出有窗口的候选进程和内存占用
GameFridge status             查看冻结清单与挂起状态
```

选项：`--no-mute` `--no-minimize` `--no-trim` `--force`（忽略反作弊检测，仅单人模式）。

## 典型用法

```bat
:: 玩单机时想切出去看攻略
GameFridge list
GameFridge freeze 12345
:: ... 看完
GameFridge thaw 12345
:: 或者直接双击 GameFridge.exe，它会自己判断该冻还是该解
```

## 必须知道的限制

- **不减提交内存**。冻结只是把物理页换出（工作集变小），虚拟内存额度一分没少，救不了「内存不足」崩溃。
- **联机必掉线**。服务器那边照常跑，几秒就判定你离线。所以默认检测到反作弊就拒绝。
- **需要权限**。挂起高完整性进程（以管理员运行的游戏）时，本程序也必须以管理员运行，否则 `OpenProcess` 返回 0。
- **只冻一个进程**。启动器 + 本体分离的游戏，只会冻住你指定的那个。
- **不做快照**。断电重启后没有恢复状态，`frozen.json` 里的记录会被启动时校验规则丢弃。
- **`NtSuspendProcess` 是 ntdll 未文档化导出**，随 Windows 版本理论上可能变化。

## 与 HaloDeck 原实现的差异

- 去掉了 UI、托盘、全局热键、插件体系、`_runningGame` 状态机，改成命令行 + 前台窗口识别。
- 反作弊检测从「入库时扫全目录」简化为「冻结时扫 exe 同目录 2 层」。
- 增加了 `Thaw` 后的二次确认（原实现只看 8 次重试里成功过一次就报成功，会漏掉仍挂起的孤儿进程）。
- 持久化路径改为 `%LOCALAPPDATA%\GameFridge\frozen.json`。

## 从源码构建

```powershell
dotnet publish -c Release -r win-x64 --self-contained true ^
  -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true ^
  -p:EnableCompressionInSingleFile=true -o dist
```

产物 `dist\GameFridge.exe`，约 34 MB，自带 .NET 8 运行时，目标机不需要装任何东西。

## 未验证项

本项目在 Linux 上交叉编译完成，**没有在 Windows 实机运行过**。编译已通过，逻辑照搬 HaloDeck 的可运行实现，但 P/Invoke 与 COM 互操作（尤其 WASAPI 静音部分）需要你在真机验证一次；如果静音无效但挂起正常，问题基本在 `AudioMute.cs` 的接口 vtable 定义。
