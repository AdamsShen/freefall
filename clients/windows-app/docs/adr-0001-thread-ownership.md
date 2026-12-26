# ADR 0001：Windows 客户端的线程与 COM 所有权

状态：已接受  
适用范围：`clients/windows-app`

## 决定

Windows 客户端采用一个串行控制面，系统资源由固定 worker 独占：

| 执行单元 | 独占对象 | COM 单元 |
|---|---|---|
| Tauri 主线程 | 窗口、托盘、WebView2 和事件循环 | STA；不调用 `win::init()` |
| `freefall-controller` | 权威应用状态、任务和确认、历史记录器、功能开关及会话命令顺序 | 不初始化 COM |
| `freefall-session` | `Host`、WebSocket、捕获、UIA 和输入后端 | MTA，在线程入口调用 `win::init()` |
| `freefall-audio` | WASAPI 采集/播放、格式转换、输入输出队列和播放代次 | MTA，在线程入口初始化 |
| `freefall-overlay` | 绘制模型、Direct2D/DirectComposition 表面和场景提交 | STA；只在创建窗口和渲染的同一线程访问界面对象 |
| 低层输入钩子 | `WH_KEYBOARD_LL`、`WH_MOUSE_LL` 和不可变命中快照 | 不初始化 COM；不做阻塞调用 |

Tauri command、托盘、快捷键、钩子和后台 worker 都只向 controller 发送消息。只有 `freefall-session` 持有和调用 `Host`。只有 `freefall-audio` 调用音频端点。只有 `freefall-overlay` 的渲染线程访问绘制表面。只有低层钩子线程创建和销毁钩子。

## 消息规则

- 所有队列有上限。状态命令在队列关闭或超时时返回明确错误，不能无限等待。
- 高频状态在 controller 中合并；音频、截图和逐帧计时不经过 WebView。
- 关闭顺序由 controller 发出：禁止新工作、静音音频、停止会话、清空浮层、释放各 worker。每个 worker 只能释放自己创建的系统对象。
- controller 或渲染器发生 panic 时，worker 边界将错误转成有界状态；会话和音频 worker 的致命错误必须触发本机停止，不能留下开着的麦克风或持续输入。

## COM 规则

旧 `freefall_windows::win::init()` 会请求 MTA。它不得在 Tauri 主线程执行，因为 Tao 已在该线程以 STA 创建窗口，第二次改变单元会得到 `RPC_E_CHANGED_MODE`。

COM 接口指针不跨单元传递。需要把结果交给其他线程时，只发送拥有所有权的 Rust 值或可序列化 DTO。后台 session 负责 MTA 捕获和 UIA；overlay 和热键 worker 不依赖主线程 COM 初始化。

## 证据

- `clients/windows-app/README.md` 记录了 POC 中实际触发的 `RPC_E_CHANGED_MODE`。
- `src/runtime.rs` 中 `ControllerClient` 只发送 `RuntimeCommand`；可变 `AppSnapshot` 仅存在于 controller worker。
- `src/hotkey.rs` 通过 controller 命令报告按键状态，不持有应用状态。
- `cargo test` 验证 consent、事件顺序、功能开关、事件 DTO 形状和测试工厂。

## 被拒绝的方案

- **由 Tauri command 直接修改共享 `Mutex<AppState>`**：状态迁移、副作用和事件顺序会散落在入口，无法保证以后停止音频与任务的顺序。
- **在 Tauri 主线程初始化 MTA COM**：会破坏 Tao/WebView2 的 STA 初始化。
- **为音频或桌面浮层增加常驻 WebView**：扩大捕获和输入面，增加内存，并让安全敏感的渲染和音频进入脚本环境。
- **每个 worker 各自连接或停止 brain**：重连和停止会产生竞态，也无法可靠维护单一播放代次。
