# 牧云 Muyun

macOS 桌面窗口，把跑在终端里的编程 agent 显示成会话。基于 herdr（Apache-2.0）修改，不是官方版本。

## 目录

| 位置 | 内容 |
|---|---|
| `crates/herdr-desktop/src/` | 桌面程序：窗口、终端绘制、与页面和后台的通信 |
| `crates/herdr-desktop/ui/` | 界面，原生 HTML、CSS 和 ES 模块，没有构建步骤。先读它的 `README.md`，接口见 `bridge.md` |
| `crates/herdr-desktop/packaging/` | 打包、图标、隔离测试窗口、README 配图脚本 |
| `src/history/` | 读取各个 agent 的会话记录 |
| `src/agent_control/` | 发送、确认、换模型等操作 |
| `src/` 其余部分 | 来自 herdr 的后台、终端界面和 agent 识别 |
| `vendor/` | 第三方源码。改动要记进同目录的 `*.patches.md` |

## 约定

- 状态与运行时分开：`AppState` 是纯数据，不依赖终端就能测试。
- 绘制不改状态：`compute_view()` 负责计算，`render()` 只画。
- 系统相关的代码放在 `src/platform/<系统>.rs`，桌面程序的放在 `crates/herdr-desktop/src/platform/`。
- 页面只通过 `ui/js/bridge/` 与宿主通信，不直接读文件、不访问网络。
- 已公布的通信编码不能改。新增字段要可选，新行为用新的方法名或能力名。
- 正式代码里不用 `unwrap()`，日志用 `tracing`。
- 新增依赖要有理由。

## 安全底线

- 会话内容、文件内容和文件名都不可信，显示前必须清洗或按纯文字处理。
- 不改、不删 agent 自己的会话记录。破坏性操作要先确认。
- 替用户确认之前必须重新核对内容。有任何变化就不按，结果不明时不重试。
- 会话正文、密钥和带密码的地址不写进日志、偏好和错误提示。

## 检查

命令见 `CONTRIBUTING.md`。测试只用编出来的数据和隔离的后台，不连接用户正在用的后台，也不读真实会话。

从 herdr 会话里运行调试版时，先清掉继承来的地址：

```bash
env -u HERDR_SOCKET_PATH -u HERDR_CLIENT_SOCKET_PATH cargo run -- <命令>
```
