# 牧云的界面

桌面应用的前端：原生 HTML、CSS 和 ES 模块，没有框架，也没有构建步骤。
页面只负责显示和收集操作，数据和文件都由宿主提供，接口见 [bridge.md](bridge.md)。

## 看演示

双击 `demo.html`。它用假数据，不连接 herdr，也不读真实会话。
改过 `js/`、`mock/` 或 `index.html` 之后运行 `node tools/build-demo.mjs` 重新生成。

## 目录

| 位置 | 内容 |
|---|---|
| `index.html` | 正式页面，内容安全策略也写在这里 |
| `js/lib/grip.js`、`js/sidebar/width.js`、`js/sidebar/split.js` | 拖动边界调大小（左右拖、上下拖共用）；左栏的宽度、上下限和记忆；“项目”和“运行中”各占多高 |
| `js/main.js` | 入口：摆放区域，分派点击和快捷键 |
| `js/bridge/` | 与宿主通信的唯一出口 |
| `js/store.js` | 项目与会话数据 |
| `js/sidebar/` | 左栏：列表（`index`）、菜单（`menus`）、分组（`tags`）、项目的添加、克隆、移走（`projects`）、多选（`select`）、排序和筛选（`look`）、可撤销的提示和进度（`notes`）、就地改名（`rename`）、拖动（`drag`） |
| `js/commands.js`、`js/trail.js` | 命令清单（命令面板、快捷键和快捷键表共用）、前进后退的记录 |
| `js/settings.js` | 设置弹窗：常规、新会话、通知、已归档、已移除 |
| `js/chat/` | 聊天：记录、虚拟列表里的消息、输入框；模型等选择器（`controls`）、排队（`queue`）、确认卡片（`prompt`）、发不出去的说明（`notice`）、`@` 与 `/` 补全（`complete`）、草稿和附件（`drafts` 管内存里的、`draft-store` 管跨重启的存取，`pictures`）、聊天内查找（`find`）、附件上限（`attachments`）、用户消息的比对和整理（`user-message`）、来源报的错（`source-error`）、历史图片的自动缩略和原图（`originals`）、工具的完整输出（`outputs`）、消息下面的操作（`message-acts`）、后台任务（`tasks`） |
| `js/menu.js`、`js/dialog.js` | 菜单与子菜单、确认框，各处共用 |
| `js/content/` | 渲染 Markdown、代码、公式、图和文件链接，聊天与文件预览共用 |
| `js/panel/` | 右侧面板：标签、文件预览、文件夹、看改动（`changes/`）、本机网页预览（`web`） |
| `js/lib/` | 与业务无关的工具 |
| `js/app-name.js` | 应用名只在这里定义 |
| `css/` | `tokens.css` 是定稿的设计变量，其余按区域分 |
| `mock/`、`demo.html`、`tests/`、`tools/` | 演示和检查用，不打包进应用 |
| `vendor/` | 第三方库，见 [vendor/README.md](vendor/README.md) |

依赖方向：`main → 各区域 → content / store → bridge、lib`。区域之间不互相引用，只有新会话页复用聊天的输入框。

## 检查

```bash
node tests/run.mjs                 # Chrome：操作流程、恶意内容、5000 条滚动、外观
node tests/run.mjs '文件|确认'     # 只跑名字里含“文件”或“确认”的；'!5000' 表示除它以外都跑
swift tests/webkit.swift "$PWD"    # 系统 WebView：模块、策略、PDF、原生通道
swift tests/fps.swift "$PWD"       # 系统 WebView：按屏幕刷新率量每帧耗时，会开一个窗口；加 cpu 量静止时的占用
```

第一条需要本机 Chrome 和 `playwright-core`（没有时会用全局 `@playwright/cli` 自带的）。
加 `SHOTS=<目录>` 会顺便存截图。用例在 `tests/run.mjs`，聊天控制部分在 `tests/chat.mjs`，左栏菜单、命令面板和查找在 `tests/side.mjs`，分组、项目和会话的增删改查在 `tests/manage.mjs`，看改动、消息操作、设置、单独窗口和网页预览在 `tests/review.mjs`，带附件消息的回显和上限在 `tests/attachments.mjs`，历史原图和完整输出在 `tests/originals.mjs`，排队列表在 `tests/queue.mjs`。
