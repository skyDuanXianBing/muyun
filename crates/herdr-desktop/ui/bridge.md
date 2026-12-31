# 页面与宿主的接口（bridge v1）

页面（本目录的 HTML、CSS、JS）只负责显示和收集操作；数据、文件、进程和权限都在宿主（Rust）。
页面里只有 `js/bridge/` 会碰通信细节，`mock/` 是同一套接口的演示实现，可以当参照。

- 名字、类型和错误码以本文为准。加可选字段不算破坏；改含义或删字段要升版本。
- 所有 `id`、`binding`、`cursor`、`before` 都是不透明字符串，页面原样传回，不解析。
- 时间一律是毫秒时间戳，大小一律是字节。
- 可选字段写作 `name?`，没有就不传，不要传 `null` 以外的占位值。
- 标 **〔2〕** 的是第二版新增。旧宿主不认识它们也能照常工作：对应的开关缺失时，页面不显示入口。
- 标 **〔3〕** 的是第三版新增，规则同上：每项有自己的开关，没公布就没有入口。〔1〕〔2〕的含义不变。
- 标 **〔4〕** 的是第四版新增，规则同上。界面上“分组”就是颜色标签 `Tag`，“项目”是 herdr workspace，“会话”是 agent 会话。
- 页面不写死任何 agent 的模型名、模式名、命令和按键；这些文字全部来自接口。

### 开关放在哪

| 位置 | 管什么 | 缺失时 |
|---|---|---|
| `app.init` 的 `capabilities` | 宿主自己能不能做：附件、左栏动作、补全文件等 | 不支持 |
| 会话的 `controls` 〔2〕 | 这个会话的 agent 现在能不能做：换模型、排队、停止、回答确认等；〔3〕编辑重发、重新生成、分叉、任务列表、用量 | 不支持 |

两边都管的功能（附件）要两个都为真才显示入口。

## 1. 传输

**页面 → 宿主**：`webkit.messageHandlers.host.postMessage({method, params})`，
用带回复的 `WKScriptMessageHandlerWithReply` 注册，名字是 `host`。始终按成功回复，内容是：

```json
{"ok": true, "result": {}}
{"ok": false, "error": {"code": "not_found", "message": "只写给日志看，不显示给用户"}}
```

**宿主 → 页面**：调用 `window.hostReceive(batch)`，用 `callAsyncJavaScript` 的参数传值，不拼接脚本。

```json
[{"event": "session.patch", "data": {}}, {"event": "agents.changed", "data": {}}]
```

- `batch` 里的事件按顺序处理。流式更新请合并，每个会话每秒最多约 20 次即可。
- `app.init` 返回之前不要发事件。页面重新加载后会再次调用 `app.init`，宿主应清掉旧页面的跟踪。
- 只接受主框架、来源为本应用页面的消息；预览框里的内容不能调用宿主。

**加载方式**：页面用 ES 模块，`file://` 下不能加载，需要两个自定义协议：

| 协议 | 用途 | 要求 |
|---|---|---|
| `app-ui://ui/index.html` | 本目录的静态文件 | 只读打包目录；`.js` 的类型是 `text/javascript`；不打包 `mock/`、`tests/`、`tools/`、`demo.html` |
| `app-file://…` | 图片和 PDF 的内容 | 地址由宿主生成（见 `url` 字段），用一次性的随机串，不含路径；按内容判断类型，只给 `image/*` 和 `application/pdf`，加 `X-Content-Type-Options: nosniff` |

导航代理只放行这两个协议和 `about:srcdoc`；其他导航、新窗口、下载一律拒绝。

## 2. 错误码

| code | 含义 |
|---|---|
| `unavailable` | 后台服务或来源暂时不可用 |
| `timeout` | 超时，未确认结果 |
| `internal` | 其他错误 |
| `not_found` | 文件、会话或项目不存在 |
| `denied` | 系统不允许读取 |
| `too_large` | 超过大小上限；附带 `size` |
| `is_dir` | 目标是文件夹 |
| `unsupported` | 这个会话或文件不支持该操作 |
| `binding_stale` | 窗格里已经是别的会话，或记录被回退过。发送被拒时页面给“重新读取”，不重发 |
| `blocked` | agent 正在等待确认，不能发送 |
| `busy` | 旧码：不能发送，但说不出原因。新宿主改用下面几个 |
| `history_identity_pending` | 身份待确认。可带 `candidateCount` 和 `terminalSessionId`；只向首个仍在运行、来源匹配且可以核验的冲突会话提供“打开终端”。不回传原始窗格编号。 |
| `history_ambiguous` | 有多份记录或多个已确认窗格，不选择其中任何一个 |
| `history_stale`、`history_unavailable`、`workspace_not_found` | 记录已变化、来源不可用或项目已关闭 |
| `resume_timeout`、`resume_duplicate`、`history_launch_failed`、`unsupported_shell` | 恢复未及时确认、重复请求、启动失败或登录 shell 不受支持 |
| `resume_failed` | 其他恢复错误，消息没有发出 |
| `original_folder_missing`〔4〕 | 会话原来所在的文件夹不在了，没有恢复，消息没有发出。不要改到别的文件夹里恢复 |

**〔2〕新增**。页面对每一个都写明原因和下一步，所以请尽量给准确的码。前五个来自 `session.send`，消息都**没有**写入。

| code | 含义 | 页面给的下一步 |
|---|---|---|
| `agent_working` | 真的在运行 | 排队、立即插话（按 `controls.can`） |
| `terminal_draft` | 终端输入框里已有没发的内容。附带 `clearable?: boolean`，不附带内容 | 去终端看、清空并发送（`clearable` 为真时，且要再确认一次） |
| `composer_unrecognized` | 没认出终端里的输入框，可能开着菜单或别的界面 | 去终端看、重试 |
| `screen_changing` | 等到截止时间画面还在变 | 重试 |
| `status_unknown` | 重新检测后仍不知道 agent 的状态 | 重试、去终端看 |
| `queue_gone` | 目标消息已经开始处理或不在队列里 | 刷新；提示“这条已经开始处理，不能再改了。” |
| `prompt_changed` | 确认框已经变了或已经处理，**没有**按下任何选项 | 显示最新的确认框 |
| `option_gone` | 要选的模型、强度或模式已经不在列表里 | 重新读取列表 |
| `unsupported_type` | 这种附件不能发给这个 agent | 说明去掉附件，或把路径写在消息里 |
| `attachment_expired` | 暂存的附件已被清理 | 重新添加 |
| `attachment_failed` | 带图发送且确认回车未排入时返回；可附 `residue:true` | 已有会话放回原稿，残留时提示先到终端处理。首发见下方的核实规则。回车已排入、链路失联或结果不明仍为 `uncertain`，绝不自动重发 |
| `needs_confirm` | 需要用户同意的动作没带 `confirm: true`，什么也没做。危险模式等仍需确认 | 只按对应动作提示；换模型不二次询问或重发 |
| `worktree_dirty` | worktree 里有没提交的改动，附带 `changed?: number` | 再确认一次后带 `force: true` |
| `name_invalid` | 名字为空、太长或含不允许的字符 | 留在编辑状态 |
| `conflict` | 目标已存在，或另一处同时改了同一项 | 刷新后重试 |

**〔3〕新增**。除注明外，返回这些码时都**什么也没做**。

| code | 含义 | 页面给的下一步 |
|---|---|---|
| `not_repo` | 项目不在 Git 仓库里 | 说明，不当作出错 |
| `changes_stale` | 读取或动手之前文件又变了（`rev` 对不上） | 重新读取列表和这个文件，请用户再看一遍 |
| `git_locked` | 仓库正被另一个 Git 操作占用 | 稍后重试 |
| `point_gone` | 来源里已经没有这个位置，不能从这里编辑、重新生成或分叉 | 重读会话 |
| `url_not_allowed` | 不是本机网页地址 | 说明只支持本机地址，可改用浏览器打开 |

**〔4〕新增**。返回这些码时都**什么也没做**。

| code | 含义 | 页面给的下一步 |
|---|---|---|
| `tags_full` | 13 个分组都用上了 | 说明上限，请先删除或改用已有的分组 |
| `target_exists` | 要新建或克隆到的位置已经有内容 | 留在表单里换名字或位置 |
| `offline` | 所在的磁盘没有挂上 | 接上磁盘后重试，或从新位置添加 |
| `url_invalid` | 不是能克隆的 Git 地址 | 留在表单里 |
| `url_has_password` | 地址里带密码或令牌 | 请用户去掉，说明会用本机已有的 Git 登录 |
| `auth_required` | 远程要求登录，本机没有可用的凭据 | 请用户先在终端里登录 Git |
| `network` | 连不上远程 | 重试 |
| `git_missing` | 本机没有可用的 Git | 说明 |
| `undo_gone` | 这次移走已经不能撤销 | 从“最近移走的”里重新添加 |

## 3. 数据结构

```ts
Tag      { id, name, color: "#rrggbb", colorDark?: "#rrggbb" }   // id 就是颜色的编号，换颜色后 id 会变
Project  { id, tagId, name, path,                     // path 是显示用的完整路径
           git?: boolean,                             // 〔2〕是 Git 仓库，才显示 worktree 菜单
           browseRoot?: string,                       // 〔4〕文件面板最多能往上看到哪里：规范化后的仓库根，等于 path 或是它的上级；不给就是 path
           worktreeOf?: projectId,                    // 〔2〕是哪个项目的 worktree；它自己才能“删除 worktree”
           usedAt?,                                   // 〔4〕最近一次有会话活动的时间，按最近使用排序时用；不知道就不给
           missing?: "gone" | "denied" | "offline" }  // 〔4〕文件夹打不开：不在了、没权限、磁盘没挂上。能打开就不给。
                                                      // 项目的位置不能改；页面让用户从新位置另加一个（folder.pick、project.add、project.rename），旧的由用户移走
Source   { id: "codex" | "pi" | "ccN", name, model?, // ccN 为实际编号，如 cc60、cc101；name 直接显示
           attachmentNote? }                          // 给这个来源发附件时固定加的一行说明，页面显示时去掉，见“附件”

Session  { id, projectId, source, title, updatedAt,   // source 是 Source.id
           live: boolean,                             // 现在有没有在运行的 agent
           state?: "idle" | "running" | "waiting" | "done", // 仅 live 为真时有
           model?,
           provisional?: boolean,                     // 编号是临时的，稍后会换，见 session.renamed
           pinned?: boolean, archived?: boolean,      // 〔2〕牧云自己的标记，不改会话文件
           unread?: boolean,                          // 〔2〕
           renamed?: boolean,                         // 〔2〕title 是用户改过的名字
           hidden?: boolean }                         // 〔4〕用户从列表移除了，只有牧云不显示，来源的文件不动

Suggestion { id, text }                               // 预测用户的下一句

Activity { text, since }                              // “正在运行 npm test”与开始时间
```

- 同一个会话在“项目”区和“运行中”区必须是同一个 `id`；程序重启、恢复运行后 `id` 不变。
- 运行中的会话还对不上历史记录时，先给临时编号并带 `provisional: true`；对上以后发 `session.renamed`。
- 没有标签的项目也要有归属：在 `tags` 末尾放一个名为“未分类”的标签，把它们的 `tagId` 指过去。
- `projects` 的先后就是显示的先后。
- 〔4〕`tags` 的先后就是分组显示的先后，**含用户建的空分组**。末尾那个没有颜色的改名“未分组”，里面没有项目时不放进 `tags`。

### 会话控制〔2〕

`session.open` 返回，之后随 `session.patch` 更新（整份替换）。新会话页用 `source.controls` 取同样的结构。

```ts
Controls {
  model?:  Picker,
  effort?: Picker,                  // 推理强度
  mode?:   Picker,                  // 权限、计划等模式
  usage?:  { used, total?, approximate?: true }, // token；used 必须是实测值，approximate 仅修饰 total
  can: { stop?, queue?, steer?, answer?, attach?, slash?, compact?, rename?,   // 全是 boolean
         edit?, regenerate?, fork?, tasks? },                                  // 〔3〕
  quota?: [{ id, label, percent?, value?, resetsAt? }]  // 〔3〕来源自己报的用量或额度，见下
}
Picker {
  current?: optionId,               // 核实过的当前值，不猜
  currentLabel?: string,            // 当前项不在清单时显示已核实的完整名称
  state?: "loading" | "error",      // 读取中或失败；options 为空，禁选
  default?: optionId,               // 仅新会话：核实过的真实默认选项编号
  settable: boolean,                // 为假时只显示当前值，不能点。比如会话没有在运行
  options: [{ id, label, note?,     // label 直接显示；note 是一句说明
              group?,               // 同组的排在一起并显示组名，比如供应商
              defaultEffort?: optionId, // 仅 model：已核实的默认强度，不以第一档替代
              efforts?: optionId[], // 仅 model：选了它以后可用的强度；不传表示都可用
              risky?: boolean }]    // 仅 mode：不再逐项询问就执行。页面会再确认一次
}
```

- 强度的 `label` 是 low、medium、high、xhigh、max 时，页面显示低、中、高、很高、最高；别的照原样显示。
- 运行中的会话，本来有的 `model`、`effort`、`mode` 某次没给，页面留着位置并写明现在读不到，不显示旧值。宿主读到了再推一次 `controls`。
- 选项由来源实时给出。拿不到列表但知道当前值时，给 `options: []` 和 `settable: false`。
- `usage` 没有可靠的已用数时不发。Pi 以当前完整供应商和型号核对 SDK 的上下文总量；只有底栏总量或 SDK 与底栏相差超过 5% 时使用底栏值并带 `approximate: true`，页面在总量前标「约」。未知总量省略，不能从百分比倒推。
- 〔3〕`quota` 只放来源明确给出的数，不换算、不估算、不补缺。`label` 和 `value` 直接显示（如“本周额度”“$1.20”），
  `percent` 是已用的百分比（0–100），`resetsAt` 是毫秒时间戳。一项都没有就不传这个字段。
- `can` 说的是“现在支持”，不是“这一刻能按”。运行中也要保持 `queue`、`steer`，不要随状态来回变。

### 后台任务和子任务〔3〕

```ts
Task { id, kind: "command" | "agent" | "other", title,
       state: "running" | "done" | "failed" | "stopped" | "unknown",
       since?, endedAt?, note?,       // note 是一行说明，比如最近在做什么
       sessionId? }                   // 子任务有自己的会话记录、能打开时才给
```

`session.open` 和 `session.patch` 里的 `tasks: Task[]` 按开始先后排列，整份替换。需要 `controls.can.tasks`。
只放来源明确报告的任务，不从终端画面或命令文字里猜。结束的任务可以保留到下一轮开始。

### 排队的消息〔2〕

```ts
Queued { id, clientId?, text, attachments?: number, delivery: "queue" | "steer", removable: boolean,
         editable?: boolean, movable?: boolean, resumable?: boolean, pausedReason?: string }
```

`session.open` 和 `session.patch` 里的 `queue: Queued[]` 按执行先后排列，整份替换。
后台是唯一队列来源，服务返回的 `text` 直接用于显示，宿主不单独缓存正文。新窗口、重开或热交接后按新的绑定读取，不按原终端编号查找文字。每次刷新替换整份，缺少 `queue` 不代表清空。`clientId` 仅去重、消除本地临时行；消息进入对话后照常走 `upsert`。真重启后队列为空，页面仍记得未发条目时提示“没有发出”，允许放回输入框，不自动重发。

本版只排纯文字，每会话 8 条、全局 64 条；带图请等空闲。已开始的条目不可修改，动作以逐条布尔值为准，缺省不支持。`pausedReason` 为 `manual_input | terminal_draft | blocked | source_error | quota | stopped | binding_stale | composer_unrecognized | uncertain | status_unknown | handoff | unavailable`；暂停整队，只有暂停队首可 `resumable`，必须用户显式继续。

### 等待确认〔2〕

```ts
Prompt {
  id,                               // 确认框每变一次就换一个
  kind: "approve" | "choice" | "text",
  title,                            // “想运行一条命令”“用哪个数据库？”
  why?,                             // agent 给的理由
  cwd?,                             // 在哪个目录
  body?: { type: "command" | "diff" | "text" | "markdown", text, truncated?: boolean }, // 截断与折叠不是一回事
  options: [{ id, label, note?, role?: "allow" | "deny", risky?: boolean }], // 按终端顺序，危险项单独确认
  multi?: boolean,                  // 可以选多个
  cancellable?: boolean,            // 明确为真才能取消
  input?: { label?, placeholder?, optionId? }, // 指定 optionId 时文字仅随该选项提交
  step?: { index, total }           // 连续几道题时的位置，index 从 1 开始
}
```

- 随 `session.open` 和 `session.patch` 的 `prompt` 下发，`null` 表示已经处理完。
- 有可靠依据才给 `prompt`。只知道在等确认、认不全选项时不给，页面显示“去终端确认”。
- `options` 必须和终端里的一致，不补、不合并，尤其“以后都允许”这一类要保留原意。
- 给了 `prompt` 就不用再给 `ask` 内容块；两个都有时页面只显示 `prompt`。

### 消息与内容块

```ts
Message { id, role: "user" | "assistant" | "system", ts?, clientId?,
          state: "done" | "streaming",
          point?: string,                             // 〔3〕来源里的位置，见“消息操作”
          blocks: Block[] }

Block =
  { id, type: "text",   md }                          // 回复正文，Markdown 原文
  { id, type: "plain",  text }                        // 用户消息，按原文显示
  { id, type: "image",  name, url? }                  // 用户发的图片
  { id, type: "tools",  calls: Call[] }               // 连续的工具调用合成一块
  { id, type: "files",  files: Change[] }
  { id, type: "ask",    what?, why?, detail?, choices? } // 等待确认
  { id, type: "notice", text }                        // 一行灰字
  { type: "interrupted" }                             // 只放在 role:"system" 里，显示一行灰字“已中断”
  { id, type: "error",  kind?, detail?, resetsAt? }   // 来源这一轮报的错，见下
  { id, type: "unknown" }                             // 认不出的内容，不要丢掉也不要猜

Call   { kind: "read" | "run" | "edit" | "search" | "web" | "other",
         name?,                                       // kind 为 other 时显示的工具名
         target, note?, output?, truncated?: boolean, // output 建议截到 20 KB
         state: "running" | "done" | "failed" | "unknown" }
Change { path, added, removed, diff? }                // diff 是统一差异文本，行首为 + - @ 或空格
```

- 消息 `id` 和块 `id` 在重读、翻页、实时更新之间保持不变；页面靠它们保住展开状态和滚动位置。
- **`error`** 放在助手消息里，和已经写出的部分回复同在一条也行。`kind` 是下面之一，拿不准就不给，页面显示“这一轮出错了”：
  `credits` 余额不足、`quota` 额度用完、`auth` 登录或密钥失效、`denied` 没有权限、`rate_limit` 限流、`timeout` 超时、`network` 连不上、
  `overloaded` 服务太忙、`model` 模型用不了、`context` 对话太长。中文说明由页面写。`detail` 是来源的原文，最多 4 KB，默认收起；
  宿主先去掉请求编号、密钥、地址和个人目录，页面会再挡一遍。`resetsAt` 是来源明确给出的恢复时间，毫秒。
  来源自己还在重试的不要给，等它放弃了再给。重发由页面用普通的 `session.send` 发一条新消息，只在最后一轮出错、会话空闲时出现。
- **中断**：来源自己写进记录的中断标记（如 `[Request interrupted by user]`）不是用户说的话，用 `role:"system"`、`blocks:[{type:"interrupted"}]` 给出，不给原文。只认来源字段能证明是它自己写的，用户打的同样文字仍是普通消息。
- **回退**：被退掉的内容用 `session.reset` 让页面整段重读，`session.open` 只返回还在的消息。
- `ask` 没有可靠依据时可以只给 `{id, type}`。确认处理完后，用 `upsert` 把这一块去掉或换成 `notice`。
- 页面对 `ask` 只显示一个按钮“去终端确认”。能在聊天里回答的确认用上面的 `Prompt`；`ask.choices` 不再使用。

### 未提交的改动〔3〕

```ts
Changes { rev, branch?, files: Changed[], total, truncated?: boolean,    // files 最多 2000 项，total 是实际数量；都只算项目文件夹里面的
          outsideTotal?: number }    // 〔4〕同一个仓库里、项目文件夹以外还有几个没提交的改动；有值且大于 0 时页面提示一行，不列出、不能操作

Changed { path,                       // 相对项目文件夹，用来显示和回传
          file?,                      // 规范化后的绝对路径，文件还在时才有，给 files.read 用
          from?,                      // 改名前的路径
          area: "staged" | "unstaged" | "untracked" | "conflict",
          status: "modified" | "added" | "deleted" | "renamed" | "type",
          added?, removed?,           // 行数；二进制、太大或没算时不给，不要给 0
          binary?: boolean, size?,
          rev }                       // 这个文件这一侧的版本，内容变了就变

FileDiff { rev, diff?: string,        // 统一差异文本，含 @@ 行，不含 diff --git 等文件头
           binary?: boolean }         // 为真时不给 diff
```

- 同一个文件既有暂存的改动、又有没暂存的改动时，是两项，`area` 不同。
- 项目只是仓库里的一个子文件夹时，只列这个文件夹里的。子模块只作为一项列出，不进去。
- 忽略的文件不列。文件名含空格、换行、非 UTF-8 时也不能错位（用 `-z` 一类的输出）；无法表示的路径不列，但计入 `total`。

## 4. 方法

### 应用

| 方法 | 参数 | 返回 |
|---|---|---|
| `app.init` | — | `{version, sources: Source[], tags: Tag[], projects: Project[], agents: Session[], prefs: object, window: {fullscreen}, capabilities}` |
| `app.openUrl` | `{url}` | `{}`。只接受 `http:`、`https:`，交给默认浏览器 |
| `clipboard.write` | `{text}` | `{}` |
| `prefs.set` | `{patch}` | `{}`。合并保存，下次由 `app.init` 原样带回；内容由页面自定，宿主不解析 |
| `draft.get` | `{sessionId}` 或 `{projectId}`（新会话） | `{draft?: {text, files?: number, unsure?: {at, images, after?}}}`，不存在或过期省略 draft |
| `draft.set` | 同上二选一，另加 `text, files?: number, unsure?: {at, images, after?}` | `{}`，空文字删除。files 仅为附件数量，不保存图片、名称或路径 |
| `app.closeReady` | `{}` | `{}`，仅在收到 app.closing 并写完草稿后通知 |
| `theme.set` | `{theme: "auto" \| "light" \| "dark", effective: "light" \| "dark"}` | `{}`。用来同步窗口和原生终端的配色 |
| `window.drag` | — | `{}`。在顶部空白处按下鼠标时调用，对应 `performWindowDragWithEvent` |
| `window.zoom` | — | `{}`。双击顶部空白处 |

〔2〕`app.init` 还返回 `palette?: Tag[]`：可以选的全部颜色标签，含现在没有项目的；`tags` 仍然只放要显示的。

〔3〕`window` 还有 `{kind?: "main" | "session", sessionId?, pinned?: boolean}`，见“窗口”。

`agents` 是正在运行的会话。`capabilities` 是对象，缺少的键按不支持处理：
`{attachments?: boolean, moveProject?: boolean, submit?: boolean, create?: boolean, stop?: boolean}`。
桌面端只在本地服务同时支持受控提交与后台恢复时开启 submit；缺少能力时只读。新建另受 create 开关控制。
`stop` 是旧开关，新宿主按会话给 `controls.can.stop`，两者有一个为真就显示。`answer` 已由 `controls.can.answer` 取代。

〔2〕新增的键，除注明外都是 boolean，缺少就不显示对应入口：

| 键 | 对应的方法 |
|---|---|
| `attachmentLimits` | 对象 `{types?: string[], maxFiles?, maxBytes?, maxTotalBytes?}`，见“附件” |
| `completeFiles` | `complete.files` |
| `predictionSettings` | `prediction.settings`：参数 `{enabled?, model?}`，空对象只读；返回 `{enabled, model, available: string[]}`，`auto` 跟随可用模型。Codex 预测使用近期对话并消耗额度；服务未单独公告时隐藏。 |
| `controlsRefresh` | `controls.refresh`，仅后台单独公告 `transcript.refresh_controls` 时 |
| `newControls` | `source.controls`，以及 `session.create` 的 `model`、`effort`、`mode` |
| `projectRename`、`projectClose`、`projectTab` | `project.rename`、`project.close`、`project.newTab` |
| `projectOrder` | `project.move` 的 `before` |
| `openIn` | 字符串数组，`project.openIn` 支持的程序：`"vscode"`、`"finder"` |
| `worktrees` | `worktree.*` |
| `tagRename` | `tag.rename` |
| `sessionMarks` | `session.mark`、`history.list` 的 `archived` |
| `sessionRename` | `session.rename`（宿主至少能存显示名） |
| `drafts` | `draft.get`、`draft.set`、`draft.changed`、`app.closing`、`app.closeReady` |
| `sessionRef` | `session.ref` |
| `sessionEnd` | `session.endInfo`、`session.end`，仅后台公告 `transcript.end` 和 `transcript.controls` 时 |

〔3〕新增的键，都是 boolean，互相独立：

| 键 | 对应的方法 |
|---|---|
| `changes` | `changes.list`、`changes.diff`、`changes.watch`，事件 `changes.changed` |
| `changesStage` | `changes.stage`、`changes.unstage` |
| `changesRevert` | `changes.revert` |
| `notifications` | `notify.get`、`notify.set`、`notify.openSettings`，系统通知 |
| `badge` | `notify.set` 的 `badge`，Dock 角标 |
| `autoUnread` | 会话完成或等确认、而用户没在看时，宿主自己把 `unread` 设为真 |
| `archivedAll` | `history.archived` |
| `sessionWindow` | `session.window` |
| `windowPin` | `window.pin` |
| `webPreview` | `web.*`，事件 `web.state` |

〔4〕新增的键，都是 boolean，互相独立：

| 键 | 对应的方法 |
|---|---|
| `tagManage` | `tag.create`、`tag.delete`、`tag.recolor`、`tag.move`，并且 `tags` 含空分组。需要 `palette` |
| `projectAdd` | `folder.pick`、`project.add` |
| `folderDrop` | `folder.dropped`。需要 `projectAdd`；宿主要能核实文件夹确实来自刚才那次拖放，做不到就不要公布 |
| `folderScan` | `folder.scan`、`folder.scanStop`。需要 `projectAdd` |
| `projectCreate` | `project.create`、`folder.pick`、`folder.home` |
| `projectClone` | `clone.start`、`clone.cancel`、`folder.pick`、`folder.home`，事件 `clone.state` |
| `projectRemove` | `project.remove`、`project.restore`、`project.removed`、`project.forget`。有它时页面不再用 `project.close` |
| `projectBatch` | `project.moveMany` |
| `sessionHide` | `session.mark` 和 `session.markMany` 的 `hidden`、`history.hidden` |
| `sessionBatch` | `session.markMany` |
| `historyFilter` | `history.list` 的 `filter` |
| `cc101History` | `history.list` 的 `cc101` 探测请求及 `cc101Error`；无此能力不发探测，仍显示旧窗口提示 |

**上次发送未确认。** 仅会话文字草稿可附 `unsure:{at, images, after?}`，分别为点发送时的 Unix 毫秒、图片数（0–8）及发送前最后一条消息编号。下一次普通写入不带标记即清除。不保存附件本身。重开时先按 `after` 区分新旧消息，编号失效时用来源的 `Message.ts` 毫秒、正文和图片数共同核对。已确认则删除，不放回；未找到或无法核实才放回并提醒先检查对话，不自动发送。

**会话引用和结束。** `session.ref` 仅由私有 reader 在用户点击复制时读取工作目录及来源编号；临时会话不提供编号。结束仅对正在运行的正式绑定开放。窗口内一次性票据有效期 60 秒，绑定页面与会话。只有空闲、无排队且明确识别终端输入为空（`draft:false`）才免弹框，仍须带单次票据和 `confirm:true`，识别不明按有草稿处理。确认框说明会中断当前轮、不会发送的排队数，以及仍可从历史继续；已经开始写入的队首不计入排队。确认后先补写本地草稿，再核对状态和队列版本，待发文字按顺序用空行隔开追加，落盘后才请求后台结束。超出 64 KiB 返回 `too_large`，不结束。除运行转空闲外，状态或队列变化返回 `conflict`，重新获取票据并再次询问；不自动重试。末窗格由后台先开同目录普通终端保留项目，失败返回 `history_launch_failed`。明确拒绝则撤回本次追加，结果不明返回 `timeout` 并保留草稿，提示先查左栏。宿主追加和撤回时的 `draft.changed` 也通知发起窗口，先于结束回包。

仅在 `capabilities.drafts` 为真时读取或保存未发送的文字。停止输入约 1 秒写入，清空、发送成功或入队立即删除；失败保稿，结果不明等正式回显，修改旧消息的内容不存。恢复时提示图片未保留，不自动发送。独立本机文件按请求到达顺序原子替换，权限 0600；单条最多 64 KiB，超出返回 `too_large` 并保留上一次内容。最多 100 条，30 天过期。会话改号在通知页面前迁移，不覆盖新编号的现有草稿。草稿不进入偏好、后台或日志。

排序方式、筛选条件、折叠状态都由页面用 `prefs.set` 保存。搜分组名、项目名和路径由页面自己做，会话标题仍用 `history.search`。

外观、字号、发送键、忙时默认、新会话默认模型、工具过程的详略都由页面用 `prefs.set` 保存，不需要宿主支持。
**默认模型**只是页面在 `session.create` 里替用户填好 `model`、`effort`（需要 `newControls`），宿主不得把它写进 agent 自己的配置；
页面不会默认 `mode`。

### 项目与历史

| 方法 | 参数 | 返回 |
|---|---|---|
| `history.list` | `{projectId, cursor?, limit, archived?: true〔2〕}` | `{items: Session[], next?, total?, failed?: string[], archivedTotal?〔2〕}`，按时间从新到旧；`total` 是总数；`failed` 是没读到的来源；已证实无可用窗口且无离线索引时另带 `cc101NeedsWindow:true`，旧版保留“以前的 cc101 会话要先开一个 cc101 才能看到，会话没有丢”。新能力见下文 |
| `history.search` | `{query}` | `{projectIds: string[], sessions: Session[]}`，按项目名和会话标题匹配，不搜正文。已归档的命中保留 `archived:true`，页面从普通搜索结果滤掉；非归档时该字段可省略 |
| `project.move` | `{projectId, tagId?, before?: projectId \| null〔2〕}` | `{}`，成功后发 `tree.changed`。`tagId` 需要 `moveProject`，`null` 表示不要颜色；`before` 需要 `projectOrder`，排到那个项目前面，`null` 表示最后 |

`sources.changed {sources: Source[]}` 由宿主后台发现后发布，整表替换；启动时可为空。只展示已发现的命令，容器版账号的编号是来源标识的一部分，不能以其他账号代发或代恢复。新建页当前账号消失时保留草稿并等待用户重新选择。旧的 `cc101`、`cc101History`、`cc101NeedsWindow` 和 `cc101Error` 名称仍兼容；后三者是容器读取能力及提示，不是账号选择器。

页面只为展开的项目调用 `history.list`，首次 `limit` 为 5，点“展开更多”为 20。

有 `cc101History` 时，先普通读取以显示其他来源。仅用户手动展开缺少 cc101 来源的项目、点“查看 cc101 的旧会话”或“重试”，可追加一次无游标、非归档的 `history.list`，附 `cc101:"discover"|"retry"`；自动展开、预热、搜索、定时刷新不发。等候超 5 秒提供重试。一次后台探测缓存所有项目的元数据（含无记录的结果），完成后普通重读；缓存不赋予恢复或写入权限。只读辅助容器不代表运行中会话，空闲自动销毁。
列表可带 `cc101Error:"docker_unavailable"|"image_unavailable"|"volume_unavailable"|"unsupported"|"timeout"|"unverified"|"unavailable"`；显示原因，除 unsupported 均可重试。不开启 Docker。正文、原图和完整输出沿用原入口，Docker 不可用报 `docker_unavailable`，辅助读取失败报 `container_unavailable`，不要求先开一个窗口。
〔2〕置顶的排在最前；归档的不出现，`total` 也不算它们，数量放在 `archivedTotal`。传 `archived: true` 时只列归档的。

#### 左栏动作〔2〕

都返回 `{}`（另有说明的除外），成功后由宿主发 `tree.changed`、`agents.changed` 或 `history.changed`，页面不自己改列表。

| 方法 | 参数 | 说明 |
|---|---|---|
| `project.rename` | `{projectId, name}` | 空名字表示恢复成文件夹名 |
| `project.close` | `{projectId, confirm: true, group?: true}` | 只关闭 herdr 里的项目，不删文件。`group` 表示连同它的 worktree 一起关 |
| `project.newTab` | `{projectId}` | 在 herdr 里新建一个终端标签页，不抢其他客户端的焦点 |
| `project.openIn` | `{projectId, app: "vscode" \| "finder"}` | |
| `worktree.list` | `{projectId}` | `{items: [{path, branch?, projectId?}]}`，`projectId` 有值表示已经打开 |
| `worktree.create` | `{projectId, branch}` | `{projectId}`，新建并打开 |
| `worktree.open` | `{projectId, path}` | `{projectId}` |
| `worktree.remove` | `{projectId, confirm: true, force?: true}` | `projectId` 是 worktree 自己的。会删除文件夹；有没提交的改动时返回 `worktree_dirty` |
| `tag.rename` | `{tagId, name}` | 空名字表示恢复默认名 |
| `session.rename` | `{sessionId, title}` | `{scope: "source" \| "local"}`，优先用来源自己的命名，没有就只存牧云的显示名。空标题表示恢复原名 |
| `session.mark` | `{sessionId, pinned?, archived?, unread?}` | 只存牧云的偏好 |
| `session.ref` | `{sessionId}` | `{path?, nativeId?}`，会话的工作目录和来源里的编号，供复制 |
| `session.endInfo` | `{sessionId}` | `{state:"idle"\|"working"\|"blocked", queued:number, draft:boolean, ticket:string}`，只在点击结束会话时获取 |
| `session.end` | `{sessionId, confirm:true, ticket}` | `{ok:true, reopen?:boolean, exiting?:boolean}`。后台 `still_exiting` 表示窗格已关但原进程退出未核实，映射为 `exiting:true`，保留队列草稿，不重发结束。未核实退出前，同记录恢复（含普通发送触发）一律拒绝。确认时最多等 4 秒，只在确认原进程和 cc101 原容器均已退出时给 `reopen:true`。仅对刚关闭的同一 cc101 会话，恢复前允许一次只读、无网、仅挂 projects 子卷的原记录核验；不传正文，不扫描其他记录。未明确获准不提供按钮 |
| `session.reopen` | `{sessionId}` | `{ok:true}`，仅同窗 5 分钟内刚结束的会话可成功一次；走历史后台恢复，不写入任何消息。只有核实成功才消耗授权，失败不续期。仅明确未启动的 `history_identity_pending` 在“正在重新打开”中最多再核实 3 次；仍未核实、`still_exiting` 或明确失败时可手动再点。超时、失联或结果不确定不自动重试，先检查运行中会话 |

`confirm: true` 表示用户已在页面上确认过。宿主也要检查，没有就返回 `needs_confirm`。

归档只改牧云本地标记，不改来源记录。运行中先确认“关闭并归档”，`session.end` 成功即可按同一正式编号调用 `session.mark {sessionId, archived:true}`，不必等左栏刷新；关闭失败或结果不明不得继续。批量用 `session.markMany`，页面跳过仍运行的会话；恢复或撤销传 `archived:false`，不自动恢复已关闭的进程。标记失败不代表关闭失败。

〔3〕`history.archived` `{cursor?, limit}` → `{items: Session[], next?, total?}`：全部项目里已归档的会话，按时间从新到旧，给设置页用。

#### 增删改查〔4〕

成功后由宿主发 `tree.changed`、`agents.changed` 或 `history.changed`，**先发事件再返回**，页面拿到返回值时就能在左栏里定位到它。
herdr 自己的界面改了分组、顺序或项目，也要发 `tree.changed`；页面从不缓存旧的分组再写回去，每次只传这一次改的那一项。

**分组**

| 方法 | 参数 | 返回与说明 |
|---|---|---|
| `tag.create` | `{tagId, name}` | `{}`。`tagId` 是 `palette` 里还没用的颜色；已经在用返回 `conflict`，没有空的返回 `tags_full`。加到最后（“未分组”之前） |
| `tag.delete` | `{tagId, confirm: true}` | `{}`。里面的项目移到“未分组”，**不关闭**，先后不变；名字一并清掉 |
| `tag.recolor` | `{tagId, to}` | `{}`。整组换成另一个没在用的颜色，名字、位置和项目都带过去；已经在用返回 `conflict` |
| `tag.move` | `{tagId, before: tagId \| null}` | `{}`。排到那个分组前面，`null` 表示最后（“未分组”之前）。`before` 已经不在返回 `conflict` |

改名仍用 `tag.rename`。

**选文件夹、拖文件夹**

```ts
Folder { path, name, projectId?,      // 已经在左栏里时给 projectId
         git?: boolean,
         code?: ErrorCode }           // 打不开时给原因，比如 denied
```

| 方法 | 参数 | 返回与说明 |
|---|---|---|
| `folder.pick` | `{purpose: "add" \| "parent", start?: path}` | `{folders: Folder[]}`，系统选择框，允许新建文件夹；只有 `add` 可以多选；取消返回空数组 |
| `folder.dropped` | — | `{folders: Folder[]}`。页面在左栏上收到 `drop` 后马上调用，宿主给**刚结束的那次拖放**里的文件夹，只能取一次，3 秒后作废。拖的是文件时不在里面 |
| `folder.scan` | `{path, scanId}` | `{items: Folder[], truncated?: boolean}`，找里面的 Git 仓库。建议最深 3 层、最多 200 个、最多 5 秒，到了就返回已经找到的并带 `truncated`；不跟随符号链接，跳过 `node_modules` 和隐藏文件夹；进了一个仓库就不再往里找 |
| `folder.scanStop` | `{scanId}` | `{}`，让那次 `folder.scan` 马上返回已经找到的 |
| `folder.home` | — | `{path}`，第一次新建或克隆时默认放在哪里，比如“~/Projects”，要是真实存在的文件夹。之后页面记住用户上次选的 |

**项目**

| 方法 | 参数 | 返回与说明 |
|---|---|---|
| `project.add` | `{paths: string[], tagId?}` | `{items: [{path, projectId?, existed?: true, code?}]}`，一项对一项。同一个文件夹（规范化后比较）已经在左栏时给 `existed: true` 和原来的 `projectId`，不重复加，也不改它的分组。选了子目录就加子目录，不换成仓库根。个别失败用 `code` 说明，不影响其他的 |
| `project.create` | `{name, parent, git?: true, tagId?}` | `{projectId}`。新建 `parent/name`；已存在且不是空文件夹返回 `target_exists`，绝不覆盖。`name` 不能含 `/`，不合规返回 `name_invalid`。中途失败只清理自己建的 |
| `clone.start` | `{url, parent, name, tagId?}` | `{jobId}`。只检查参数并开始，进度走 `clone.state`。目标规则同上。`url` 按参数传给 git，不拼进命令行，以 `-` 开头的拒绝；不弹密码框（`GIT_TERMINAL_PROMPT=0`） |
| `clone.cancel` | `{jobId}` | `{}`，停下并删掉这次建的文件夹；最后以 `clone.state` 的 `cancelled` 为准 |
| `project.remove` | `{projectIds, confirm: true}` | `{undoId, failed?: [{projectId, code}]}`。从左栏移走，**绝不删文件**。里面运行中的会话会停止（页面已写明并确认）。worktree 不会自动带上，页面会一起列出 |
| `project.restore` | `{undoId}` 或 `{path}` | `{items: [{path, projectId?, code?}]}`。回到原来的分组、先后和名字；停掉的会话不自动恢复，仍可从历史继续。分组已经没了就放“未分组”。`undoId` 至少保留 10 分钟，过期返回 `undo_gone` |
| `project.removed` | `{limit}` | `{items: [{path, name, removedAt, missing?}]}`，最近移走的，从新到旧，不含已经加回来的 |
| `project.forget` | `{path}` | `{}`，从“最近移走的”里去掉这条记录 |
| `project.moveMany` | `{projectIds, tagId: tagId \| null}` 或 `{projectIds, before: projectId \| null}` | `{}`。几个项目一起换分组，或一起挪到某个项目前面；彼此的先后不变，全部成功或都不动。两样**只能传一样**，都传返回 `unsupported` |

**会话**

| 方法 | 参数 | 返回与说明 |
|---|---|---|
| `session.mark` | 多一个 `hidden?` | 同〔2〕。隐藏的会话不出现在 `history.list`、`history.search`、`history.archived` 里，数量也不算。**正在运行的不能隐藏**，返回 `unsupported`；隐藏后又运行起来时自动取消隐藏 |
| `session.markMany` | `{sessionIds, pinned?, archived?, unread?, hidden?}` | `{failed?: [{sessionId, code}]}` |
| `history.hidden` | `{cursor?, limit}` | `{items: Session[], next?, total?}`，给设置页恢复用 |
| `history.list` | 多一个 `filter?: {sources?: string[], states?: State[]}` | `State` 是 `"running" \| "waiting" \| "done" \| "idle" \| "ended"`，`ended` 是没有在运行的。两个条件要同时满足，条件里几项满足一项即可；`total`、`next` 都按筛选后的算 |

- 不提供“从硬盘删除文件夹”和“删除会话文件”，宿主也不要留这样的接口。
- `clone.state` 在重新加载页面后要能接上：`app.init` 可以多返回 `clones?: CloneState[]`，放还没结束的。

### 看改动〔3〕

| 方法 | 参数 | 返回 |
|---|---|---|
| `changes.list` | `{projectId}` | `Changes`；不是 Git 项目返回 `not_repo` |
| `changes.diff` | `{projectId, path, area, rev}` | `FileDiff` |
| `changes.watch` | `{projectId: string \| null}` | `{}`。看改动的面板开着时才传项目，关掉传 `{projectId: null}`；每个窗口各算各的 |
| `changes.stage` | `{projectId, items: Item[]}` | `Result`，用于 `unstaged`、`untracked` |
| `changes.unstage` | `{projectId, items: Item[]}` | `Result`，用于 `staged` |
| `changes.revert` | `{projectId, items: Item[], confirm: true}` | `Result`，只用于 `unstaged`、`untracked` |

```ts
Item   { path, area, rev }            // 原样来自 changes.list
Result { failed?: [{ path, code }] }  // 没有 failed 就是全部成功
```

- **只读查询不能改仓库**：不刷新索引、不触发钩子和外部差异程序（`--no-optional-locks`、`--no-ext-diff`、`--no-textconv`）。
- `changes.diff`：`unstaged` 是工作区对暂存区，`staged` 是暂存区对 HEAD，`untracked` 把整个文件当作新增，`conflict` 给工作区对 HEAD。
  上限建议 2 MB，超过返回 `too_large` 并附 `size`；页面能流畅显示 1 万行以上，不要在宿主里截断内容却不说。
  读之前和读之后都核对 `rev`，对不上返回 `changes_stale`。
- **动手前先核对全部 `rev`**，有一项对不上就整批返回 `changes_stale`，一个文件都不动。核对之后个别文件失败的放进 `failed`。
- **`changes.revert`**：`unstaged` 恢复成暂存区里的内容，不碰已经暂存的部分；`untracked` 从没被 Git 记录过，还原就是删掉，
  请移到废纸篓，移不了就放进 `failed`，不要直接删除。`staged` 和 `conflict` 传进来返回 `unsupported`。
  没有 `confirm: true` 返回 `needs_confirm`。不跟随符号链接，不碰项目文件夹以外的路径。
- 行内评论由页面自己保存和拼成文字，放进输入框由用户发送，不需要宿主配合。

### 会话

| 方法 | 参数 | 返回 |
|---|---|---|
| `session.open` | `{sessionId, limit}` | `{session, binding, seq, messages, before?, activity?, suggestion?, canSubmit?, resumeOnly?, controls?〔2〕, queue?〔2〕, prompt?〔2〕, tasks?〔3〕}` |
| `session.read` | `{sessionId, binding, before, limit}` | `{messages, before?}` |
| `session.close` | `{sessionId}` | `{}` |
| `session.send` | `{sessionId, binding, clientId, text, attachments: string[], delivery?〔2〕, clearDraft?〔2〕, command?〔2〕}` | `{status: "queued" \| "written" \| "uncertain", delivery?〔2〕}` |
| `session.stop` | `{sessionId, binding}` | `{status?: "stopped" \| "uncertain", reason?: "text_returned"}`；`text_returned` 表示还没开始回答就停了，来源把这句话退回了终端输入框。有结果之前页面不发送 |
| `session.cancelCreate` | `{clientId}` | `{}`；仅撤销本窗口对应点击尚未提交的首句图片，不关标签，不承诺撤回已开始的写入 |
| `session.create` | `{projectId, source, clientId, text, attachments: string[], model?〔2〕, effort?〔2〕, mode?〔2〕, command?〔2〕, confirm?: true〔2〕}` | `{session, starting?: boolean}` |
| `controls.set` 〔2〕 | `{sessionId, binding, model? \| effort? \| mode?, confirm?: true}` | `{status: "applied" \| "unchanged" \| "uncertain", controls?, reason?}` |
| `source.controls` 〔2〕 | `{projectId, source, refresh?: true}` | `Controls`，新会话可选的值。默认项用真实名称，用户未选择时不传选择参数 |
| `controls.refresh` | `{sessionId, binding}` | `{controls}`，按当前正式绑定强制重读，不操作终端 |
| `queue.remove` 〔2〕 | `{sessionId, binding, queueId, expectedText?}` | `{}` |
| `queue.edit` | `{sessionId, binding, queueId, text, expectedText?}` | `{}`，保留原队列和发送编号 |
| `queue.move` | `{sessionId, binding, queueId, index}` | `{}`，目标下标从 0 起 |
| `queue.resume` | `{sessionId, binding, queueId}` | `{}`，仅使用暂停队首编号 |
| `prompt.answer` 〔2〕 | `{sessionId, binding, promptId, optionIds?: string[], text?, cancel?: true, confirm?: true}` | `{status: "answered" \| "uncertain"}` |
| `session.compact` 〔2〕 | `{sessionId, binding}` | `{status: "started" \| "uncertain"}`，需要 `can.compact` |

〔2〕的补充说明：

- **发送方式** `delivery`：`now`（默认，agent 空闲时才写入，运行中返回 `agent_working`）、`queue`（排到这一轮结束后）、
  `steer`（现在就插进正在做的事）。返回的 `delivery` 是实际采用的方式。
  `status: "queued"` 且 `delivery` 是 `queue` 或 `steer` 时，页面把它放进输入框上方的排队列表，等宿主的 `queue` 接管。
  请求 `queue` 时 agent 恰好空闲了，直接写入并返回 `written`。任何方式都不能落进确认框。
- **清空草稿** `clearDraft: true`：只在用户看到 `terminal_draft` 并再次确认后才传。先清空、核实为空，再写入。
- **命令** `command`：用户从命令列表里选的那条的 `id`。`text` 仍是完整文字，例如 `/compact 保留接口约定`。没有这个字段时，
  以 `/` 开头的文字按普通消息对待，能不能发由宿主决定。
- **模型清单**：版本、账号、来源隔离和在途合并归后台。宿主启动有项目时并行预热三来源，不替后台启动来源进程。清单读取和强刷在独立线程等待，最多 15 秒。普通命中先回上次清单；`refreshing:true` 时只追加一次已公告的刷新，清单有变化才发更新事件，不轮询。用户重试调用 `transcript.refresh_source_controls` 或 `transcript.refresh_controls`，不从名字推算编号；不得把 Default / More 等导航项充作模型。先前强度不再支持且未核实默认强度时，保持未选。
- **`controls.set`** 每次只改一项，只影响这个会话，不改用户的全局默认值。核实到新值才返回 `applied`；
  确定没有执行最终设置时为 `unchanged`；仅 `reason:"retry"` 说明输入区已核空，可由用户手动重试。`terminal_not_clean` 或未知原因只引导终端。缺 `controls` 保留原读数，不展示目标值。
  已尝试最终键却未核实、丢回执或传输超时均为 `uncertain`，不宣称没改，页面提示去终端核对。换模型后可用的强度变了，一并放在 `controls` 里。
- **`risky` 模式要带 `confirm: true`**：用户在页面上再确认一次后才传，`controls.set` 和 `session.create` 都一样。
  宿主和服务端看到目标模式标了 `risky` 却没有它，就返回 `needs_confirm`，不切换也不启动。
- **换模型的提示**：只有精确认出是切换到本次所选模型、仅提示重读对话、且换完核实目标值时，才返回 `status:"applied", reason:"rereads_history"`。提示下次回复会重读之前的对话，可能更慢、消耗更多额度，不再二次询问。
  涉及花钱、升级、登录、改全局默认时保留终端原框，返回 `status:"unchanged", reason:"needs_choice"`。页面让用户切到当前会话的终端自行选择；不透传弹窗正文、选项或代点凭据。弹窗消失前后台禁止自动按键和队列投递，选完重新读取实际模型。聊天绑定有效时宿主继续读取普通 `transcript.controls`：顶层 `blocked` 对应 `session.patch.session.state:"waiting"`，解除时恢复实时状态并更新当前模型。`session.close` 停止读取，回到聊天 `session.open` 重新核实。
  认不出的弹窗仅退出并证实原值、空框后可给 `unchanged/retry`，无法核实走 `uncertain`。两个模型专用 reason 不用于强度、模式、未知回执或其他状态。旧服务端可能返回 `needs_confirm`，不据此自动重试。
- **`prompt.answer`** 仅当前窗口已打开的可写会话、当前绑定和 `controls.can.answer` 为真时可操作。原生观察窗口仍可阅读，不能代答（`read_only`）。宿主重读实时卡片并核对编号、正文和选项，后台按键前再核对；变化返回 `prompt_changed`，不盲按。取消与选择、填写及确认互斥。`risky` 须 `confirm:true`，否则 `needs_confirm`；正文截断时即使已确认也不能允许或选择危险项（`needs_full_body`），仍可拒绝或取消。回执不明确为 `uncertain`，不重试。字段描述不代表每种来源现已支持自填、计划或选择题。
- **队列操作** 独立公告。只在明确成功后更新；`queue.remove` 成功才放回输入框。所有操作都复核页面、会话绑定和当前权限；换绑拒绝，不自动补做。
  - 撤回、修改按队列编号核对同一发送编号、内容版本和目标仍可操作，其他条目的增删、变化或位置变动不影响。页面传 `expectedText`（撤回时显示的原文或开始编辑时的原文），只用于附加核对，不授权、不存储、不传给服务端；旧页面省略时仍比对宿主快照。目标已不存在或开始处理返回 `queue_gone`；内容变化返回 `conflict`，不覆盖。
  - 改序和继续发送仍核对整份有序快照；不一致返回 `conflict`，先刷新队列，提示“队列刚变了，请再点一次”。不自动重排或恢复发送。

- 带图新建须 `capabilities.attachments` 和 `source.controls.can.attach` 同时为真。宿主仅在后台单独公告 `transcript.start` 和 `transcript.submit_first` 时启用。图片和文字均不放进启动参数或环境。等同一终端空闲最多 120 秒，重新检查图片后只提交一次（仅 Codex 新建首句带图为 14 秒截止、宿主等回执 16 秒；其余首发仍为 10 秒、等回执 12 秒）；不确定或超时保留标签、文字和图片，提示去终端核实，绝不重发。离开新建页时用原点击编号调 `session.cancelCreate`，未提交则原调用返回 `start_cancelled`。首发凭据不传页面，普通临时会话不能发送。
- 仅 Codex 首句带图明确未排入回车且服务端确认完整图文仍在原编辑器时，`attachment_failed` 才可附 `residue:true` 和 `reason:"first_draft_verified"`。宿主还要复查本次启动的原窗格、终端、来源和唯一临时会话；页面仍在同一新建页、项目和来源，且能切到该运行中临时会话时才移交本次草稿。显示“内容在终端输入框里，还没发送”和“打开终端”，不画已发气泡。仅有残留提示、目标已变或用户切走时保稿，先到“运行中”核对，不抢焦点、不自动重发。启动拒绝与提交图片准入拒绝分开处理，后者显示“后台读不到这张图片，消息没有发送。”
- 首句带图失败或不确定时，`session.create` 的错误可带 `terminalSessionId?: string`。仅在宿主重新核实本次新建的项目、标签、窗格、终端及来源，并找到唯一仍存活的临时会话时提供。只用它显示“打开终端”，没有就不猜；不传原生编号或首发票据，不因跳转再发消息。
- `session.create` 只创建一个新后台标签；客户端不提供启动命令或 cwd。纯文字第一句作为启动参数，不能再次调用 `session.send`。临时编号带 `starting: true` 时保留首句、允许打开终端，等 `session.renamed` 后才读正式记录。若创建期间临时行重新出现，之前的改名映射失效；只接同一项目、来源和仍在运行的正式行。三种来源的新建首句（包括纯文字）已交给终端后，临时读不到记录或只读到空页时保留原消息，最多自动重读 8 秒；仍未拿到时只给“重新读取”，不允许据此再发。明确失败恢复草稿，`start_unknown` 先核对不重发。
- `session.open` 只读，不启动 agent、不改变任何客户端的焦点。它返回最近的 `limit` 条消息（从旧到新），
  并开始推送 `session.patch`；`session.close` 停止推送。同一时间页面只打开一个会话。
- `canSubmit` 是打开记录时复查的能力。Codex 临时行仅有确切空线程证据 `firstPrompt:true` 时返回 `first_message`，提示“第一句请在终端里发，之后就能在这里聊”；没有证明时返回 `record_unmatched`，页面等约 10 秒仍未改名，才说明“无法核实这个会话的记录”，提供重试和打开终端。重试只重新请求读端核实，正式改名后再读取。其他来源临时行仍用 `first_message`，没有 `firstPrompt:true` 时页面同样按未核实处理。临时编号不能发送，终端可另用仅终端绑定，附着前核对当前快照。
- `before` 是继续往前翻的游标，没有就表示到头了。
- 历史会话点开即可打字，状态行和发送键不靠占位文字。核对中按发送只登记一次，允许取消；超过 3 秒说明正在等后台，8 秒未回或读取失败时保稿并给重试。不消费旧回执，换页、修改原稿或重试不继承尚未交给宿主的点击。
- 仅本窗本页已核实关闭的同号 ccN，5 分钟内历史读不到时可返回 `resumeOnly:true`。保留刚关闭的左栏入口，页面只展示本窗缓存；此时 binding 是本次视图的恢复凭据，不是运行中绑定，也没有订阅和读写终端的权利。只有明确发送才恢复，和“重新打开”共用一次成功授权，过期不延长。无窗口的一般历史走相应账号的只读历史助手。
- `session.send` 遇到 `live` 为假的会话时，先在后台恢复再发送，不抢其他客户端的焦点。恢复与投递共用 14 秒截止，独立读端核对正式会话、项目与后台回执中的窗格后才能投递一次。
  页面这段时间显示“正在恢复，好了就发送”；终端页等待绑定时显示“正在打开终端”。恢复失败按错误码提示，未知原因用 `resume_failed`，页面把文字放回该会话输入框；如果已有新草稿，原文留在消息旁供放回。
- `clientId` 用来去重：同一个 `clientId` 再次到达时不要重复发送。记录里读到这条消息后，
  在 `Message.clientId` 里带回来，页面据此把临时显示的那条换掉。
- 未记录点击编号的 CLI 只在同会话已知末条之后，按发送先后、图片数和完整原文匹配本地临时行；不得凭匹配结果声称写入成功。
- `queued` 显示“正在发送”，30 秒还没有对应的正式记录就改成“还没看到它进入对话”并引导去终端，之后记录来了照常合并。
  宿主 90 秒不回话按 `uncertain` 处理。终端里开着别的框时，宿主应直接返回 `blocked` 或 `composer_unrecognized`，不要回 `queued`。
- `written` 只表示写入，不代表 agent 已回复。可能写进了终端但没能确认时返回 `uncertain`，引导去终端核对，不自动重发。

#### 聊天里查看原图和完整工具输出

只读当前聊天里**已经展示过的那一项**。不增加通用文件读取入口，不需要发送或附件权限，不恢复历史会话、不启动容器。以下字段均可选，现有 `Block`、`Call`、`session.read` 和 `session.patch` 的含义不变。

| `app.init.capabilities`（独立 boolean） | 在哪里给引用 | 读取方法 |
|---|---|---|
| `messageImage` | `image` 块增加 `imageRef?: string, originalBytes?: number`；工具结果图片见下 | `message.image` |
| `messageOutput` | `tools.calls[]` 的**每次调用**增加 `outputRef?: string, originalBytes?: number` | `message.output` |

- `session.open`、`session.read` 和 `session.patch` 的 `upsert` 都可以给引用。开关为真且该项有对应引用才显示新入口。工具全文仅在用户点“查看完整输出”后读取，加载、滚动、查找、展开工具摘要均不自动取全文。没有引用时沿用现有图片、占位或“到终端查看”，不影响本地缩略图。
- `originalBytes` 是图片文件字节数（不是 base64 长度）或完整可展示输出的 UTF-8 字节数，不确定就省略。**只在输出本身被截断且已有最终结果时**给 `outputRef`；`truncated` 也可能只是名称或参数过长，不能据此推断有全文。现有输出、改动对比的显示上限不减。
- `tools.calls[]` 每次调用可带 `images?: [{imageRef, originalBytes?}]`，按来源顺序最多 8 张；超出时 `moreImages?: number` 是剩余张数。工具过程或该调用收起时不展示也不取图，展开后同样按可视区规则取缩略图、点击放大。`message.image` 传所属消息和 `tools` 块的编号，`imageRef` 精确绑定这次调用中的这一张，不传调用或图片下标。
- 引用是宿主签发的不透明随机串，不能当 URL 或附件编号。连续调用可能合在同一块里，同名、同参数的两次调用也必须有不同引用，不靠数组下标、名称或文本猜测。

| 方法 | 参数 | 返回 |
|---|---|---|
| `message.image` | `{sessionId, binding, messageId, blockId, imageRef}` | `{url, mime, size}`，`size` 为原图文件字节数 |
| `message.output` | `{sessionId, binding, messageId, blockId, outputRef, cursor?}` | `{text, totalBytes, next?}`，`totalBytes` 为完整可展示文本的 UTF-8 字节数 |

**原图**：只取来源记录中实际内嵌、可核实的原图，或宿主仍能证明归属且内容未变的私有附件。只有路径、外链、文件名或已清理的缓存时不给引用；绝不按消息里的路径打开文件或联网补图。宿主检查实际内容、尺寸和解码预算；首版只支持 PNG、JPEG、WebP，文件 ≤ 20 MiB，解码 ≤ 4000 万像素，拒绝动画和主动内容。成功返回本窗口本页专用、30 秒内**只取一次**的 `app-file://preview/…`，不在 JSON 中返回 base64。取用时再次核验绑定，按真实 MIME 返回并禁止缓存。关闭放大查看器后释放不再需要的图像。

**可视区缩略图**：图片进入聊天可视区并停留约 150 ms 后，页面用 `message.image` 自动取图、显示缩略，点击放大。仅 `originalBytes` 已知且 ≤ 5 MiB 时自动取，同时最多取 2 张；更大或大小未知时显示占位和已知大小，点击才取。自动取图失败保留占位，不弹错误。离可视区较远就释放，页面最多保留 12 张历史图片；释放后再进入可视区，用 `imageRef` 换新地址，不缓存或重用旧地址。取图和解码不能阻塞滚动或实时更新。

**工具输出**：返回与摘要相同的可展示纯文本，从开头读，**替换**摘要而非接在其后。保留换行和空白，沿用既有脱敏与私有附件路径隐藏；不给原始 JSON、隐藏字段、工具参数或另存的 diff，不补造来源已删掉的内容。页面按纯文本显示，不解释 HTML、Markdown 或终端控制序列。
首次省略 `cursor`；有 `next` 才能继续，把它原样作为下一次的 `cursor`，其余参数不变。每次最多 64 KiB，按 UTF-8 字符边界切分；同一游标重试返回同一段，不重复拼接。无 `next` 才表示读完，各段拼接字节数应等于 `totalBytes`。不把摘要重复计入，不把半截当全文。按需逐段加载，收起即停；失败保留已读部分，标明“未读完”。

**授权与失效**

- 只接受受信任的应用主框架。每次读取都核对窗口、页面代次、当前 `sessionId + binding`、消息、块、类型和引用；游标另绑定同一引用与内容版本。拒绝页面指定路径、URL、来源账号、容器、文件偏移、范围或读取长度。命中引用也不扩大 `files.*`、`attachments.*` 或网页预览的权限。
- 宿主只保存有界的定位信息，收到读取请求才回读目标；三来源复核身份、项目、记录版本和目标项，cc101 在已核验容器内只提取该项。正常追加无关记录不使旧引用失效；文件替换、截断、分支切换或不能确认仍是原项时拒绝，不改读相邻项。不得整份载入会话、阻塞实时订阅或推进历史分页游标。
- 同项未变的 `upsert` 保留引用；替换或移除原项、切换绑定、`session.close`、页面重载或关窗时撤销对应引用、游标及未用地址。宿主回包前复核，页面丢弃过期响应。引用、地址、游标和取回的内容不写偏好、磁盘缓存或日志。
- 错窗、伪造或混用引用返回 `denied`，不透露其他会话是否存在；绑定失效用 `binding_stale`，原项变化用 `history_stale`，已删除或引用被回收用 `not_found`。超限用 `too_large`（附 `size`），类型不支持用 `unsupported`，来源不可达用 `unavailable` / `container_unavailable`，超时用 `timeout`。自动取缩略图失败保持静默；主动查看失败时仅在查看处提示重试、重新打开会话或到终端查看，不清空聊天、不自动重发消息。

#### 消息操作〔3〕

| 方法 | 参数 | 返回 | 需要 |
|---|---|---|---|
| `message.edit` | `{sessionId, binding, messageId, point, clientId, text, attachments: string[], confirm: true}` | `{status: "written" \| "uncertain", session?}` | `can.edit` |
| `message.regenerate` | `{sessionId, binding, messageId, point, clientId, confirm: true}` | `{status: "written" \| "uncertain", session?}` | `can.regenerate` |
| `message.fork` | `{sessionId, binding, messageId, point}` | `{session, starting?: boolean}` | `can.fork` |

- **入口由 `point` 决定**：消息带 `point` 且对应的 `can` 为真，页面才显示。`edit` 用在用户消息上，`regenerate` 用在回复上，`fork` 两种都行。
  所以来源只支持其中几条时，只给那几条 `point`。`point` 不透明，页面原样传回。
- **必须是来源真的回到那个位置**。做不到就不要公布，尤其不能用“把文字再发一遍”代替：那样旧的内容还在上下文里。
- `edit`：回到这条消息之前，再发新的文字；原消息和它之后的内容不再属于这次对话。
  `regenerate`：回到这条回复所答的那条用户消息，用原文重新回答。两者都**不回退文件改动**，页面会写明；来源只能连文件一起回退时不要公布。
- 只在 agent 空闲时执行，否则返回 `agent_working`。成功后发 `session.reset` 让页面重读；来源因此换了新会话时在 `session` 里给出，页面切过去。
  已经回退、但不确定新消息有没有写入时返回 `uncertain`，不自动重发。
- `fork`：到这条消息为止（含这条）复制成一个新会话，原会话不变，不抢焦点。返回的会话规则同 `session.create`，可以是临时编号。
- “复制”由页面完成，用 `clipboard.write`。

### 附件（`capabilities.attachments`）

| 方法 | 参数 | 返回 |
|---|---|---|
| `attachments.pick` | — | `{files: Attachment[]}`，打开系统选择框，可多选；取消时返回空数组 |
| `attachments.add` | `{name, mime, data}` | `Attachment`，`data` 是 base64，用于粘贴和拖入 |
| `attachments.discard` 〔2〕 | `{ids: string[]}` | `{}`，用户在发送前删掉的；宿主清理暂存 |

```ts
Attachment { id, name, url?, size?〔2〕 }   // url 只给图片，指向 app-file://
```

- `app-file:` 地址只能取一次。页面取到后自己留着，切走再回来、发出后的消息里都从内存显示；取不到时显示文件名。
- 草稿会保留附件，所以暂存至少留到应用退出；`session.send`、`session.create` 收到已清理的编号时返回 `attachment_expired`，消息不发。
- 拖进来的文件夹页面不上传，提示用 `@` 引用。
- **上限**：宿主在 `capabilities.attachmentLimits` 公布，`types` 是 MIME，后三项是一条消息最多几个、单个和合计的字节数，缺哪项就不查哪项。
  例如 `{types: ["image/png", "image/jpeg", "image/webp"], maxFiles: 8, maxBytes: 20971520, maxTotalBytes: 83886080}`。
  页面添加和发送前各查一次，说清哪一个没加、为什么，不自己写死数字；整个对象都没给时只按单个 20 MB 拦。宿主仍要自己检查，超出返回 `too_large`。
  `attachments.pick` 的选择框按 `types` 限定，每个文件都要给 `size`，页面才能算合计；超出的由页面 `attachments.discard`。
- **正式记录**：带附件的消息读回来是一条用户消息，`blocks` 为若干 `image` 加至多一个 `plain`，`plain` 是用户写的原文。
  没有 `clientId` 时，页面按发送先后、图片数和原文认出它就是刚发的那条，一条只认一条，并沿用本地缩略图。所以图片数和原文都不能变。
- `image` 块的 `name` 不要给真实路径或暂存用的随机名；能给图就给 `url`，不能就不给，页面显示“图片”。
- 来源只能收路径时（如 Pi），路径各占一行，放在原文前面或后面；要加说明就固定成一行，并在 `Source.attachmentNote` 公布同样的文字。
  最好在宿主读回时就去掉。没去掉的，页面只认牧云自己暂存目录和 cc101 图片桥里的路径，换成图片；别的路径是用户写的，原样显示。

### 补全〔2〕

| 方法 | 参数 | 返回 |
|---|---|---|
| `complete.files` | `{projectId, sessionId?, source?, query, limit}` | `{items: [{path, name, kind: "file" \| "dir", insert}], truncated?}` |
| `complete.slash` | `{sessionId}` 或 `{projectId, source}` | `{items: [{id, name, insert, note?, args?, kind: "command" \| "skill", terminal?: boolean, confirm?: string, opens?: "model" \| "effort" \| "mode" \| "new"}]}` |

- `path` 是相对项目文件夹的路径，用来显示；`insert` 是写进输入框的完整文字，例如 `@docs/a.md`。引号、转义这类 agent 之间的差异都在这里处理好。文件夹的 `insert` 以 `/` 结尾，页面会接着列它里面的内容。
- `query` 为空时，文件给最近改过的或根目录里的；忽略规则和 `files.search` 一致。页面每次输入都会问，后一次会作废前一次的结果。
- 命令列表页面自己过滤，每次打开弹层读一次。`name` 是显示名，如 `/compact`；`args` 是参数提示，如 `[说明]`。
- `terminal: true` 表示只能在终端里用（会打开选择菜单，或还没核实过）。页面照样列出来，选中后只提示去终端，不发送。
- `opens` 是跳转，不写入草稿、也不能作为 `command` 提交。已知值优先于兼容旧页面的 `terminal: true`：`model`、`effort`、`mode` 打开相应选择器；清空或新会话命令的 `new` 只打开当前项目的新会话页，不创建会话、不发送、不清空原会话。未知值或无法打开时按仅终端处理。
- `confirm` 是可代发命令的确认说明（如压缩上下文），选中只填入，用户发送前先确认；它不是授权凭据。提交时仍要重新核对当前命令清单、编号和文字。
- Codex 技能在菜单显示 `/skill:name`，实际 `insert` 为 `$name`，不列旧提示词目录。正式绑定后才能提交命令；单行、无附件、不清空草稿、不插话。排队时保留命令编号，出队前再验，失效按 `option_gone` 暂停。
- 需要 `controls.can.slash`；文件补全需要 `capabilities.completeFiles`。

### 文件

| 方法 | 参数 | 返回 |
|---|---|---|
| `files.resolve` | `{projectId, base?, paths: string[]}` | `{entries: (Entry \| null)[]}`，与 `paths` 一一对应 |
| `files.read` | `{path}` | `FileData` |
| `files.list` | `{path, projectId?〔4〕}` | `{entries: Entry[], truncated?: boolean}`，只列一层，文件夹在前，最多 2000 项。范围见下 |
| `files.search` | `{path, projectId?〔4〕, query, limit}` | `{entries: Entry[], truncated?: boolean}`，在 `path` 这个文件夹里按文件名匹配，跳过 `.git` 和被忽略的目录 |
| `files.watch` | `{paths: string[]}` | `{}`。每次传完整列表，替换之前的；只含当前项目打开着的文件，空数组表示都不看 |
| `files.reveal` | `{path}` | `{}`，在访达中显示 |
| `files.openExternal` | `{path}` | `{}`，用默认应用打开 |

```ts
Entry    { path, name, kind: "file" | "dir", size?, url? }   // path 是规范化后的绝对路径
FileData { path, name, format: "text" | "image" | "pdf" | "other",
           size, mtime, rev,            // rev 变了就说明内容变了
           text?,                       // format 为 text 时
           url?, }                      // format 为 image / pdf 时，指向 app-file://
```

- 〔4〕`files.list`、`files.search` 的范围是一个项目的 `browseRoot`（没有就是 `path`）。页面知道项目时一定带 `projectId`，
  宿主只按这个项目拦，不能因为 `path` 落在另一个打开着的项目里就放行；没有这个项目返回 `not_found`。
  没带 `projectId`（旧页面）时，`path` 必须落在某个已知项目的范围里。越界返回 `denied`，`path` 先规范化、解开软链接再比较。
- `files.resolve` 只确认是否存在，不读内容。相对路径先按 `base`（打开着的文件所在的文件夹），
  再按项目文件夹去找；支持 `~/`。`a.rs:12` 这类带行号的写法，页面会同时问完整名字和去掉行号的路径，宿主按字面查即可。页面会把看起来像路径的文字都拿来问，一次最多 100 个，要快。
- `Entry.url` 只在两个条件都满足时给：它是图片，并且在项目文件夹或 `base` 里面。
  它会被 Markdown 自动显示，所以其他位置的图片不给 `url`，页面会显示成要点击才打开的链接。
- `files.read` 只在用户点击、自动更新已打开的文件，以及预览 HTML 时读取同目录下的样式文件时调用。本机有权限的文件都可以读，不再询问。
- 文字上限建议 2 MB，超过返回 `too_large`。编码无法识别或含空字节的按 `other` 返回，不给 `text`。
- `text` 类型不必细分，Markdown、CSV、HTML 等由页面按扩展名处理。

### 终端

终端由宿主画在页面之上的原生视图里，页面只告诉它位置。

| 方法 | 参数 | 返回 |
|---|---|---|
| `terminal.attach` | `{sessionId, rect}` | `{mode: "native"}`，或 `{mode: "text", lines}`（没有原生视图时的降级） |
| `terminal.update` | `{rect?, visible?, deferResize?}` | `{}`；左右分隔条拖动时可临时只移动和裁剪原生视图，结束必须再发最终 rect 并取消 deferResize，按最终格数重排。 |
| `terminal.detach` | — | `{}` |

- `rect` 是 `{x, y, width, height}`，单位是 CSS 像素，原点在页面左上角。
- 菜单等浮层会盖住终端时，页面发 `visible: false`，关掉后再发 `true`。
- `lines` 是 `[{text, tone?}]`，`tone` 为 `dim`、`user`、`add`、`del`、`ok`、`warn`、`accent`、`strong`、`rule`（分隔线）。
- 附着成功后由宿主把键盘焦点交给终端；`visible: false` 或 `detach` 后交回页面。
- 会话没有在运行时返回 `unsupported`，页面提示先发一条消息恢复。

### 网页预览〔3〕

只看本机正在运行的网页。和终端一样，由宿主画在页面之上的**另一个**原生网页视图里，页面只告诉它位置和地址。

| 方法 | 参数 | 返回 |
|---|---|---|
| `web.open` | `{url, rect}` | `{}`。已经开着就换地址；地址不合规返回 `url_not_allowed` |
| `web.update` | `{rect?, visible?}` | `{}`，含义同 `terminal.update` |
| `web.go` | `{action: "back" \| "forward" \| "reload" \| "stop"}` | `{}` |
| `web.close` | — | `{}`，销毁视图 |

- **地址**：只允许 `http:`、`https:`，主机名恰好是 `localhost`、`127.0.0.1` 或 `[::1]`，端口任意，不允许带用户名密码。
  按解析后的主机名比较，不做字符串前缀匹配（`localhost.example.com`、`http://localhost@example.com` 都要拒绝）。
  主框架和子框架的每次导航、每次重定向都要重新检查；被拦的导航用 `web.state` 的 `error: "blocked"` 报告，留在原来的页面。
- **隔离**：单独的 `WKWebView` 配置，不注册 `host` 通道，不注入脚本，不注册 `app-ui`、`app-file` 协议，用不落盘的数据仓库。
  下载、新窗口、摄像头、麦克风、定位、文件选择一律拒绝；网页弹出的对话框不能盖住牧云。证书有问题就算连不上，不放行。
- “用浏览器打开”仍走 `app.openUrl`。每个窗口最多一个网页视图；关窗口、重新加载页面时宿主要销毁它。

### 通知〔3〕

| 方法 | 参数 | 返回 |
|---|---|---|
| `notify.get` | — | `Notify` |
| `notify.set` | `{done?, waiting?, title?, badge?}` | `Notify`。第一次打开 `done` 或 `waiting` 时由宿主向系统请求许可 |
| `notify.openSettings` | — | `{}`，打开系统设置里的通知页 |

```ts
Notify { permission: "granted" | "denied" | "undecided",
         done: boolean, waiting: boolean,     // 完成、等确认时通知
         title: boolean,                      // 通知里带会话标题，默认 false
         badge: boolean }                     // Dock 角标
```

- 由宿主保存和发出，页面不参与，这样窗口隐藏时也有效。四项默认都是 `false`，用户打开后才请求许可。
- 默认文字只有项目名、agent 名和“已完成”或“等你确认”。**任何时候都不带消息正文、命令和文件内容**；`title` 为真时才加会话标题。
- **正在看的会话不通知**：某个牧云窗口在最前面，而且它用 `session.open` 或 `terminal.attach` 打开的正是这个会话。
- 同一轮只通知一次；状态在完成和运行之间来回跳时不要连着发。点通知后激活应用，发 `app.command` 的 `open-session`。
- 角标的数字是未读和等确认的会话数，同一个会话只算一次，为 0 时清掉。

### 窗口〔3〕

| 方法 | 参数 | 返回 |
|---|---|---|
| `session.window` | `{sessionId}` | `{}`，在单独窗口里打开；已经开着就把那个窗口提到前面 |
| `window.pin` | `{on: boolean}` | `{pinned: boolean}`，让**这个**窗口保持在最前面 |

- 单独窗口加载同一个 `index.html`，`app.init` 的 `window` 里给 `kind: "session"` 和 `sessionId`。页面不显示左栏，只看这个会话。
- 每个窗口是一个独立的页面：`session.open`、`files.watch`、`changes.watch`、`terminal.*`、`web.*` 和 `seq` 都按窗口分开记，
  一个窗口关闭会话不能停掉另一个窗口的推送。“同一时间只打开一个会话”是对一个窗口说的。
- 同一个会话的终端已经在别的窗口里显示时，`terminal.attach` 返回 `conflict`。
- 一个窗口调用 `prefs.set` 后，宿主向**其他**窗口发 `prefs.changed`。

## 5. 事件

| 事件 | 数据 | 说明 |
|---|---|---|
| `tree.changed` | `{tags, projects, palette?〔2〕}` | 整份替换 |
| `agents.changed` | `{agents: Session[]}` | 整份替换；状态、标题变化都走这里 |
| `history.changed` | `{projectId}` | 页面会重读这个项目已展开的部分 |
| `session.patch` | `{sessionId, binding, seq, ops, session?, activity?, suggestion?, controls?〔2〕, queue?〔2〕, prompt?〔2〕, tasks?〔3〕}` | 见下 |
| `session.renamed` | `{from, session: Session}` | 临时编号换成正式编号，`from` 是旧编号。页面把草稿、展开状态和阅读位置带过去，再用新编号 `session.open`。先发它，再发带新编号的 `agents.changed` |
| `session.reset` | `{sessionId}` | 记录换了文件或无法续接，页面整段重读 |
| `file.changed` | `{path, rev?, state: "changed" \| "deleted"}` | 只针对 `files.watch` 的路径 |
| `terminal.lines` | `{sessionId, lines}` | 仅 `mode: "text"` 时，整份替换 |
| `window.state` | `{fullscreen, pinned?〔3〕}` | |
| `prefs.changed` 〔3〕 | `{patch}` | 别的窗口改了偏好，合并即可 |
| `draft.changed` | `{sessionId, text, unsure?}` 或 `{projectId, text}` | 页面写入后仅通知其他窗口；宿主结束会话时通知所有窗口。空串表示删除，不覆盖正在编辑的内容 |
| `source.controls` | `{projectId, source, controls}` | 后台重新核实的新会话选项发生变化，只更新对应项目与来源，保留仍有效的选择 |
| `app.closing` | `{}` | 正常关闭窗口或退出前通知相关页面补写，宿主最多等 500 ms |
| `changes.changed` 〔3〕 | `{projectId}` | 只针对 `changes.watch` 的项目，每秒最多一次；页面会重读列表 |
| `web.state` 〔3〕 | `{url, title?, loading, canBack, canForward, error?: "refused" \| "timeout" \| "certificate" \| "blocked" \| "failed", blocked?: string}` | 整份替换。`error` 是最近一次导航的结果，`blocked` 是被拦的地址，可以不给；地址里带用户名密码时不要给 |
| `clone.state` 〔4〕 | `CloneState {jobId, name, state: "running" \| "done" \| "failed" \| "cancelled", phase?, percent?, projectId?, code?}` | `phase` 是一行说明，如“正在接收对象”，不要带地址；`percent` 是 git 自己报的，没有就不给。完成时已经加进左栏并给 `projectId`。每秒最多约 5 次 |
| `app.command` | `{command, id?, session?}` | 菜单栏和快捷键：`new`、`search`、`settings`、`toggle-sidebar`、`toggle-panel`、`open-file`（在当前项目里找文件）、`open-session`（带完整的 `session`，它可能还没出现在侧栏里）；`new` 可带 `id` 表示项目。〔2〕`palette`、`shortcuts`、`find`、`back`、`forward`、`previous-session`、`next-session`、`rename-session`、`stop`、`attach`。〔3〕`changes`、`web-preview`、`session-window`、`pin-window`。〔4〕`add-folder`、`new-project`、`clone-project`、`new-tag` |

`session.patch` 的 `seq` 比上一次大 1；不连续时页面自动重读，所以宁可跳号也不要乱序。
`activity`、`suggestion`、`prompt` 传 `null` 表示清空，不传表示不变。`controls`、`queue`、`tasks` 整份替换，不传表示不变，`queue: []` 表示清空。

`suggestion` 是预测的下一句。页面只在 agent 没有运行、输入框为空时用浅色字显示，用户按 Tab 才填入，
不会自动发送。发出消息后页面自己清掉旧的；新一轮开始时宿主也应传 `null`。

`ops` 依次执行：

```ts
{op: "upsert", message: Message, before?: messageId}  // 有同 id 就整条替换，否则加到末尾或 before 之前
{op: "text", messageId, blockId, append: string}      // 正文末尾追加，用于边写边显示
{op: "remove", messageId}
```

第一版按段刷新，只用 `upsert` 就够；`text` 供第二版逐字显示，页面已支持。

## 6. 快捷键〔2〕

菜单栏里的同名命令请用同样的键，由宿主发 `app.command`；页面也会自己处理，两边都到时以菜单栏为准，不要重复触发。

| 键 | 命令 | 键 | 命令 |
|---|---|---|---|
| ⌘N | `new` | ⌘F | `find` |
| ⌘K | `search` | ⌘[ / ⌘] | `back` / `forward` |
| ⇧⌘P | `palette` | ⌥⌘↑ / ⌥⌘↓ | `previous-session` / `next-session` |
| ⌘P | `open-file` | ⌘/ | `shortcuts` |
| ⌘B | `toggle-sidebar` | ⌘. | `stop` |
| ⌘, | `settings` | ⌘U | `attach` |
| ⇧⌘G 〔3〕 | `changes` | ⇧⌘L 〔3〕 | `web-preview` |
| ⇧⌘O 〔3〕 | `session-window` | — | `pin-window` |
| ⌘O 〔4〕 | `add-folder` | — | `new-project`、`clone-project`、`new-tag` |

聊天内查找由页面完成：先找已读到的消息，再用 `session.read` 往前翻，不需要新方法。

## 7. 安全约定

- 会话内容和文件内容都不可信。页面负责清洗 Markdown，HTML 预览放在不允许脚本的隔离框里。
- 宿主也要自己检查：校验参数类型和长度，`openUrl` 复查协议，`openExternal` 只接受已存在的文件，
  应用、脚本等可执行类型不直接打开，改为在访达中显示。
- 页面有内容安全策略，不能联网。不要为了方便放宽 `index.html` 里的策略。
- 日志里不要写会话正文、文件内容和完整路径。
- 〔2〕关闭项目、删除 worktree、结束会话、清空终端草稿、切到 `risky` 模式都会先在页面上确认；宿主要独立检查 `confirm`（含切到 `risky` 模式）和 `clearDraft`，不能只靠页面。
- 〔2〕确认框的标题、理由、命令全文都来自会话，页面一律按纯文字显示。
- 〔3〕还原改动、编辑重发、重新生成都会先在页面上说明并确认，宿主同样要独立检查 `confirm`。
- 〔3〕网页预览里的网页不可信：它和牧云的页面、接口、数据完全隔开，见“网页预览”。改动里的文件名和差异内容也不可信，页面一律按纯文字显示。
- 〔4〕删除有项目的分组、一次移走几个项目、移走有会话在运行的项目，都会先在页面上写明数量和正在运行的会话并确认；只移走一个没有会话在运行的项目时不弹窗，给“撤销”。`confirm: true` 都会带上，宿主要独立检查。
- 〔4〕`project.add`、`project.create`、`clone.start` 收到的路径都要在宿主重新规范化和核对，不能因为来自 `folder.pick` 就相信。
  克隆地址里的用户名、密码和查询参数不写进日志，也不放进错误信息。
