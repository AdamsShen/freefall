# Windows 诊断白名单审查

审查日期：2026-12-26。范围是 `clients/windows-app/src` 中所有生产
`ControllerClient::log` 与 `EventLog::write` 调用。本审查不把界面快照、
`history.json` 或需要用户主动导出的文件当作诊断日志。

## 允许写入诊断的字段

| 类别 | 允许内容 | 例子 |
|---|---|---|
| 版本与运行时 | 应用版本、WebView2 版本 | `0.1.0`、`159.0.4402.78` |
| 组件状态 | 固定状态名和 Boolean 迁移 | `startup_hidden`、`consent_approved` |
| 插入状态 | 仅固定生命周期名称和固定结果标签，不含答案文本、确认摘要、键入值或命令正文 | `answer_insert_confirmation_shown`、`returned_to_confirm` |
| 音频设备 | 端点类型、采样率、声道和重试类别 | `capture=48000 Hz 2 ch; render=48000 Hz 2 ch` |
| 音频生命周期 | 固定启动/停止状态、设备错误类别和接收端错误码 | `audio_started: wasapi-shared`、`audio_stopped: capture-and-render-released` |
| 队列与资源 | 峰值、丢弃数和有界队列状态 | `dropped=fifo-overflow`（不得带 PCM） |
| 渲染 | 后端、捕获策略和恢复状态 | `directcomposition-direct2d`、`layered-direct2d-fallback` |
| 错误类别 | 操作系统、音频或窗口创建错误码；保存失败原因 | `audio initialize failed: ...`、`history save failed: ...` |
| 发布门禁 | 固定 stage/check 名称和通过/失败结果 | `frames_written`、`interaction_gate passed` |

## 禁止写入诊断的字段

- 任务标题、答案、步骤正文、确认摘要和用户输入。
- `type`/`type_element` 的键入值、密码值和密码字段内容。
- Live 用户或模型转录、模型音频和 PCM 字节。
- 屏幕帧、截图、绘图文字、绘图参数中的文本和剪贴板内容。
- 原始 brain 导线命令及其序列化 JSON。

## 调用点审查结果

- `runtime.rs` 只记录版本、音频设备/格式、队列丢弃、状态迁移、同意门、
  overlay 后端和历史保存错误；Live 转录只进入内存快照，不进入日志。
- `session.rs` 记录渲染/捕获、UIA 密码遮罩和播放代次失败类别；draw event、
  typed 文本、确认摘要和转录正文都不作为 detail 传入。
- push-to-talk 的 `voice_start_failed`、`voice_capture_failed`、`voice_audio_failed`、
  `voice_input_failed`、`voice_end_failed` 与 `voice_pointer_failed` 只记录底层
  `HostError`/已知失败类别，不包含 PCM、转写、键入文本或指针坐标。
- `audio_started`、`audio_start_failed` 与 `audio_stopped` 只记录固定模式名、
  底层音频初始化错误或固定释放结果；不记录设备友好名称、PCM 或转写。
- `main.rs` 记录启动、托盘、窗口、功能和发布门禁的固定标签；安全停止只记录
  固定原因（`esc_esc` 或 `keyboard_monitor_lost`），快捷键只记录固定角色和
  `down`/`up` 状态。回答插入只记录固定生命周期和固定结果标签，例如
  `answer_insert_confirmation_shown`、`answer_insert_result_shown`、
  `answer_insert_failed` 与 `answer_insert_confirm_failed`，不记录回答正文、
  确认摘要或键入值。WebView 自检的 detail 是代码内固定字符串。
- `EventLog::write` 在写入前移除换行，防止 detail 伪造另一条日志记录。
- `history.rs` 在序列化前清空键入原文；任务标题是历史功能的明确允许字段，
  不是诊断字段。

## 自动哨兵证据

测试：

```powershell
cd clients\windows-app
cargo test diagnostics_and_history_never_persist
```

`diagnostics_and_history_never_persist_task_command_confirmation_or_transcript_text`
把同一个哨兵注入任务标题、命令键入值、Live 用户/模型转录、确认摘要和会话
错误，并把哨兵字节送入 fake Live 播放入口。进程退出后逐个读取该测试目录下的
`controller.log` 和 `history.json`：

- 两个文件都不含键入值、转录、确认摘要、错误文本或音频哨兵。
- `controller.log` 不含任务标题。
- `history.json` 可以保存非敏感任务标题；这是完整历史的产品行为。
- 白名单内的 `history_recovery` 诊断仍能正常写入。

该测试覆盖 Windows controller 的真实落盘路径；它不能替代代码审查，因此每次
新增诊断字段时必须同时更新本表和哨兵测试。

## 可复制诊断报告

设置页的“复制诊断报告”只读取同一份本地日志，但不会原样复制日志：

- 固定事实仅包含应用、Windows、WebView2、会话模式、捕获范围、连接状态、
  所选 Provider/模型名、密钥“已保存/缺失”状态、功能开关、能力是否就绪和
  历史记录数量。
- 最近事件按**精确事件名白名单**保留，最多 60 条、每条最长 260 字符；原始
  detail 一律不进入复制结果。这样即使某个错误文本意外带入任务内容或凭据
  形状，也不会从诊断导出旁路泄漏。
- 文件只接受 512 KiB 以内的现有日志；剪贴板写入失败不会声称成功。
- 自动测试向白名单事件的 detail 注入哨兵，确认该哨兵、未列入白名单的任务
  更新事件、密钥形状和用户目录路径均不出现在报告中；同时验证 60 条上限。

检查命令：

```powershell
cd clients\windows-app
cargo test diagnostic_report
```
