# Windows Tauri 客户端：Live 双向音频、语音回复、富浮层与历史遥测执行计划

状态：Live、富浮层、历史与 Reply voice 的基础自动验证完成；Reply voice 已实现默认关闭的 Windows 本机 SAPI、指定系统语音、OpenAI 流式 PCM16 假服务链路、Windows 凭据管理器、首段播放前本机回退、有界队列、试听和立即停播，但真实云端密钥、真实可听播放与设备矩阵尚未完成；真实音频端点、Gemini/OpenAI/Qwen Live 真实连接、多屏/DPI/RDP 和安装矩阵门禁尚未通过
适用范围：Windows x64 的 Tauri/WebView2 + HTML/CSS + Rust 客户端  
基线：`clients/windows-app` POC、`clients/core`、`clients/protocol`、现有 Win32 后端和 Python brain  
目标：四项能力达到可发布质量，而不是只提供演示入口

## 1. 结果定义

本计划交付：

- **Live 双向音频**：连续麦克风输入、模型语音播放、实时屏幕帧、转录和活动状态、语音打断，以及停止或断链后立即清除旧音频。
- **语音回复（Reply voice / Spoken replies）**：普通任务的回答默认只显示在屏幕上；用户可在设置中启用本机离线朗读或可选 OpenAI 流式语音，按顺序朗读回答，并在说话快捷键、Esc、停止、断线或 Live 接管时立即停播且不残留旧音频。
- **富浮层**：不抢焦点、默认点击穿透的原生浮层；支持全部绘制类型、步骤、便签和答案卡片、动画、关闭、清除、TTL 和 `draw.event` 回报。
- **完整历史遥测**：跨重启保存任务、模式、步骤、确认等待和六阶段耗时；支持搜索、详情、复制脱敏日志和 Dry-run 重放。

以下工作不在本计划内，但要保留接口：

- 本地 Whisper/Parakeet/Canary 的运行时和模型下载。
- 自动更新、首次引导及与语音回复无关的常规设置页面。
- 主窗口视觉重构及 Python brain 的模型实现。

## 2. 不可破坏的边界

- Tauri 主线程只负责窗口；MTA COM 初始化只能发生在后台 session、捕获和音频线程。
- Python brain 继续负责实时模型、屏幕理解、安全门和工具调度，Rust 不复制这些逻辑。
- 音频 PCM 和截图不进入 WebView。WebView 只接收有界的转录、状态、任务和历史 DTO。
- 富浮层使用原生 Win32 窗口，不把整个桌面覆盖区变成常驻 WebView2。
- 安全决定由 Rust core 或 brain 作出；前端不能自行确认、放行或修改历史耗时。
- 麦克风数据、模型语音、截图、键入文本和密码不得进入普通日志或未脱敏的持久化文件。
- Reply voice 是独立于 Live 的输出设置：默认关闭，关闭时回答只显示；Live 启动后由 Live 独占音频输出，Reply 队列必须先停播并清空。
- Reply voice 的朗读文本只存在于 Rust/brain 与音频引擎之间有界队列；不得写入任务历史、诊断或普通日志，WebView 不能接触 PCM 或 API key。

## 3. 现状与真正缺口

### Live

已有：

- Python brain 支持 Gemini Live 和 OpenAI Realtime，包含服务端 VAD、工具取消和语音打断。
- Brain 协议使用 24 kHz、单声道、PCM16 音频；输出为二进制媒体帧。
- `clients/core` 已有 `send_audio`、`end_audio`、Live 启停和输出语音事件。
- Windows 捕获后端可以持续提供变化帧。

缺口：

- 现有 Windows 声音路径以短录音和固定短语识别为主，没有连续双向流。
- 输出 PCM 没有客户端播放代次和媒体序号，停止后可能继续播放已排队语音。
- 没有共享模式采样转换、抖动缓冲、设备拔出恢复和完整的 Live 错误状态。
- 扬声器回声还未在目标硬件上验证，不能预先宣布已解决。

### 富浮层

已有：

- 原生分层窗口已经做到点击穿透、不抢焦点、置顶和捕获排除。
- 已有 point、circle、rect、arrow 和状态标记。
- UIA、键鼠监控、密码区域识别和安全遮罩可以复用。

缺口：

- GDI 绘制不足以支持抗锯齿矢量、半透明主题、卡片排版、图文答案和流畅动画。
- 当前只有一层和一种捕获排除策略，不能分别控制状态组件与绘图。
- 缺少绘制状态机、布局、命中测试、TTL、用户关闭、坐标换算和 `draw.event`。
- 无交互形状时应穿透，有按钮或关闭目标时又不能误操作下面的应用。

### 历史遥测

已有：

- Brain 的 `ClockReport` 包含六类耗时字段。
- macOS 已定义任务、步骤、确认等待、200 条保留和历史操作语义。

缺口：

- Rust 协议层尚未把任务、命令结果和计时事件全部变成稳定强类型。
- 会话内 task ID 和 cmd ID 会重复，必须用“会话 ID + 任务 ID”和“会话 ID + 命令 ID”关联。
- 缺少乱序归并、确认等待、崩溃后收尾、迁移、原子保存和脱敏测试。

### 语音回复

已有：

- macOS 端已定义 `SpeechSettings`：默认关闭、本机/OpenAI 两种引擎、语音和语速选择，并可在设置中试听。
- macOS 端对每条 `say` 行按顺序排队朗读；本机引擎不联网，OpenAI 引擎使用已保存的密钥流式返回 24 kHz 单声道 PCM16，无密钥或首块失败时可回退本机语音。
- macOS 端在按住说话、Esc、停止和其他主动中断时立即停播并清空队列。

缺口：

- Windows 客户端现已具备 Reply voice 设置、本机和 OpenAI 引擎选择、Windows 指定系统语音、凭据管理器、有界队列、播放代次、试听、首段播放前回退和立即停播；真实云端请求、真实可听设备和设备矩阵验收尚未完成。
- 尚无本机语音包语言检测、语速映射、缺少目标语言语音时的明确提示。

## 4. 目标架构

### 4.1 单一应用控制面

新增由 Rust actor 独占的 `AppController`。Tauri command、托盘、快捷键、Win32 monitor 和会话线程只向它发送命令；它用版本化快照和有界事件流更新前端。

`AppController` 负责连接、模式、任务、确认、Live、设备与历史摘要，并向 `SessionWorker` 下发操作。`SessionWorker` 独占 `Host`、网络、捕获和后端调用。音频线程、渲染线程和 Tauri 主线程都不能直接持有或调用 `Host`。

### 4.2 Live 数据流

```text
WASAPI capture
  -> 转成 24 kHz / mono / PCM16
  -> 有界输入环
  -> SessionWorker
  -> brain 二进制音频帧

brain 音频帧
  -> SessionWorker 附加播放代次和媒体序号
  -> 有界输出环
  -> WASAPI render

brain 打断/停止/断线或 Esc Esc
  -> AppController 原子推进播放代次
  -> AudioWorker 清空旧代次和设备缓冲
```

输入、输出各用独立线程。UI 卡顿、网络抖动或设备调用不能阻塞捕获和安全监控。输入积压超限时丢弃旧 Live 帧；输出异常增长时不能无限补播旧语音。

### 4.3 富浮层结构

浮层拆成两个原生逻辑层：

- **状态层**：companion 动画和临时状态，始终排除在捕获外。
- **绘图层**：框选、箭头、步骤、便签、答案和笔迹。普通模式可允许模型看见；Private mode 永远排除。

`OverlayService` 分两部分：

- 纯模型负责解析、限制、物理像素坐标、Z 顺序、布局、TTL、命中区域、动画描述和可访问性文字。
- Win32 适配器用 Direct2D/DirectWrite 绘制，用 DirectComposition 合成；GPU 或 RDP 不可用时使用 WARP 软件回退。
- 渲染线程只在场景变化或动画活动时工作，静止时没有持续刷新定时器。
- 低层鼠标钩子只做无阻塞命中判断。只有关闭按钮、卡片操作等登记区域吞掉点击，其余继续穿透。
- 被浮层消费的点击不能算作“用户接管任务”；Esc Esc 永远不能被浮层吞掉。

### 4.4 历史数据流

```text
协议事件 + 本机确认回复
  -> HistoryRecorder
  -> 按会话/任务/命令关联并处理乱序
  -> 内存中的短期完整记录
  -> 脱敏 DTO
  -> HistoryStore
  -> Tauri 列表/详情/搜索/重放/日志接口
```

首版使用带 schema 版本的 JSON，不引入数据库。保留最近 200 条完成或中断记录，加上当前会话未完成任务。每次保存写临时文件、刷盘后原子替换，Windows 上不能直接覆盖正式文件。

### 4.5 语音回复数据流

```text
brain say / spoken reply 文本
  -> SessionWorker 判断 Reply voice 已开启且 Live 未占用输出
  -> 有界文本队列
  -> 本机 TTS 适配器
     或 OpenAI speech 流式 PCM16 / 24 kHz / mono
  -> 独立渲染代次
  -> 系统默认输出设备

按住说话 / Esc / 停止任务 / 断开 / 开启 Live / 关闭设置
  -> AppController 原子推进语音代次
  -> SpeechWorker 清空文本队列、取消网络请求并立即静音
```

本机引擎默认使用 Windows 已安装语音，不联网、不需要密钥；缺少匹配语言的语音包时使用系统默认语音并记录不含文本的原因。云端引擎仅在用户选择 OpenAI、存在可用密钥且首块播放前失败时回退本机语音；已经开始播放后不得从中途重播整句。Live 正在运行时，Reply voice 设置保留但不消费普通回答。

## 5. 先固化的接口

在 `clients/protocol` 和 `clients/core` 提供强类型事件，禁止前端或 Windows 控制器继续从任意 JSON 猜字段：

- 任务：会话内 task ID、状态、标题、notes。
- 命令开始与结果：cmd ID、脱敏显示文本、成功状态和执行方式。
- `ClockReport`：obs、net、inf、disp、app、fb。
- Live：状态、Activity、用户和模型转录、provider、fps、audio rate。
- 媒体：PCM 长度、采集时间和单调媒体序号。
- 绘制：结构化 draw/ink，以及 clear、dismiss、move、pause、resume。
- 语音回复：默认开关、引擎、语音、语速、试听、当前阶段和可中止状态；不回传 PCM、密钥或朗读全文。

Tauri IPC 提供完整 snapshot、提交、确认、停止、重放、Live 启停、设备选择、关闭绘图和复制日志。高频状态按窗口合并；逐帧耗时、截图和音频不走 IPC。WebView 刷新后先取快照再订阅事件。API key 只能单向送入 Rust，永远不返回给 WebView。

## 6. 工作包

### 6.1 基础 FND

**FND-01 线程和所有权 ADR**

- 列出主线程、controller、session、捕获、音频、渲染和钩子各自拥有的对象。
- 禁止跨线程释放 COM 接口；规定初始化、退出和 panic 传播。
- 产物：一页 ADR 和所有权表。

**FND-02 控制面和有界通道**

- 建立命令通道、事件订阅、请求 ID 和断线后的状态重建。
- Tauri command 不等待长操作；长操作由事件报告结果。
- 产物：mock session 驱动的主控制面。

**FND-03 强类型协议和测试工厂**

- 完成第 5 节事件，并提供可控时钟、假媒体源、假播放器、假 renderer。
- 产物：不连接网络也能重现乱序、断线、设备故障和用户打断。

**FND-04 独立功能开关**

- 内部启用 `live_duplex`、`rich_overlay`、`history_v2`。
- 新路径通过验收前保留旧入口和旧历史格式。

退出条件：离线测试可以同时运行两个会话、切换模式和注入断线，且没有线程跨 COM 单元访问对象。

### 6.2 Live 双向音频 LIV

**LIV-01 设备与格式**

- 枚举输入/输出端点并监听默认设备变化。
- 用 WASAPI 共享模式和事件驱动采集、播放。
- 输入输出使用流式重采样适配 24 kHz/单声道/PCM16，支持尾帧和停止重置。
- 只记录端点、采样率和缓冲状态，不记录声音。

**LIV-02 有界队列**

- 输入约每 20 ms 分组；短暂断网只保留短缓冲。
- 输出起播前保留小抖动缓冲；欠载补静音，过载丢旧数据。
- 音频回调不能忙等、做磁盘 IO 或等待 controller。

**LIV-03 会话状态机**

状态明确区分关闭、等待同意、启动中、开启、无声但继续看、打断、停止中和失败。brain 确认开启前，屏幕和音频不能标记为已经发送。

停止固定顺序：

1. 禁止新帧和新音频进入网络。
2. 清空并静音播放器。
3. 停止采集。
4. 发送 `live.stop`。
5. 等确认或超时，然后释放设备。

Esc Esc 在本地立即完成前三步，不等待网络。

**LIV-04 播放代次和打断**

- 每个 Live 会话和每次回复打断都推进播放代次。
- 播放命令带代次和媒体序号；新代次先取消旧缓冲。
- 收到 interrupted、Live 关闭、停止、断线或用户打断就立即静音。
- 不凭音量阈值猜测模型被打断；以 brain 事件为准。

**LIV-05 完整双工体验**

- 接入用户/模型 Activity、最终和非最终转录、屏幕帧发送状态。
- 支持持续收音、说话打断模型和工具、模型说话时仍显示确认及步骤。
- 本地语音模型启用时禁用 Live；后端拒绝时展示真实原因。

**LIV-06 设备生命周期**

- 处理拔出、默认变化、睡眠恢复、会话锁定和 Windows 音频服务重启。
- 设备丢失时先停采集和播放，再回退默认设备；重建失败必须保持静音。
- UI 显示实际使用的设备和回退结果。

**LIV-07 回声评估门**

- 在耳机、笔记本扬声器和外接扬声器测试：人声能否打断模型、无人声时是否被回声误打断、是否残留尾音。
- 比较默认和 communications 端点以及驱动处理效果。
- 公共扬声器失败时，先决定引入经许可的回声处理或把“推荐耳机”定为产品约束，再宣布完整双工完成。

Live 自动验收：假 brain 和假设备连续运行 30 分钟；停止或打断后没有旧代次帧；格式、队列和故障可证明；设备故障不阻塞 controller。实机还必须通过至少两个真实 provider 和三类音频端点。

### 6.3 富浮层 OVL

**OVL-01 纯绘制模型**

- 支持 box、highlight、circle、ellipse、line、arrow、stroke、step、label、card、text、pen、marker、erase、answer。
- 实现颜色语义、线宽、圆角、编号、Z 顺序、TTL、板面上限、清除和按 ID 关闭。
- 卡片只接受受控标题、段落、列表、编号、代码和分隔线；拒绝 HTML、脚本和外部资源。

**OVL-02 坐标和几何**

- 内部统一用物理像素，明确虚拟桌面负坐标、显示器原点和 WGC 显示编号之间的转换。
- 在 100%/125%/150%/200% 混合缩放及显示器移动后保持对齐。
- 拒绝非有限数，越界内容裁切，不能生成无限画布。

**OVL-03 分层渲染**

- 状态层和绘图层分别管理显示、捕获亲和性和生命周期。
- Direct2D/DirectWrite 绘制矢量与文字，DirectComposition 处理透明合成。
- 新场景完整构建后一次提交，不能一帧只显示半张卡片。
- 没有内容时释放或隐藏昂贵表面，恢复时重新应用捕获策略。

**OVL-04 动画和调度**

- 支持出现、关闭、移动、状态过渡、步骤强调；模型不能指定无限动画。
- 每帧只读不可变场景，动画完成才提交持久状态。
- 静止时没有周期定时器；“减少动态效果”下直接切换并保留操作。

**OVL-05 交互和回报**

- 关闭、复制、插入、清除和移动先在本地生效，再发送对应 `draw.event`。
- 命中查询只访问内存快照，不等渲染、磁盘或网络。
- 只有登记的可交互矩形吞点击；普通描边和装饰继续穿透。
- 钩子丢失时立即恢复全穿透，停止能力仍由安全路径负责。

**OVL-06 捕获可见性**

- 状态层永远排除；Private mode 中所有 Freefall 绘制都排除。
- 普通模式只有“让模型看见绘图”开启时才捕获绘图层。
- 切换通过受控重建原生表面完成，不能只修改缓存中的布尔值。
- 验证对象是最终发送给 brain 的捕获帧，不是窗口样式位。
- 密码遮罩不能被模型卡片绕过或覆盖。

**OVL-07 健壮性**

- 处理 GPU 设备丢失、RDP、显示变化、DWM 重启、字体缺失和渲染线程 panic。
- 浮层失败只能降级浮层，不能拖垮 session、捕获、快捷键或安全监控。
- 文字、行数、形状数、像素面积和 TTL 都有硬上限。

**OVL-08 多步骤教学与标注保存**

- 收到带有效编号的 `step` 绘制时建立教学步骤；切换前只保存该步的视觉标注，不保存卡片、答案和擦除操作。
- 上一步/下一步恢复对应步骤的标注场景；无目标步骤时保持当前位置，断开或新会话时清空教学状态。
- 教学进度通过受控 controller 快照和事件发送给 WebView；前端只发命令，不在 JavaScript 保存权威场景。
- 保存/恢复/删除操作使用固定应用数据路径和原子写入；限制文件大小、版本、形状数量、坐标与文本长度。
- 恢复后清除当前绘制并重建保存的标注，同时回报 session；损坏或不兼容文件明确报错，不覆盖当前场景。
- Windows 界面只暴露圆圈、箭头、步骤、文字、画笔等视觉标注的保存说明，不把答案卡片或聊天文本写入保存文件。

自动验收：解析和几何可脱离桌面测试；Windows 快照覆盖所有形状、卡片和动画终态。实机覆盖多屏、混合 DPI、捕获策略、点击穿透、全屏及 RDP。

### 6.4 历史 HIS

**HIS-01 记录和关联**

- 定义任务、步骤、确认、模式、状态、notes 和六类耗时。
- 用“会话 + task ID”创建任务，用“会话 + cmd ID”更新步骤。
- 缓存先到的事件，容器出现后补入；重复事件不能产生重复步骤。
- 映射固定为 See=obs、Send=net、Think=inf、Act=disp、App=app、Check=fb。
- 确认等待是 Act 中单独展示的时间，不篡改 provider 原始值。

**HIS-02 任务状态**

- 第一次看见任务时分配本机 UUID，保存开始时间、实际模式和标题。
- done、stopped、错误或用户停止只能结束一次；迟到事件不能复活任务。
- 重启时把上次未完成记录标为中断，保留步骤。
- 结构变化立即保存；纯计时修订合并后保存；退出前强制刷盘。

**HIS-03 保留、迁移和恢复**

- 保存最近 200 条结束/中断记录及当前未完成任务，字段和步骤数有上限。
- 提供 schema 版本和逐级迁移。
- 旧 `windows-history.jsonl` 只导入确实存在的字段，缺失耗时保持空值。
- 启动发现损坏时隔离文件并继续启动；诊断不包含原内容。

**HIS-04 隐私**

- `type`、文本输入和密码在离开内存前替换成类型和字符数。
- 密码值从未读取，异常路径也不能把它带入日志或崩溃报告。
- 敏感标题只保留安全的长度说明，不参与重放。
- 使用固定哨兵值测试序列化、迁移、轮转、错误和崩溃恢复；磁盘中不能出现哨兵。
- 原始导线命令只保留到任务结束或应用退出。

**HIS-05 查询和操作**

- Rust 提供按标题搜索、时间分组、详情和有界分页。
- Dry-run 重放使用保存标题并带 replay 标志；不可重放记录禁用按钮，重放不进入 Memory。
- 复制日志由 Rust 从保存的脱敏步骤生成，不能重新读取 WebView 的临时原文。

**HIS-06 界面接入**

- Popover 显示当前步骤和等待；History 显示 Today/Yesterday/Earlier、图例、六段条和全部步骤。
- 零值、缺失值、失败和等待时间有区别，缺失值不能画成零。
- 断线后从 controller 重新取任务，不依赖页面内存。

自动验收：构造乱序、重连、迟到事件和进程终止；结果确定且无重复。隐私哨兵是发布阻断项。

### 6.5 集成发布 REL

**REL-01 端到端**

- 文本、语音和 Live 任务在各自模式下生成一致的 Popover 与历史。
- 确认等待、用户接管、Esc Esc、Live 打断和断线只进入正确任务。
- 关闭绘图、复制答案和重放不会意外打开麦克风或启动 Live。

**REL-02 性能**

- 测量隐藏启动、主窗口首次打开、浮层动画、Live 与 Reply voice 音频连续运行和长历史加载。
- 检查线程、句柄、缓冲和 WebView 定时器是否持续增长。
- 浮层静止时零持续动画；失败必须可观测并恢复。

**REL-03 可支持性**

- 诊断只能包含版本、设备名称、格式降级、状态迁移、队列峰值、渲染后端和保存失败原因。
- 不包含转录全文、命令、键入值、音频、图片或绘图文字。

**REL-04 灰度**

- 历史先影子记录，与旧记录比较后替换界面。
- Live 先过假后端，再过真实 provider。
- 浮层先静态形状，再卡片和动画。
- 每项可独立禁用；禁用 Live 必须释放设备，禁用浮层必须恢复全穿透且清除残影。

### 6.5 语音回复 SPK

**SPK-01 设置和引擎**

- Reply voice 默认关闭；关闭后普通任务回答不发声，已在播放的内容也立即停止。
- Rust 提供统一语音引擎接口，至少实现 Windows 本机语音与可选 OpenAI 语音。设置包含引擎、语音、语速、试听和本机语音是否可用的说明。
- 本机引擎不联网、不需要密钥；本机语音包列表只能通过 Rust/系统 API 获取，WebView 只收到有界 DTO。
- OpenAI 引擎使用按用途隔离的 Windows Credential Manager 目标 `Freefall/openai-speech-api-key`，并允许进程环境变量 `OPENAI_API_KEY` 作为开发或部署覆盖；不得自动读取旧版无 provider 区分的通用槽。WebView 只能单向提交新密钥并接收“是否已配置”，后端永远不返回密钥，密钥也不进入设置、历史、日志或错误详情。

**SPK-02 队列、代次和播放**

- 每次启用、停用、切换引擎或语音、按住说话、Esc、停止任务、断开、开启 Live 均推进代次并清空队列与输出缓冲。
- 文本队列和音频缓冲都有硬上限；新回答不能无限堆积，过慢的云端流不能阻塞任务执行或控制面。
- 同一回答内按顺序播放；新回答沿用队列顺序，不抢占正在播放的句子，但用户主动停止必须立即静音。
- 云端 TTS 按首块延迟播放；首块播放前失败才回退本机语音；首块后失败要停止当前句并给出可诊断但不含文本的状态。
- Live 占用输出时 Reply 不排队、不抢设备；Live 结束后不自动补播此前回答。

**SPK-03 试听和体验**

- 设置中提供试听；试听走与正式回答相同的队列、引擎、语速和停止路径，不读取麦克风。
- 本机语音缺少用户语言时回退到默认语音并显示原因；用户可以选择系统已安装的语音。
- 回答文字始终保留在界面；语音失败不能把任务标记为失败，也不能丢失回答或历史。

**SPK-04 隐私与生命周期**

- 朗读文本不进入任务历史、诊断、错误详情、临时文件或普通日志；哨兵测试覆盖文本、密钥、PCM 和错误回显。
- 程序退出、渲染设备丢失、默认输出设备变化和音频服务重启时必须清空队列并释放引擎；设备恢复后只接受新回答。
- 禁用 Reply voice 后不得创建后台 TTS 请求或占用输出设备；重连和重启后保留设置，但不自动复播上次回答。

自动验收：用可控时钟、假 TTS 引擎、假云端流和假输出设备测试队列、代次、首块回退、试听、停止、断开、Live 接管、设备失败和禁用不请求。跨层测试用真实 Python fake brain 与 Windows controller/SessionWorker，断言普通回答可以按设置朗读，停止后没有旧 PCM，历史与日志无哨兵。

实机验收：Windows 10/11 已安装语音包、中文和英文回答、系统默认/指定语音、语速、试听、本机断网、云端有效/无效密钥、内置扬声器/USB/蓝牙耳机、默认设备切换、睡眠恢复和 Live/Reply 互斥。实机未通过前只能标记“Reply voice 自动测试通过”，不能宣布与 macOS 完整对齐。

### 6.6 集成发布 REL

## 7. 顺序和估算

估算单位为人日，包含实现和对应自动测试，不包含云账号和阈值评估等待。

| 阶段 | 内容 | 依赖 | 人日 |
|---|---|---|---:|
| M0 | FND：所有权、controller、协议、测试工厂 | 无 | 4-6 |
| M1 | HIS：记录、存储、脱敏、查询和界面 | M0 | 9-13 |
| M2 | LIV：设备、队列、会话、打断、异常、回声门 | M0 | 18-24 |
| M3 | OVL：模型、渲染、坐标、交互、捕获、健壮性 | M0 | 18-25 |
| SPK | 语音回复：设置、引擎、队列、代次、试听、隐私和实机门 | M0、M2 | 5-8 |
| M4 | REL：端到端、性能、隐私、灰度和文档 | M1-M3、SPK | 7-10 |

合计约 61-86 人日。一名熟悉代码的工程师约 13-18 周；两人并行时预计 8-11 周。真实云配额、回声和 GPU/RDP 兼容性可能使 LIV、OVL 或 SPK 超出范围。

两个强制停止点：

- Audio Gate：LIV-07 不通过，不宣布“完整双工”完成。
- Capture Gate：OVL-06 的实际捕获帧不通过，不开放“模型看见绘图”。

## 8. 测试矩阵

自动测试：

- 单元：媒体头、序号、转换、队列、代次、解析、几何、命中、TTL、任务归并、时钟、迁移、TTS 首块回退和脱敏。
- 集成：假音频、假 TTS、假云端流和假 brain、乱序、断网、停止、设备丢失、损坏历史、renderer 重建、Live/Reply 接管和开关切换。
- UI：固定 DTO 快照验证 Popover、History、Live 状态、转录和 Reply voice 设置，页面不直接访问系统 API。
- Windows：继续运行托盘隐藏启动、WebView2、快捷键、首次同意和安装链测试；新测试不依赖账号或网络。

实机：

- 受支持 Windows 10/11，100%/125%/150% 缩放，同/混合 DPI 双屏。
- 内置设备、USB 耳机、蓝牙耳机和拔插；睡眠与默认设备变化。
- 桌面、浏览器、全屏、Private mode、RDP 和锁屏切换。
- 至少两个真实 Live provider；人声打断、工具打断、确认时插话、长静默和弱网。
- Windows 已安装的本地语音、中文/英文、云端 TTS 有效与无效密钥、内置/USB/蓝牙输出和默认设备变化。
- 旧历史、磁盘不足、只读目录、强制结束和损坏文件。

真实录制和日志工件提交前检查隐私；真实 provider 测试只人工执行，凭据来自安全存储或本机环境。

## 9. 发布完成标准

- Live 可从正式设置启动和停止，连续输入输出不阻塞，打断和停止无旧语音，设备故障可恢复。
- Reply voice 默认关闭；开启后普通回答按顺序朗读，试听与正式回答一致，按键/Esc/停止/Live 接管立即静音，禁用后不产生 TTS 请求。
- 浮层覆盖全部绘图与卡片，多屏和 DPI 正确，不抢焦点、不误吞点击，捕获可见性由实际发送帧证明。
- 历史与 macOS 语义一致，六类耗时均能追溯到协议或本地确认；搜索、重放和复制可用。
- 输入哨兵、密码哨兵、转录和音频无法在历史、临时文件、日志或诊断中找到。
- 自动测试稳定；实机没有未处理的高严重度崩溃、抢焦点、泄漏或停止失效。
- 开关切换不销毁任务、不留残音残影；禁用后的行为有测试。
- 文档覆盖无声音、回声打断、浮层不显示/抢焦点、历史不保存四类问题。

## 10. 风险与决策

| 风险 | 触发信号 | 处理 |
|---|---|---|
| 扬声器回声被当成打断 | 无人说话时频繁 interrupted | 完成 LIV-07 并比较端点角色；必要时引入验证过的回声处理，不靠放大阈值 |
| 打断后旧语音继续 | 上一句仍播放完 | 先实现播放代次和本地静音，不等服务端确认 |
| 按层切换捕获不可靠 | 模型见不到或仍见到旧层 | 每层独立窗口，切换时重建，以实际帧验收 |
| 钩子拖慢鼠标 | 移动卡顿或无法点到下层 | 全穿透默认；钩子只读不可变命中快照；交互区最小化 |
| RDP/GPU 导致黑块残影 | 切换后不恢复 | WARP、完整场景重提、设备丢失后清空重建 |
| 事件乱序污染历史 | 耗时进错任务或重复步骤 | 会话复合键、待匹配缓存和稳定去重 |
| 崩溃或磁盘问题损坏历史 | 空历史或临时文件泄露原文 | 原子替换、隔离恢复和哨兵测试 |
| 本地没有目标语言语音包 | 中文回答读成其他语言或无声 | 回退默认语音并显示可操作的语音包说明，不阻塞文字回答 |
| 云端 TTS 延迟或失败 | 首句迟迟不响或只播半句 | 有界队列和播放代次；首块前失败回退本机，首块后停止并报告状态 |
| Reply 与 Live 同时抢占输出 | 两路声音叠播 | Live 启动先停播并清空 Reply；Live 占用期间不消费普通回答 |

Audio Gate 或 Capture Gate 失败时，应限制开放范围并保留开关，而不是修改验收口径。改成全屏 WebView、让 WebView 处理音频或在 JavaScript 中保存权威历史，都需要重新架构评审。

## 11. 每一步 Checklist

只有附上测试、截图/录屏或实机记录，才能勾选。

### M0 基础

- [x] 完成线程所有权 ADR，确认 Tauri 主线程没有 MTA COM。
- [x] `AppController` 独占 session 状态，所有入口只发有界命令。
- [x] 强类型解码任务、命令、计时、Live、媒体序号和绘制事件。
- [x] 提供可控时钟、假 brain、假音频设备和假 renderer。
- [x] IPC 有版本和重连快照；音频、截图不进入 WebView。
- [x] 三项功能开关可独立禁用并安全回退。

M0 完成证据：`docs/adr-0001-thread-ownership.md`；`clients/protocol` 与
`clients/core` 的强类型事件测试；`windows-app` 的 controller、同意门、事件形状、
功能开关及四类假设备测试。验证命令：

```text
cargo test -p freefall-protocol -p freefall-client-core
cargo check -p freefall-client-core -p freefall-protocol -p freefall-windows
cargo test                         # clients/windows-app
```

结果：协议与 core 共 127 项测试通过，Windows 客户端 11 项测试通过，Windows 旧入口
编译通过。

### M1 完整历史

- [x] 任务和步骤用会话复合键关联，乱序及重复测试通过。
- [x] 六类耗时和确认等待都能追溯来源。
- [x] 版本化原子存储、200 条保留、损坏恢复和旧文件迁移完成。
- [x] 键入值、密码和敏感标题的磁盘哨兵测试通过。
- [x] Dry-run 重放拒绝不可重放标题，且不进入 Memory。
- [x] Popover 和 History 在重连、重启后一致。

### M2 Live

- [x] 输入输出转换到 24 kHz/mono/PCM16，连续边界测试通过。
- [x] 会话状态明确；启动前不发送捕获，停止先本地静音和停采集。
- [x] Live 作为 Dry-run、Guide、Drive、Background 之上的独立开关，不占用基础模式；
  切换基础模式时保留 Live 开关意图并在重连后恢复。
- [x] 打断、停止、断线和重连后，播放代次阻止全部旧音频。
- [x] Activity 与转录进入 UI，音频只留在 Rust/Win32。
- [ ] 拔插、默认变化、睡眠恢复和音频服务重启通过。
- [x] 30 分钟会话没有无界队列、线程或句柄增长。
- [ ] 耳机与公共扬声器回声门完成，并记录发布范围决定。
- [ ] Gemini Live 和 OpenAI Realtime 均通过真实打断、工具和停止测试。

### M3 富浮层

- [x] 全部绘制类型、卡片和答案块通过解析、布局和快照测试。
- [x] Direct2D 支持透明、抗锯齿、文字、合成和 WARP 回退。
- [ ] 混合 DPI、多屏负坐标和显示器移动通过。
- [x] 默认全穿透、不抢焦点；只有登记区域吞点击。
- [x] 关闭、清除、移动会回报 brain，且不误判为用户接管。
- [x] 状态层和绘图层策略通过实际发送帧验证；Private 永远排除。
- [ ] 减少动画、GPU 丢失、RDP、字体缺失和渲染崩溃可恢复。
- [x] 静止零持续刷新，所有尺寸和文本硬上限测试通过。
- [x] 教学步骤边界、前后切换和进度快照已接入，步骤状态机单测通过。
- [x] 标注保存/恢复/删除、卡片排除、大小/格式拒绝和跨文件往返测试通过。

### M4 集成发布

- [x] 文本、语音和 Live 的 Popover/History 串行、打断、断线通过。
- [x] 音频、浮层、历史和 WebView 的性能资源基线达标。
- [x] 诊断白名单审查完成，无文本、音频和图像泄漏。
- [ ] Windows 10/11 和实机矩阵通过，遗留项有严重度分级。
- [x] 三项功能灰度、禁用和恢复，无残音、残影和数据损坏。
- [x] 用户故障排查、开发运行及上线回滚文档完成。

### SPK 语音回复

- [x] Reply voice 默认关闭；关闭时不创建语音引擎，也不消费普通回答。
- [x] Windows 本机 SAPI 引擎、语速、设置持久化、试听和立即停播命令已接入控制器与前端。
- [x] 普通回答按顺序朗读；云端首块延迟播放，首块前失败回退本机；自动测试已用本地 HTTP 假服务覆盖请求、流式 PCM、回退和已验证播放后失败不重播。
- [x] 按住说话、停止/断开、关闭设置和 Live 接管会立即作废旧队列；自动化跨层测试覆盖这些入口。
- [x] 队列条目、单条文本和代次有界；停止后旧代次任务不再进入引擎。
- [x] 朗读哨兵文本不进入历史、设置、诊断日志或后端事件。
- [x] 假引擎的队列、延迟创建、代次、停止和跨层自动测试通过。
- [x] 指定 Windows 系统语音的真实 SAPI 枚举、选择、无效选择拒绝、跨层转发、设置恢复和自动回退已通过。
- [ ] Windows 10/11 中文/英文语音包、内置/USB/蓝牙输出和真实可听 SAPI 播放通过。
- [x] OpenAI 可选引擎、按用途隔离的凭据管理器保存/读取/清除、环境变量覆盖、WebView 单向输入、假 HTTP 服务流式 PCM、首块前回退、停止清理和播放后失败不重播的自动测试通过。
- [ ] 真实 OpenAI 账户、有效密钥、真实云端 TTS 首块延迟与可听输出门禁通过。
- [ ] 设备拔插、默认设备变化、睡眠恢复、Live/Reply 抢占和长期资源测试通过。

## 12. 执行记录（2026-12-26 至 2026-12-27）

本节只记录已经复现的验证结果。未列出的 Checklist 项保持未完成。

### 已通过

- `cargo test -p freefall-protocol -p freefall-client-core`：协议、core、真实
  brain 集成与假 session 测试全部通过；包含重放导线标志、确认等待、会话隔离、
  乱序和重复事件。
- `cargo test`（`clients/windows-app`）：历史、文件哨兵、200 条保留、schema
  保护、LIVE 转换、有界队列、代次、密码遮罩、DirectComposition 与控制器测试通过。
- `cargo check --features tauri/custom-protocol` 和 `node --check ui/app.js` 通过。
- `--hidden-probe`：托盘启动，主窗口未创建，overlay、快捷键 worker 和干净退出
  均通过。
- `scripts/poc-smoke.ps1`：真实 WebView2 IPC、首次同意、全局快捷键、隐藏窗口
  捕获状态、`event_bridge` 事件回调和 WebView2 版本探测通过。
- `--capture-gate`：由实际 Tauri 可执行文件调用生产 `WinCapture::grab`，写出并
  人工检查最终 JPEG。`allowed-with-drawing.jpg` 左上可见黄色高亮；
  `allowed-after-clear.jpg`、`excluded-with-drawing.jpg` 和
  `private-with-drawing.jpg` 均不含该高亮。状态层未进入捕获帧。
- 真实浮层启动测试覆盖状态层/绘图层创建、捕获策略重建、显示和清除，修复并回归
  了渲染线程及 `clear()` 重复获取场景锁导致的死锁。
- 通用停止路径会推进 controller 播放代次并使 core 停止 session，再由 session worker
  禁用采集和播放；未发现停止后仍可发送音频的入口。
- 本地浮层暂停、继续、清除已由真实 WebView IPC 自检覆盖；历史列表 IPC 也在同一
  进程内通过。`--self-test` 使用 `live_duplex,rich_overlay,history_v2` 三个开关。
- Capture Gate 发现并修复了“场景已清空但 WGC 复用旧高亮帧”的发布级问题：空场景现在
  隐藏绘图层，捕获后端在绘图内容变化后作废旧流缓存，下一帧必须来自新的原生捕获帧。
  新一次 `--capture-gate` 的 `allowed-with-drawing.jpg` 可见高亮；
  `allowed-after-clear.jpg`、`excluded-with-drawing.jpg` 和
  `private-with-drawing.jpg` 均无高亮，状态层未进入捕获。证据目录为
  `target/capture-gate-fresh/`。
- 最终回归：协议/core 135 项、旧 Windows 后端 102 项、Windows Tauri 客户端 49 项
  全部通过；`node --check ui/app.js` 通过；`scripts/poc-smoke.ps1` 通过真实 WebView2
  159.0.4402.78、隐藏托盘启动、首次同意、快捷键、事件桥、`overlay_actions` 和
  `history_ipc`。
- 真实运行 1800 秒资源 soak：`FREEFALL_SOAK_SECONDS=1800 cargo test -- --ignored
  live_controller_soak_keeps_audio_and_worker_resources_bounded --nocapture`。
  结果 `private_bytes=1785856->1802240`（增长 16,384 字节）、`handles=114->114`、
  `threads=6->6`；50 Hz 持续注入 20 ms PCM16、持续播放/排空和周期性打断，测试
  结束断言没有残留音频输出，采集与渲染都已关闭。该结果证明假音频设备上的
  controller/worker 资源与播放代次路径有界，不替代真实设备和 provider 门禁。
- 最终代码的四套真实 Capture Gate 均通过：硬件
  `target/capture-gate-final-uia-180451/hardware/`、WARP
  `target/capture-gate-final-uia-180451/warp/`、缺失字体回退
  `target/capture-gate-final-uia-180451/font-fallback/`、layered 回退
  `target/capture-gate-layered-final-repeat-180357/`。每套都写出
  `allowed-with-drawing.jpg`、`allowed-after-panic.jpg`、
  `allowed-after-recovery.jpg`、`allowed-after-clear.jpg`、
  `excluded-with-drawing.jpg` 和 `private-with-drawing.jpg`。
- 人工检查最终捕获帧：硬件与 layered 的 Answer 卡片包含清晰的中英文、标题、
  列表和代码块；黄色高亮与卡片在强制渲染线程 panic 和设备重建后仍存在；清除、
  排除和 Private 模式下两者都消失，状态层未进入模型捕获帧。
- 最终压力回归发现并修复了一个真实卡死：layered 渲染线程恢复后，
  `password_field_rects()` 的 UI Automation `FindAll` 会被桌面上的无响应 provider
  无限阻塞。现在使用 `CUIAutomation8`，设置 1 秒连接超时、2 秒事务超时和 3 秒
  整次扫描预算；超时按原隐私策略拒绝发送该帧，不会跳过密码字段检查。修复后
  layered Gate 连续 5/5 通过，单次 9.0-9.6 秒；其余三套 Gate 重跑通过。
- 修复后的最终回归：`freefall-windows` 102 项、Windows Tauri 客户端 49 项通过；
  `node --check ui/app.js`、`cargo build` 和 `scripts/poc-smoke.ps1` 再次通过真实
  WebView2 159.0.4402.78。
- 真实 `SendInput` 交互 Gate（`--interaction-gate`）：在浮层下方创建
  620x300 原生探针窗口并先做一次点击自检，再叠加一张 420x220 卡片。浮层外
  点击和卡片主体（非登记区域）点击都必须到达探针、不产生浮层动作且不改变前台
  窗口；点击 Copy 登记区域必须写入剪贴板、不触及探针、不产生 `draw.event`
  且不改变前台；移出后再次点击必须恢复穿透；点击关闭登记区域必须产生
  `draw.event`、不触及探针且不改变前台。DirectComposition
  （`directcomposition-direct2d`）与 layered 回退的加强版 Gate 均通过，证据目录
  为 `target/interaction-gate-strong-directcomposition-182137/` 和
  `target/interaction-gate-strong-layered-182139/`；基础版先前已通过
  `target/interaction-gate-directcomposition-181818/`、
  `target/interaction-gate-directcomposition-181820/` 和
  `target/interaction-gate-layered-181821/`。
- 交互 Gate 暴露并修复了一个直接违反“默认全穿透”的问题：
  `WS_EX_NOREDIRECTIONBITMAP` 顶层窗口仅设置 `WS_EX_TRANSPARENT` 不会让
  `WS_EX_TRANSPARENT` 参与跨进程命中测试，`WM_NCHITTEST` 返回 `HTTRANSPARENT`
  也只在同线程窗口间继续查找。现在 DirectComposition 窗口同时带
  `WS_EX_LAYERED`，由鼠标钩子只在登记命中矩形内清除 `WS_EX_TRANSPARENT`，
  移出后立即恢复；状态层始终保持穿透。该组合在本机 Windows 11 上通过，
  Windows 10 仍需安装矩阵实测。
- 交互修复后的回归：硬件（`target/capture-gate-interaction-fix-181835/`）、
  WARP（`target/capture-gate-interaction-fix-warp-181852/`）和 layered
  （`target/capture-gate-interaction-fix-layered-181901/`）三套 Capture Gate
  全部写出 6 张 JPEG；人工确认 `allowed-with-drawing.jpg` 与
  `allowed-after-recovery.jpg` 中的高亮和卡片完整，`excluded-with-drawing.jpg`
  与 `private-with-drawing.jpg` 中两者均不可见，状态层未进入捕获帧。
- 交互修复后的最终回归：Windows Tauri 客户端 49 项（1 项 30 分钟 soak 显式
  忽略，已单独通过）、`freefall-windows` 102 项、协议/core 135 项全部通过；
  `node --check ui/app.js`、`cargo build` 与 `scripts/poc-smoke.ps1`
  （真实 WebView2 159.0.4402.78、隐藏托盘启动、首次同意、快捷键和 `event_bridge`）
  通过。
- 真实 Python brain 端到端：用 `PYTHONPATH=src` 和
  `FREEFALL_PYTHON=python` 运行
  `cargo test -p freefall-client-core --test brain_e2e`，11 项全部通过且连续
  两遍稳定（约 2.8-3.0 秒）；此前未设置 `FREEFALL_PYTHON` 时这些测试直接跳过。
  新增 `text_voice_and_fake_live_are_serial_on_one_session`：同一会话先跑文本
  任务，再用 PCM16 push-to-talk（fake STT 得到 “search”）跑第二个任务，随后以
  `fake:live` 启动 Live；断言 `live.state on=true`（provider=fake:live、
  audio_rate=24000）、用户 Activity start/end、用户最终转写
  “(utterance 1)”、模型最终转写 “ok”、generation 42 的 24 kHz 语音包，以及
  `live.stop` 后 `live.state on=false`、播放队列为空且无后续语音。这只证明
  真实 Python brain + core + fake OS 后端的文本/语音/fake Live 串行与停止，
  不替代 Gemini/OpenAI 真实 provider 与真实 WASAPI 门禁。
- 诊断白名单审查与哨兵：新增
  `diagnostics_and_history_never_persist_task_command_confirmation_or_transcript_text`，
  将同一哨兵注入任务、键入命令、Live 用户/模型转录、确认摘要、会话错误和 fake
  Live 播放字节。退出后逐文件扫描 `controller.log` 与 `history.json`，确认没有
  键入值、转录、确认摘要、错误文本或音频哨兵；日志也不含任务标题。字段表和全部
  `log`/`write` 调用点结论见 `docs/diagnostics-whitelist.md`。
- 三项独立开关的服务端不变量已补齐：`rich_overlay` 关闭时进程不调用
  `overlay_native::start`，session 不请求绘图或处理浮层动作；`live_duplex` 关闭时
  controller 即使直接收到状态也不会打开音频工厂；`history_v2` 关闭时不读取、
  迁移或覆盖归档。`disabled_live_and_history_are_inert_and_re_enabling_restores_prior_history`
  证明禁用期间音频打开数 0、`history.json` 字节不变，重新启用后可读回原记录。
  `scripts/poc-smoke.ps1` 新增真实进程开关门禁：关闭 `rich_overlay` 的隐藏启动只
  出现 `overlay_disabled` 且没有 `overlay_ready`，启用后托盘、浮层、快捷键、
  WebView2 IPC、同意和事件桥继续通过。开关通过配置加重启生效，不是运行时热切换。
- 性能基线：`scripts/performance-gate.ps1` 在 Windows 11 实机启动真实 Tauri
  进程并打开 WebView。结果：浮层 ready 170 ms、托盘 177 ms、快捷键 worker 170
  ms、首次主窗口 864 ms、WebView UI ready 941 ms；主窗口空闲 10 秒期间私有内存
  `68354048 -> 68341760`（-12,288 字节）、句柄 `425 -> 425`、线程 `53 -> 54`、
  CPU 0.047 秒，证据为 `target/performance-gate/summary.json`。200 条、每条
  40 步、约 1.76 MB 的历史在 debug 测试中加载、搜索和生成脱敏日志共 78 ms。
  音频另有 1800 秒 fake 设备和播放代次 soak；静止浮层零刷新由原生调度和测试
  覆盖。这些是自动与单机资源基线，不替代真实三端点和 RDP 兼容性门禁。
- 本机真实 WASAPI 基础 Gate：
  `cargo test real_wasapi_gate_opens_captures_plays_silence_and_releases -- --ignored --nocapture`
  通过。默认共享模式捕获/渲染端点成功打开，3 秒内收到 8 块、7680 字节 PCM16
  输入（只计数，不保存或打印内容），静音包进入真实渲染队列，推进代次后旧代次
  播放被拒绝，停止后线程和端点正常释放。该 Gate 不覆盖拔插、默认设备切换、
  Audiosrv 重启、睡眠恢复、公共扬声器回声或真实 provider。
- 收口回归：Windows Tauri 客户端 52 项通过、2 项显式忽略（真实 WASAPI Gate
  和 1800 秒 soak 已分别单独通过）；旧 `freefall-windows` 102 项、协议/core
  136 项通过；设置真实 `FREEFALL_PYTHON` 后 `brain_e2e` 11 项在 2.77 秒内通过。
  `node --check ui/app.js`、`cargo build` 和四步 `scripts/poc-smoke.ps1`
  （含关闭 rich_overlay 不创建浮层）通过。
- 收口后的真实浮层：DirectComposition 交互 Gate 证据为
  `target/interaction-gate-final-20261226-023912/`，layered 为
  `target/interaction-gate-layered-final-20261226-023946/`，两者均出现
  `interaction_gate passed`。Capture Gate 证据为
  `target/capture-gate-final-20261226-023922/`，六张 JPEG 齐全且阶段顺序完整；
  人工查看 `allowed-with-drawing.jpg` 可见黄色高亮、中文答案卡、列表和英文文字，
  `private-with-drawing.jpg` 中高亮与卡片均不存在，状态层未进入捕获帧。
- Windows 集成收口时发现并修复了真实缺口：全局快捷键此前只更新 `hotkey_down`，
  没有把按住期间的麦克风 PCM 送进 session。现在 controller 增加独立的
  voice start/stop 所有权：必须已同意、已连接、功能开启且 Live 未占用设备才
  打开音频；SessionWorker 在按下时先调用受控 `Host::capture_once` 取得语音
  上下文，再持续把有界 PCM 送入 `Host::send_audio`，松开时排空尾帧、读取真实
  光标坐标并发送 `end_audio`，最后立即释放端点。断开、停止或 Live 接管会取消
  语音并清空设备；指针失败时不发送结束事件，避免把语音点击落到错误位置。
- 新跨层测试
  `real_brain_text_voice_and_fake_live_are_serial_through_the_windows_worker`
  使用真实 Python fake brain、真实 Windows controller/history 与真实
  SessionWorker 状态机，OS 捕获/音频后端使用 fake。它实际执行：按住快捷键→
  fake PCM→松开→fake STT 得到 “search”并生成完整历史；随后同一会话文本任务；
  随后 `fake:live` Activity/最终转录/语音包与停止后无输出；再断开并确认历史保留，
  重连后完成第三个任务。Controller snapshot 正是 Popover 数据源，WebView
  事件订阅另由真实 WebView2 smoke 覆盖；全部 Live 打断、旧代次和断线清空另有
  controller 测试。该门禁证明 Windows 集成和 fake provider/OS 后端，不替代
  Gemini、OpenAI 或真实音频端点矩阵。
- 语音链路修复后的全量回归：Windows Tauri 客户端 54 项通过、2 项显式忽略
  （真实 WASAPI Gate 与 1800 秒 soak 已分别单独通过）；`cargo test` 在设置真实
  `FREEFALL_PYTHON` 时执行跨层测试，耗时 3.58 秒。
- MSI 安装包已用最新 release 二进制重建并通过管理式解包检查：
  `target/poc-msi/Freefall.msi` 的 SHA256 为
  `D1AF4F9CE9B5A0A60669431C2F5ED75F08E41680E28F02FA3CD5447D96ED9EB7`，
  解包包含 `freefall-windows-app.exe`。反编译确认内嵌
  `WebView2Bootstrapper`，其文件 SHA256 与构建输入一致，为
  `63E5BF691A7EF836950A28AB98DCA63A0572BDADABE15A69588E61CF7F1812A1`，
  且 Microsoft Authenticode 签名有效；deferred `InstallWebView2` action 执行
  `/silent /install` 并由运行时版本条件保护。验证机已有 WebView2，故该结果只
  证明安装包内容与调度，不勾选“无 WebView2 干净机安装通过”。
- 最终代码状态下再次复验：真实 Python `brain_e2e` 11/11 通过（2.53 秒）；
  Windows Tauri 客户端 54 项通过、2 项显式忽略（3.67 秒，跨层 PTT/Live 测试在
  其中）；协议与 core 合计 136 项通过，其中 `brain_e2e` 在设置真实
  `FREEFALL_PYTHON` 后执行；旧 `freefall-windows` 102 项通过；真实 WASAPI
  基础 Gate 再次通过（输入 8 块、7680 字节，停止后端点释放）。
- 最终 WebView2 与前端门禁再次通过：`node --check ui/app.js` 无错误，
  `scripts/poc-smoke.ps1` 4/4 通过，包括关闭 `rich_overlay` 不创建浮层、托盘隐藏
  启动、真实 WebView2 IPC/首次同意/事件桥、物理快捷键 down/up，以及本机
  WebView2 159.0.4402.78。最新 Capture Gate 与两套 Interaction Gate 均晚于最后
  源码修改时间，当前代码未覆盖其证据。
- 产品化收口已完成：应用窗口、托盘、安装包和安装目录统一使用 `Freefall` 品牌；
  默认橙色图标替换为与界面一致的紫色圆角标记；首屏改为产品介绍、屏幕授权和开始
  使用入口，原始服务地址与工作模式收进高级设置，WebView2/托盘/浮层/快捷键移入
  默认折叠的运行诊断。内部状态、历史分组、耗时阶段、模式、Live 阶段和空状态均
  改为面向用户的中文；顶部状态由托盘、WebView2、授权与会话状态综合计算，不再
  在模块全部就绪后仍显示 `starting`。产品化后 Windows 客户端 54 项通过、2 项
  显式忽略；debug 与 release 的 `scripts/poc-smoke.ps1` 均 4/4 通过；5 秒性能
  门禁通过（首窗 1402 ms、WebView 1498 ms，空闲内存增长 4096 字节、句柄与线程
  无增长）；`Freefall.msi` 重建、管理式解包和 WiX 反编译通过。
- Reply voice 基础链路已实现：新增 `speech.rs` 独立语音 worker，仅在其线程初始化
  COM/SAPI；`HostEvent::Say` 绕过历史，只在 Reply voice 开启且 Live/按住说话未
  占用输出时进入最多 8 条、单条最多 4,000 字符的有界队列。停止使用原子代次使
  活动朗读与排队任务失效；快捷键按下、Live 接管、停止/断开、关闭设置、切换设置
  和退出均触发停播。设置只持久化开关、引擎、语速与可选语音名，不保存回答、
  PCM 或密钥；当前 UI 提供 Windows 本机语音、语速、试听和立即停播。
- Reply voice 自动回归：Windows Tauri 客户端 60 项通过、2 项显式忽略；
  `node --check ui/app.js` 通过；协议与 core 合计 136 项通过。新增测试覆盖默认
  关闭不创建引擎、懒加载、顺序播放、队列/文本上限、停止代次、快捷键/Live/
  禁用/断线停播、关闭状态不被异步回写覆盖，以及朗读哨兵不进入历史、设置、日志
  或后端事件。该结果使用假语音引擎，不代表真实扬声器已发声。
- 指定语音和 OpenAI Reply voice 已完成非设备链路：真实 SAPI 枚举、选择、无效
  选择拒绝和跨层转发通过；OpenAI 通过 WinHTTP 向可覆盖端点发出 `gpt-4o-mini-tts`
  PCM16/24 kHz/mono 请求，首个完整 PCM 样本到达后才打开 24 kHz 单声道输出，最多
  保留 8 个播放缓冲，并拒绝尾部半样本。本地 HTTP 假服务验证了路径、Bearer 头、
  JSON 参数、分段响应、顺序写入、首块前回退、播放开始后失败不重播和停止清理。
- Windows 凭据管理器使用独立目标 `Freefall/openai-speech-api-key`，不会把旧版
  无 provider 区分的通用密钥槽误当作 OpenAI 密钥；环境变量 `OPENAI_API_KEY`
  仍作为部署覆盖。设置页只能单向提交、保存后立即清空输入框并显示“已配置/未
  配置”，后端从不回传密钥；真实 Credential Manager 保存、读取、清除与无效
  控制字符拒绝通过，错误不回显凭据。
- 最新自动回归：Windows Tauri 客户端 73 项通过、2 项显式忽略；
  `node --check ui/app.js`、协议与 core 合计 136 项和 debug 构建通过。此结果
  仍使用本地假 HTTP 服务/假输出设备，不代表真实 OpenAI 账户或真实扬声器已验收。
- 多步骤教学与标注保存恢复已完成：模型编号步骤会保存逐步快照，
  “上一步/下一步”恢复对应标注画面；标注以固定用户路径原子持久化，并可恢复或
  删除，保存内容明确排除答案卡片、聊天内容和密码字段。Windows Tauri 客户端
  78 项通过、2 项显式忽略；`node --check ui/app.js` 和 release 构建通过。
  已在 release 窗口实际验证“屏幕教学”页面的步骤导航、保存、恢复和删除入口。

### Live 叠加语义与多提供商配置

- Live 与工作模式改为正交状态：Dry-run、Guide、Drive、Background 是基础模式，
  Live 是叠加在基础模式上的独立开关。主页提供唯一的 switch；
  关闭 Live 不改变所选工作模式。
- 左侧不再保留独立的“Live 对话”顶级页面，避免把叠加状态包装成并列模式；
  主页只保留一个 Live 开关，运行阶段、错误、转录、麦克风同意和“停止并静音”
  收在同一主页状态区。Live 开启或等待授权时该区自动展开，提供商与密钥继续留在
  “模型服务”，回复语音继续留在独立的“回复语音”设置页。
- 已连接会话切换基础模式时会重连并重新应用新模式；若切换前 Live 处于开启、
  等待同意或启动状态，重连成功后使用当前选中的 provider 恢复 Live。重连失败或
  provider 密钥缺失时不伪装成已恢复。
- Gemini Live、OpenAI Realtime 与 Qwen Omni 分别使用独立 Windows 凭据槽，可
  同时保存三个密钥；一次 Live 只使用当前选中的 provider，切换 provider 不清除
  其他密钥。只有应用自己启动的 brain 子进程会收到当前 provider 所需的环境变量。
- 模型服务页此前因缺少 `models` pane 的显示选择器而空白，已补齐并新增页面
  显示规则回归；最新 release 真实窗口已确认 Magpie 可选接入与三个 Live 密钥区
  正常显示。
- 最新自动回归：Windows Tauri 客户端 99 项通过、3 项显式忽略；前端 14 项通过；
  release 构建设通过。真实 Gemini Live、真实麦克风/屏幕/扬声器、语音打断以及
  OpenAI Realtime/Qwen Omni 云端连接仍未由这些自动测试替代。

### Magpie 本机模型代理接入

- 范围先限定为规划模型：Windows App 只连接本机 `http://127.0.0.1:3425/v1`
  Magpie 网关注册的模型，写入 brain 的 `provider` 与
  `[base_urls].openai-compatible`。模型推理仍由现有 Python brain 执行，不绕过
  授权、历史和 egress 边界。
- Rust 后端已提供 `magpie_models` 与 `configure_magpie`：只允许回环 HTTP，
  读取并排序 Magpie `/models`，拒绝空模型和控制字符；配置采用临时文件替换，
  保留 brain 配置里的其他字段，并明确返回“需要重启 brain”。
- 后端冒烟已覆盖回环限制、模型列表、chunked HTTP、已有配置更新、新配置生成和
  Windows 文件替换，共 6 项通过。界面入口与真实 brain 任务验收仍待完成。
- Live 不随规划模型自动切换。Magpie 的 `/v1/live`、`/v1/realtime` 与当前
  Gemini/OpenAI Live 协议不同；STT/TTS 也分别需要 model 路由和 keyless 语音
  边界，因此各自作为独立工作包验收，不能用规划模型成功代替。

### 仍未通过

- 真实 WASAPI 拔插、默认设备变化、音频服务重启和睡眠恢复。
- 耳机、笔记本扬声器、外接扬声器的回声门；未通过前只能把“推荐耳机”作为候选
  产品约束，不能宣布公共扬声器完整双工。
- Gemini Live 与 OpenAI Realtime 的真实人声打断、工具打断、停止和重连。
- 多屏混合 DPI、负坐标、移动显示器和真实 RDP/DWM 重启；强制设备重建、缺失字体
  和渲染线程 panic 已由 Gate 覆盖，但不替代真实会话切换。
- Windows 10 上 `WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED` 的命中测试组合尚未
  实测；本机为 Windows 11。
- 真实 provider 的多模式串行、断线联动，以及 Windows 10/11 和真实设备安装矩阵。
- Reply voice 的真实 OpenAI 账户、有效密钥与云端 TTS，真实可听 SAPI/OpenAI
  播放、中文/英文语音包、内置/USB/蓝牙输出、设备切换和长期资源门禁。

当前验证机的两个显示器是 `(0,0) 3120x2080` 和 `(4160,0) 5120x2880`，均为
200% DPI；因此真实双屏捕获已有环境，但“混合 DPI、负坐标和显示器移动”仍未覆盖。
本机未提供 `GEMINI_API_KEY` 或 `OPENAI_API_KEY`，不能把假 brain 测试当作两个真实
provider 的打断、工具取消和重连证据。

运行这些门禁时不得降低验收口径。Capture Gate 的检查结果是捕获后端返回的最终
JPEG 像素，不是 `WDA_*` 样式位；Audio Gate 以三类真实端点上的误打断、尾音和
旧代次残留为准，不以模拟波形代替。
