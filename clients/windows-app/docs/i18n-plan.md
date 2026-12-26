# Windows App 中英文界面切换：第一阶段审计与接线说明

## 1. 第一阶段范围

本阶段只新增独立模块，不修改主线正在调整的 `ui/index.html`、`ui/app.js`、`ui/styles.css`、`src/main.rs` 或 `src/session.rs`。

新增文件：

- `ui/i18n-catalog.js`：`zh-CN` 与 `en-US` 的完整文案目录。
- `ui/i18n.js`：语言解析、持久化适配、插值、缺省回退、订阅和可选 DOM 应用接口。
- `ui/i18n.test.cjs`：目录完整性、占位符一致性、语言解析、持久化、回退和 DOM 应用测试。

验证命令：

```powershell
node --check ui/i18n-catalog.js
node --check ui/i18n.js
node --test ui/i18n.test.cjs
```

## 2. 现有文案盘点

当前界面文案分为两类：

1. `ui/index.html` 中直接写死的静态文案，包括导航、标题、说明、按钮、占位符、诊断标签和页脚。
2. `ui/app.js` 中运行时拼接的动态文案，包括连接状态、同意状态、Live 阶段、转录角色、回复语音状态、教学步骤、标注保存结果、历史分组/状态/耗时、确认倒计时和操作错误。

应翻译的范围：

- 导航分组、页面名、功能说明、可访问名称和工具提示。
- 主页的屏幕授权、键鼠授权、连接、工作模式、任务输入和按住说话。
- Live 的提供方、阶段、活动、音频状态、按钮、转录角色和连接详情。
- 回复语音的开关、引擎、音色、语速、密钥状态、说明和试听控制。
- 屏幕教学的多步骤状态、标注保存/恢复/删除结果。
- 历史的搜索、分组、状态、空状态、步骤数、回放、复制和等待确认提示。
- 系统诊断、托盘、WebView2、浮层、快捷键和退出按钮。
- 产品状态、同意结果和所有“动作失败：原因”的前缀。

不应翻译的内容：

- `Freefall`、`Windows`、`WebView2`、`DirectComposition`、`Direct2D`、`OpenAI`、`Live`、`PCM16` 等产品或技术名称。
- Windows 返回的语音名称、模型/服务提供方名称、用户任务标题、模型转录和任务历史正文。
- Rust 返回的原始错误细节。界面应翻译动作前缀和稳定的状态码；未知后端错误作为详情原样显示，不尝试改写。
- `ws://...`、快捷键字符串、数值单位 `Hz`、`fps`、`ms`、`s`、`min`。

## 3. 文案目录约定

目录使用扁平键，避免运行时深层对象查找，也便于静态完整性检查。

```text
nav.home.title
home.consent.granted
live.phase.awaiting_consent
speech.key.configured
overlay.teaching.current
history.copyFailed
system.hotkey.listening
settings.language.enUS
```

规则：

- `zh-CN` 是新增键的第一个来源；`en-US` 必须具有完全相同的键集合。
- 两个语言中的 `{placeholder}` 集合必须一致。
- 动态值只通过 `t(key, values)` 插值，不把用户文本、模型文本或后端错误拼成目录键。
- 英文优先使用不依赖单复数的中性句式，例如 `Records: {count}`、`Steps: {count}`，避免在当前轻量插值器中引入复数规则。
- `data-i18n` 只写 `textContent`；`data-i18n-attr` 使用 `attribute:key;attribute:key`，不使用 `innerHTML`。
- 新增界面功能时，同一次改动必须同时补 `zh-CN`、`en-US` 和覆盖该区域的测试键。

## 4. 设置持久化审计

现有 Windows 设置分为两种位置：

| 设置 | 当前位置 | 特点 |
| --- | --- | --- |
| 当前页面 `freefall-pane` | WebView `localStorage` | 纯界面偏好，Rust 不需要读取 |
| 侧栏宽度 `freefall-sidebar-width` | WebView `localStorage` | 纯界面偏好，读取失败时使用默认宽度 |
| 回复语音开关、引擎、语速、系统语音 | `.freefall/history.speech.json` | Rust 运行时必须读取，包含平台语音能力 |
| OpenAI 密钥 | Windows 凭据管理器 | 敏感凭据，不进入普通设置文件 |

界面语言不需要 Rust 参与推理、浮层或历史。第一阶段模块因此使用可注入的存储适配器，推荐正式接线时沿用 WebView `localStorage`：

```text
key: freefall-language
values: system | zh-CN | en-US
default: zh-CN
```

选择理由：

- 与已经存在的页面选择和侧栏宽度一致，不增加跨进程协议和重启竞态。
- `localStorage` 随 WebView 用户数据持久化，正常重启后保留。
- 模块会对读取、写入异常做非致命处理；存储不可用时仍可在当前进程切换语言。
- 默认保持 `zh-CN`，避免升级后仅因系统语言为英文就突然改变现有用户界面。
- `system` 是显式可选项：按 `navigator.languages` / `navigator.language` 选择第一个受支持的 locale；没有匹配时回退 `zh-CN`。

未来若要求语言设置随账号同步或由 Rust 托盘菜单读取，可在不改变界面调用方的前提下，把模块的 `storage` 适配器替换成 Tauri 设置命令。

## 5. 最小运行时 API

后续在 `app.js` 之前依次加载目录和模块：

```html
<script src="i18n-catalog.js"></script>
<script src="i18n.js"></script>
<script src="app.js"></script>
```

初始化：

```js
const i18n = FreefallI18n.createI18n({
  storage: window.localStorage,
  navigator: window.navigator,
  fallbackLanguage: "zh-CN",
});
```

读取与插值：

```js
i18n.t("nav.home.title");
i18n.t("overlay.saved.saved", { count });
i18n.t("confirm.countdown", { seconds: prompt.countdownS });
```

切换语言：

```js
i18n.setLocale("en-US");
i18n.setLocale("system");
```

订阅变化：

```js
i18n.subscribe(({ mode, language }) => {
  render(snapshot);
  refreshNavigationTooltip();
});
```

静态 DOM：

```html
<button data-i18n="home.consent.request"></button>
<input
  data-i18n-attr="placeholder:home.connect.taskPlaceholder;aria-label:home.connect.taskLabel"
/>
```

```js
i18n.translateDocument(document);
```

模块同时提供 `getMode()`、`getLanguage()`、`has()`、`normalizeLanguage()` 和 `resolveLanguage()`。主界面只需使用少量接口，不需要直接访问目录对象。

## 6. 中文/英文覆盖清单

| 区域 | 静态入口 | 动态内容 | 目录覆盖 | 后续接线注意 |
| --- | --- | --- | --- | --- |
| 品牌与导航 | 品牌副标题、分组、页面标题、说明、工具提示 | `paneMeta`、工具提示 `data-tip` | `brand.*`、`nav.*`、`pane.*` | 切换后必须刷新 `aria-label`、`data-tip` 和当前页面标题 |
| 产品状态 | 初始“正在启动” | `productPhase()` | `phase.*`、`common.*` | 状态函数返回 `t()` 结果，不在常量初始化时求值 |
| 主页与授权 | Hero、屏幕授权、三组信任说明 | 同意状态文本 | `home.*` | 按钮可访问名称和可见文本使用同一键 |
| 服务连接 | 高级设置、模式选项、任务输入 | 连接状态、服务提示、错误前缀 | `home.connect.*`、`mode.*`、`common.failed` | 模式选项同时保留 `value` 不变，只翻译显示文本 |
| 键鼠授权与确认 | 授权卡、确认卡 | 授权结果、倒计时 | `drive.*`、`confirm.*` | 后端摘要保持原文；倒计时模板翻译 |
| 按住说话 | 快捷键卡 | 空闲、按住、收音状态 | `ptt.*` | 快捷键字符串本身不翻译 |
| Live | 卡片、详情、按钮 | 阶段、提供方、活动、音频状态、按钮状态、转录角色 | `live.*` | 阶段映射改为函数或在渲染时调用 `t()`；未知阶段保留原码 |
| 回复语音 | 设置项、帮助、密钥区、操作按钮 | 状态、引擎帮助、音色标签、语速、密钥状态、错误 | `speech.*` | 系统语音名称保持 Windows 提供的值 |
| 屏幕教学 | 说明、步骤/保存区、按钮 | 当前步骤、保存/恢复/删除结果、失败前缀 | `overlay.*` | 每次渲染使用当前语言重新生成动态状态 |
| 历史 | 标题、搜索、详情空态 | 分组、状态、数量、步骤数、回放/复制结果、等待时间 | `history.*`、`clock.*` | 已选任务的 DOM 在语言变化后由 `renderHistoryList()`/`selectHistory()` 重绘 |
| 系统诊断 | 标签与初始值 | 就绪、缺失、监听次数、浮层后端 | `system.*` | `DirectComposition`/`Direct2D` 技术名称保持原样 |
| 页脚与退出 | 固定标语、退出按钮 | 无 | `footer.*` | 无状态依赖 |
| 语言设置 | 后续加入系统/应用设置页 | 当前选择、跟随系统结果 | `settings.language.*` | 变更后调用 `translateDocument()`、`render(snapshot)` 并刷新动态历史 |

当前目录已经覆盖现有主页、Live、回复语音、屏幕教学、标注保存、历史、系统诊断和新语言设置所需文案。主线后续新增文案时，需要按相同键约定同步补全。

## 7. 第二阶段接线步骤

1. 仅在 `index.html` 中按顺序加载 `i18n-catalog.js`、`i18n.js`，然后加载 `app.js`。
2. 给静态文案和可访问属性增加 `data-i18n` / `data-i18n-attr`；保持现有元素 `id` 不变。
3. 把 `paneMeta`、阶段标签、历史分组/状态、时钟阶段、语音状态等常量映射改成“键到运行时值”的函数，确保语言变化后重新求值。
4. 将 `app.js` 中的模板字符串改为 `i18n.t(key, values)`。动作名在点击时取当前语言。
5. 在“系统状态”页加入“外观与语言”分组和一个 `select`，选项为 `system`、`zh-CN`、`en-US`。
6. 初始化时先 `translateDocument(document)`，再执行现有 `start()`；语言变化时先翻译静态 DOM，再执行 `render(snapshot)`。
7. 语言变化后刷新当前导航标题、工具提示、历史列表与详情、已展开的高级设置文本；不要重建输入框或覆盖用户正在输入的任务文本。
8. 不翻译任务、转录、历史正文、语音名称和未知后端错误；只翻译稳定的界面壳和动作前缀。
9. 增加真实 WebView2 冒烟检查：切换英文、重启恢复、切回跟随系统、输入框内容不被覆盖、动态状态和工具提示同步更新。

## 8. 第一阶段 Checklist

- [x] 审计 `index.html` 静态文案与 `app.js` 动态文案。
- [x] 审计现有 WebView `localStorage`、Rust 语音设置和凭据存储的边界。
- [x] 建立 `zh-CN` 与 `en-US` 独立目录，覆盖所有现有功能区。
- [x] 固定键命名、占位符、产品名/技术名/用户内容的翻译边界。
- [x] 提供语言标签归一化、系统语言解析、默认中文和回退。
- [x] 提供 `freefall-language` 持久化适配和非致命存储错误处理。
- [x] 提供 `t()`、`setLocale()`、订阅和安全的 DOM 应用接口。
- [x] 测试两种语言的键集合、非空值、占位符一致性、持久化和 DOM 应用。
- [x] 未修改主线正在占用的 HTML、CSS、JS 或 Rust 文件。
- [x] 第二阶段：接入静态 DOM、动态渲染和设置页选择器。
- [x] 第二阶段：真实 Chromium DOM 冒烟，覆盖切换、历史重绘、工具提示/ARIA、输入保留、重启恢复和跟随系统。
- [ ] 第二阶段：WebView2 中英文切换与重启恢复冒烟（接线后执行）。

## 9. 第二阶段完成记录

第二阶段已完成界面接线，未修改 Rust 文件：

- `ui/index.html` 在 `app.js` 前加载 `i18n-catalog.js` 和 `i18n.js`；静态标题、说明、按钮、占位符、导航分组、工具提示、可访问名称、诊断标签和页脚全部绑定稳定目录键。
- “系统状态”页新增“外观与语言”区域，支持“跟随系统 / 简体中文 / English”，选择写入
  WebView `localStorage` 的 `freefall-language`。
- 新增 `nav.sidebar.expand`、`nav.sidebar.collapse`、`ptt.recording`、
  `settings.language.current`、`common.expand` 和 `common.collapse` 的双语键；
  侧栏一键展开/收起按钮会同步更新 `aria-expanded`、
  `aria-label`、`title` 和可见箭头。
- 系统诊断的“展开 / 收起”由两种语言的 DOM 标签控制显隐，不再由 CSS 固定写入中文；
  标题、缩小后的提示、无障碍标签和可见状态会随语言同步变化。
- `ui/app.js` 的页面标题、授权状态、连接状态、模式、Live 阶段/活动/音频、回复语音、
  教学步骤、标注操作结果、历史分组/状态/耗时、确认倒计时、系统状态和动作失败前缀均改为
  运行时 `i18n.t()`；历史步骤状态和耗时条目的工具提示也按当前语言生成。语言切换后重绘
  当前页面、导航提示与历史列表/详情。
- 任务输入、历史标题/步骤正文、转录内容、系统语音名、模型/Provider 名称和未知后端错误
  保持原文；切换语言不重建输入框、不覆盖用户输入。
- 监听系统 `languagechange`：只有当前选择为“跟随系统”时才重新解析浏览器语言；显式选择
  `zh-CN` 或 `en-US` 时不会被系统变化覆盖。
- `scripts/i18n-smoke.ps1` 使用真实 Chromium DOM 运行当前 `app.js`，注入最小 Tauri 桩，
  验证英文切换、动态状态、导航提示、无障碍标签、历史列表与详情重绘、任务输入保留、
  重启后的持久化和“跟随系统”解析。跟随系统测试会切换浏览器首选语言，
  并确认显式选择英文后不会被后续系统语言变化覆盖。

验证结果：

```text
node --check ui/app.js
node --check ui/i18n.js
node --check ui/i18n-catalog.js
node --test ui/i18n.test.cjs
  -> 10 passed
scripts/i18n-smoke.ps1
  -> i18n DOM smoke passed: switch, history redraw, tooltip/aria, task preservation, restart persistence, system following
```

现有 `scripts/poc-smoke.ps1` 已增加 `i18n_switch` 断言；正式 `--self-test` 在真实
WebView2 中切换英文、检查静态 DOM 与动态状态、确认任务输入未被覆盖，再恢复原语言。
真实 WebView2 门禁仍需在重建后的 debug 二进制上执行；侧边任务运行期间主线的 release
窗口保持打开，因此没有启动第二个 Tauri 实例或停止现有进程。
