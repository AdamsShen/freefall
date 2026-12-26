# Windows 富客户端发布验证手册

本手册验证 Live 双向音频、富浮层和完整历史是否达到发布门禁。计划与 Checklist
见 `implementation-plan-live-overlay-history.md`。只有附录记录表和计划 Checklist
同时勾选，才能把对应功能标为可发布。

## 1. 固定基线

在仓库根目录启动，Rust 命令在 `clients` workspace 运行：

```powershell
cd clients\windows-app
cargo test
node --check ui/app.js
cd ..
cargo test -p freefall-protocol -p freefall-client-core
cargo check -p freefall-windows
```

Windows 客户端的 `cargo test` 必须全部通过。不要为了让实机失败消失而跳过测试。

真实 Python brain 端到端（脚本化 fake 模型、fake STT 和 fake Live 后端，无网络、
无密钥）：

```powershell
# 仍在 clients 目录
$env:PYTHONPATH = (Resolve-Path ..\src).Path
$env:FREEFALL_PYTHON = 'python'
cargo test -p freefall-client-core --test brain_e2e
Remove-Item Env:FREEFALL_PYTHON, Env:PYTHONPATH -ErrorAction SilentlyContinue
cd clients\windows-app
```

未设置 `FREEFALL_PYTHON` 时 `brain_e2e` 的测试只打印 skipped 并返回，不能作为
真实 brain 链路证据。`text_voice_and_fake_live_are_serial_on_one_session` 验证
同一会话内文本任务、push-to-talk 和 `fake:live` 串行，以及 Activity、用户/模型
转写、24 kHz 语音包、停止后的无残留播放；真实 provider 仍需第 5 节。

Windows worker 跨层门禁（真实 Python fake brain、真实 Windows controller/history
和真实 SessionWorker 状态机；捕获与音频是 fake OS 后端）：

```powershell
cd windows-app
$env:PYTHONPATH = (Resolve-Path ..\..\src).Path
$env:FREEFALL_PYTHON = 'python'
cargo test real_brain_text_voice_and_fake_live_are_serial_through_the_windows_worker -- --nocapture
Remove-Item Env:FREEFALL_PYTHON, Env:PYTHONPATH -ErrorAction SilentlyContinue
```

通过条件是：快捷键按下先取得一帧上下文，再送 PCM；松开后 fake STT 得到
“search”并写入完整历史；同一会话随后完成文本任务；fake Live 产生 Activity、
最终转录和语音包且停止后无输出；断开时历史保留，重连后可继续第三个任务。未设置
`FREEFALL_PYTHON` 时测试会直接返回，不能记为通过。

## 2. 启动、WebView2 和事件桥

```powershell
cd clients\windows-app
cargo build
.\scripts\poc-smoke.ps1
```

通过条件：

- 第一段在未设置 `FREEFALL_FEATURES` 时运行：日志出现 `overlay_disabled`，
  且不能出现 `overlay_ready`，证明关闭开关不会创建原生浮层。
- 隐藏启动没有创建可见主窗口。
- 托盘、原生浮层、快捷键线程和 WebView2 均启动。
- `poc_check_passed` 中存在 `event_bridge`，且实际同意变更通过 Tauri 事件更新。
- 按下快捷键后日志出现 down/up。
- WebView2 版本不是 `missing` 或 `0.0.0.0`。

安装链另在一台没有 WebView2 的干净 Windows 虚拟机执行
`packaging\build-poc-msi.ps1`，安装后检查：

```powershell
Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -ErrorAction SilentlyContinue
```

记录 MSI 文件哈希、系统版本、安装前运行时状态、安装结果和首次启动结果。不要把
个人机器上的 WebView2 当安装链证据。

当前自动化构建证据只能证明安装包内容和调度逻辑，不能替代上述干净机门禁：

- `target/poc-msi/Freefall.msi` 使用最新 release 二进制构建，SHA256 为
  `D1AF4F9CE9B5A0A60669431C2F5ED75F08E41680E28F02FA3CD5447D96ED9EB7`。
- 安装包产品名为 `Freefall`，默认安装目录为
  `%LOCALAPPDATA%\Freefall`；管理式解包中的可执行文件与 release 二进制哈希一致。
- 内嵌的 `MicrosoftEdgeWebView2Setup.exe` SHA256 为
  `63E5BF691A7EF836950A28AB98DCA63A0572BDADABE15A69588E61CF7F1812A1`，
  Authenticode 状态为 `Valid`，签名主体为 Microsoft Corporation。
- WiX 反编译结果包含 `Binary Id="WebView2Bootstrapper"` 和
  `CustomAction Id="InstallWebView2"`；该 deferred action 执行
  `/silent /install`，由运行时存在性及版本条件保护，并调度在
  `InstallFiles` 之后。
- 管理式解包包含 `freefall-windows-app.exe`。这只证明 MSI 携带最新程序与
  bootstrapper；当前验证机已安装 WebView2，因此仍不能勾选“无运行时干净机安装
  通过”。

## 3. Capture Gate

该命令运行实际 Tauri 可执行文件、DirectComposition 浮层和生产 WGC 捕获后端，
生成最终发送编码前的 JPEG：

```powershell
cd clients\windows-app
cargo build
$dir = Join-Path (Get-Location) 'target\capture-gate-release'
New-Item -ItemType Directory -Force $dir | Out-Null
$env:FREEFALL_FEATURES = 'rich_overlay'
$env:FREEFALL_CAPTURE_GATE_DIR = $dir
$env:FREEFALL_POC_LOG = Join-Path $dir 'gate.log'
.\target\debug\freefall-windows-app.exe --capture-gate
Get-Content (Join-Path $dir 'gate.log')
Get-ChildItem $dir
```

逐张打开 JPEG，通过条件：

- `allowed-with-drawing.jpg` 中能看到 `(120,120)` 开始的 240x120 黄色高亮。
- `allowed-after-panic.jpg` 与 `allowed-after-recovery.jpg` 中，高亮、Answer 卡片、
  中文和英文文字及代码块仍然完整。
- `allowed-after-clear.jpg` 中对应区域没有高亮。
- `excluded-with-drawing.jpg` 中没有高亮。
- `private-with-drawing.jpg` 中没有高亮，即使调用参数同时要求“模型可见绘图”。
- 四张图的状态层区域都没有 Freefall 状态胶囊。

任一张不符合时，OVL-06 保持失败，禁止开放“模型看见绘图”。不要用窗口样式位、
截图工具中的“可见”或开发日志代替最终捕获帧。

Gate 还会在清除后断言场景为空且绘图层窗口已隐藏，并作废 WGC 的上一帧缓存。
因此 `allowed-after-clear.jpg` 检查的是清除后重新取得的原生帧；若再出现旧高亮，
应视为捕获新鲜度回归，不能只重启应用后重试。

同一 Gate 还强制渲染线程 panic 并重建 D3D/Direct2D 设备。日志中的
`capture_gate_stage` 必须依次包含 `allowed_captured`、`panic_restarted`、
`panic_captured`、`renderer_rebuilt`、`recovery_captured`、`clear_captured`、
`excluded_captured`、`private_captured` 和 `frames_written`。Gate 的 60 秒
watchdog 只用于终止真正挂死的调试进程，失败时不能通过延长超时掩盖。

最终发布需为默认硬件路径、WARP 和 layered 回退分别生成独立证据目录。每套结束且
进程退出后再启动下一套：

```powershell
$env:FREEFALL_OVERLAY_BACKEND = 'warp'
.\target\debug\freefall-windows-app.exe --capture-gate

$env:FREEFALL_OVERLAY_BACKEND = 'layered'
.\target\debug\freefall-windows-app.exe --capture-gate
```

再用不存在的字体族运行一次 DirectWrite 回退：

```powershell
$env:FREEFALL_OVERLAY_FONT = 'DefinitelyMissingFreefallFont'
.\target\debug\freefall-windows-app.exe --capture-gate
```

每次都应检查日志中的 `overlay_ready` 后端值和上述阶段，并打开新生成的 JPEG。
缺失字体场景只证明 DirectWrite 回退路径，不替代安装矩阵中的真实字体移除测试。
全部后端完成后清除 `FREEFALL_FEATURES`、`FREEFALL_CAPTURE_GATE_DIR`、
`FREEFALL_POC_LOG`、`FREEFALL_OVERLAY_BACKEND` 和 `FREEFALL_OVERLAY_FONT`。

## 3.1 Interaction Gate

该命令用真实 `SendInput` 鼠标事件验证浮层的点击策略：默认穿透、只有登记矩形
吞点击、点击不抢焦点。需要可交互桌面，运行期间不要移动鼠标或点击。

```powershell
cd clients\windows-app
cargo build
$dir = Join-Path (Get-Location) 'target\interaction-gate-release'
New-Item -ItemType Directory -Force $dir | Out-Null
$env:FREEFALL_FEATURES = 'rich_overlay'
$env:FREEFALL_POC_LOG = Join-Path $dir 'gate.log'
.\target\debug\freefall-windows-app.exe --interaction-gate
Get-Content (Join-Path $dir 'gate.log')
```

通过条件（退出码 0，日志出现 `interaction_gate passed`）：

- 先看到探针自检成功，再看到 `outside_click_reached_native_window`：浮层外点击
  到达下方原生探针，浮层不产生动作，前台窗口不变。
- `card_body_click_reached_native_window`：卡片主体（非登记区域）点击同样到达
  探针，证明不是整张卡片都吞点击。
- `registered_button_hit` 后看到 `copy_button_copied_without_focus_change`：点击
  Copy 登记区后剪贴板得到卡片文本，探针不增加点击，不产生 `draw.event`，前台
  窗口不变。
- `pass_through_restored`：移出登记区后点击再次到达探针。
- `dismiss_button_reported_without_focus_change`：点击关闭登记区后产生
  `dismissed` 的 `draw.event`（调试代次增加），探针不增加点击，前台窗口不变。
- 日志 `overlay_ready` 为预期后端。默认 DirectComposition 与
  `$env:FREEFALL_OVERLAY_BACKEND = 'layered'` 各运行一次，结束后清除该环境变量。

Gate 会先保存并尽量恢复原剪贴板文本。它会创建全屏原生浮层并注入系统级鼠标输入，
只能在测试桌面或无人值守会话执行，不能在用户正在操作的桌面上并行运行。
DirectComposition 窗口必须同时带 `WS_EX_LAYERED` 与
`WS_EX_NOREDIRECTIONBITMAP`：仅 `WS_EX_TRANSPARENT` 对
`WS_EX_NOREDIRECTIONBITMAP` 顶层窗口不参与跨进程命中测试，`WM_NCHITTEST`
返回 `HTTRANSPARENT` 也只在同线程窗口间继续查找。Windows 10 仍需在安装矩阵
机器上复跑该 Gate。
完成后清除 `FREEFALL_FEATURES`、`FREEFALL_OVERLAY_BACKEND` 和
`FREEFALL_POC_LOG`。

## 4. 真实音频矩阵

每组使用 `FREEFALL_FEATURES=live_duplex` 启动，并连接测试 brain。凭据只从当前
进程环境或系统安全存储读取，不写入命令日志。

### 4.1 端点和生命周期

对以下每个端点执行一次：

1. 内置麦克风和笔记本扬声器。
2. 有线耳机及麦克风。
3. 蓝牙耳机及麦克风。
4. USB 耳机及麦克风。
5. 外接扬声器；记录驱动是否启用回声消除，不假设已启用。

每个端点依次验证：持续说话、模型说话时插话、工具执行时插话、点击停止、断网、
重连。通过条件：

- brain 确认启动前，采集状态是 starting，WASAPI 不打开。
- 打断、停止或断线后两个渲染缓冲周期内没有旧模型语音。
- 恢复后当前代次的后续语音能继续播放；恢复本身不会误推进代次。
- 日志只出现端点、格式、队列峰值、恢复和错误码，不出现 PCM 或转录原文。

每个端点还须验证一次 push-to-talk：

1. 先同意、连接并启用 `live_duplex`，然后按住 `Ctrl+Shift+Space` 说一段短词。
2. 日志必须先证明取得上下文帧，随后才出现该次 `input.audio` PCM 分块。
3. 松开后必须发送 `input.audio.end`，其中的指针坐标与当场物理光标位置一致。
4. 结束后 capture 和 render 均关闭；后续无输入事件，也没有残留播放。
5. 在按住期间分别启动 Live、停止任务和断开连接，语音必须立即取消并释放端点，
   不得继续发送 PCM。

自动门禁
`real_brain_text_voice_and_fake_live_are_serial_through_the_windows_worker`
已用 fake OS 后端验证上述顺序和所有权逻辑；本节仍需在每类真实端点上取得日志与
可听结果，不能以 fake 结果代替。

### 4.2 拔插、默认变化、音频服务重启、睡眠

在 Live 运行中分别执行：

```powershell
# 拔掉正在使用的 USB/耳机后等待至少 5 秒
# 重新插入，检查 audio_recovering -> audio_recovered

# 在 Windows 设置中改变默认输入或输出设备

Restart-Service Audiosrv

# 让机器睡眠并唤醒
```

恢复失败时界面必须显示静音状态，不能继续显示正在播放；后台每秒重试，恢复前不
接受旧播放。记录每次操作前后设备名、状态迁移、恢复时间和是否有残音。

### 4.3 30 分钟基线

先运行一次真实共享模式端点基础 Gate：

```powershell
cargo test real_wasapi_gate_opens_captures_plays_silence_and_releases -- --ignored --nocapture
```

它只证明默认输入/输出能在同一专用线程打开、捕获出帧、播放静音、拒绝旧代次并在
停止时释放。输出只包含块数、字节数和诊断类别，不含 PCM。该 Gate 通过不代表
拔插、默认变化、Audiosrv、睡眠、公共扬声器回声或真实 provider 已通过。

先用假音频设备和假 brain 运行确定性的资源和代次 soak：

```powershell
$env:FREEFALL_SOAK_SECONDS = '1800'
cargo test -- --ignored live_controller_soak_keeps_audio_and_worker_resources_bounded --nocapture
```

该测试以 50 Hz 注入 20 ms PCM16，期间持续播放、排空和周期性推进播放代次，并
比较预热后的私有内存、句柄和线程数。默认门限为私有内存增长不超过 48 MiB、
句柄增长不超过 16、线程增长不超过 4，结束时音频输出为空且采集和渲染均已关闭。
短时 `FREEFALL_SOAK_SECONDS` 只用于调试，不能替代 1800 秒门禁。

自动 soak 通过后，再执行下面的真实进程检查；它用于覆盖真实 provider、设备事件、
WebView 和桌面捕获，不能用假设备结果替代。

选择至少一个真实 provider 和一个假 provider 各运行 30 分钟，期间交替静默、
说话、打断和屏幕变化。开始和结束取同一进程：

```powershell
$app = Get-Process freefall-windows-app
$app | Select-Object Id, HandleCount, @{n='Threads';e={$_.Threads.Count}}, WorkingSet64
```

通过条件：

- 输入队列不超过 32 帧，诊断中的队列峰值不持续增长。
- 线程数在预热后稳定，没有每会话或每设备故障新增线程。
- 句柄和内存没有无上界增长；偶发分配需在报告中解释，不能只写“看起来正常”。
- 连续 30 分钟无旧代次播放、卡死、崩溃和 WebView 轮询风暴。

## 5. 真实 Live provider

分别配置 Gemini Live 和 OpenAI Realtime。示例配置名以仓库 `freefall.toml` 和
brain 文档为准；密钥放在环境变量 `GEMINI_API_KEY`、`OPENAI_API_KEY`，不得写入
报告。

每个 provider 执行：

1. 正常连续对话两分钟。
2. 模型说话时人声打断。
3. 工具调用执行时人声打断，确认后续工具和旧语音都停止。
4. 工具调用中点击确认，同时插话。
5. 点击停止，再立即开始新会话。
6. 在模型说话时断网 10 秒再恢复。

通过条件是没有旧语音尾音、没有重复工具执行、停止不依赖网络确认、UI 的
Activity、最终/非最终转录、provider、fps 和 audio rate 与后端事件一致。

## 6. 回声门

对耳机、笔记本扬声器和外接扬声器分别做 10 分钟静默和 10 分钟轮替说话：

- 记录模型说话但用户静默时被误判 `interrupted` 的次数。
- 记录用户插话到模型静音的时间、模型停止后尾音和下一句是否被截断。
- 比较默认端点和 communications 端点，以及驱动提供的回声处理。

耳机通过不代表公共扬声器通过。公共扬声器存在误打断时，发布决定只能是增加经过
验证的回声处理，或把“推荐使用耳机”写成明确产品约束；不得通过提高打断阈值伪造
通过。

## 7. 富浮层实机矩阵

覆盖单屏和双屏，缩放组合包含 100%/125%/150%/200%，并测试副屏位于主屏左侧的
负坐标。每项检查：

- box、highlight、circle、ellipse、line、arrow、stroke、step、label、card、
  text、pen、marker、erase 和 answer 的位置、裁剪、Z 顺序与文字。
- 关闭、清除、移动、pause/resume、TTL、复制和 `draw.event`；浮层点击不能让
  Rust 误判为用户接管任务。
- 默认全穿透；只有卡片按钮和关闭区域吞点击；Esc Esc 始终到达安全路径。
- 移动显示器、改变缩放或分辨率后，下一帧坐标正确且无残影。
- 打开 RDP、断开 RDP、触发 GPU 设备丢失、重启 DWM、移除字体后浮层恢复或降级；
  session、捕获、快捷键和停止能力不受影响。
- 静止场景没有 16 ms 周期刷新；动画有限且在减少动态效果下直接到达终态。

每个矩阵单元保存配置、预期、实际、截图/日志路径和结论。字体和布局必须看真实
快照，不能只测固定矩形。

## 8. 历史与隐私

自动测试已覆盖乱序、重复、迟到、200 条、schema 保护、损坏隔离、原子保存、
键入/密码哨兵与 Dry-run 重放。实机仍需：

- 强制结束进程后重启，未完成任务只结束一次且保留步骤。
- 只读历史目录和磁盘不足时应用继续工作，界面显示保存失败。
- 搜索、详情、复制脱敏日志和 Dry-run 重放与重启前一致。
- Popover 和 History 在重连后来自 controller snapshot，不依赖页面内存。
- 扫描历史文件、临时文件和诊断日志，确认测试哨兵为零命中。

### 8.1 性能门禁

```powershell
cd clients\windows-app
cargo build
.\scripts\performance-gate.ps1
cargo test loading_and_searching_a_full_history -- --nocapture
```

`performance-gate.ps1` 启动真实 Tauri 进程并打开主窗口，读取日志时间戳，再对
已加载 WebView 的空闲进程采样 10 秒；结果写入
`target/performance-gate/summary.json`。当前门限是浮层/托盘/快捷键/首次窗口各
不超过 5 秒、WebView ready 不超过 8 秒，空闲采样私有内存增长不超过 16 MiB、
句柄增长不超过 16、线程增长不超过 4、CPU 不超过 1 秒。环境低于门限不代表可以
放宽；应先调查线程、句柄、定时器或资源是否泄漏。历史测试使用 200 条、每条
40 步，加载、搜索和脱敏日志合计不得超过 2 秒。

### 8.2 诊断白名单

字段表和调用点审查结论保存在 `docs/diagnostics-whitelist.md`。每次改变诊断字段
都运行：

```powershell
cargo test diagnostics_and_history_never_persist -- --nocapture
```

该测试只能证明被测落盘路径没有哨兵泄漏；新增日志调用或错误 detail 时仍必须
逐项更新白名单，不能只依赖测试通过。

## 9. 开关、降级和回滚

用 `FREEFALL_FEATURES` 只启用所需功能：

```powershell
$env:FREEFALL_FEATURES = 'history_v2'
$env:FREEFALL_FEATURES = 'live_duplex,history_v2'
$env:FREEFALL_FEATURES = 'rich_overlay,history_v2'
```

开关在启动时读取，禁用或重新启用都通过退出后改配置再启动生效，不是运行时热切换。
服务端也必须守住同样的边界，不能只依赖界面隐藏或 Tauri command gate：

```powershell
cargo test disabled_live_and_history_are_inert -- --nocapture
.\scripts\poc-smoke.ps1
```

第一个测试证明关闭 Live 时音频工厂打开数为 0，关闭历史时不读取或覆盖已有
`history.json`，重新启用后能恢复原记录。第二个脚本第一段证明关闭
`rich_overlay` 时不会创建原生浮层。界面层不显示功能，session 也不请求绘图或
Live 音频。

发布回滚不允许删除用户历史或音频设备配置：

- Live 故障：先点击停止，再以不包含 `live_duplex` 的标志重启。确认采集和渲染
  端点已释放。
- 浮层故障：关闭“模型可见绘图”，再以不包含 `rich_overlay` 的标志重启。确认
  原生浮层窗口消失、鼠标全穿透且没有残影。
- 历史故障：以不包含 `history_v2` 的标志重启；保留 JSON 文件，不覆盖未知
  schema。修复后再启用。

每项独立禁用都不能阻止托盘、快捷键、session、停止路径和其他已启用功能。

## 10. 发布签署

| 门禁 | 证据 | 结论 | 执行人/日期 |
|---|---|---|---|
| 自动测试与事件桥 |  |  |  |
| Capture Gate 最终帧 |  |  |  |
| Audio Gate 三类端点 |  |  |  |
| 30 分钟资源基线 |  |  |  |
| Gemini Live |  |  |  |
| OpenAI Realtime |  |  |  |
| 多屏/DPI/RDP/GPU |  |  |  |
| Windows 10/11 安装 |  |  |  |
| 隐私哨兵与回滚 |  |  |  |

结论只写“通过”“失败”或“未执行”。失败和未执行均阻断对应发布范围。
