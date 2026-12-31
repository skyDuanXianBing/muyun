# 牧云窗口测试驱动（仅示例，不进入应用包）

在 app-host 工作树运行。使用已授权的隔离测试后台、测试 HOME 和测试工程；不要连接正式服务或传入真实隐私数据。程序不调用 `herdr status`（它会连接服务），先按同一规则检查 API socket。拒绝相对路径、非本人 socket、账户及 HOME 下的 `.config/herdr`、当前默认 socket（含 XDG 配置和 socket override）、解析到这些位置的别名。不要附加 `--session`。只允许可信的本机调用方和 JS 表达式，子进程的 stdin/stdout 为唯一控制通道，没有控制监听端口。

```sh
# TEST_SOCKET 指向已运行的隔离 API socket，不是 herdr-client.sock。
# HOME 影响历史、登录 PATH 及偏好。使用自己的测试 HOME；不继承主服务覆盖。
env -u HERDR_SOCKET_PATH -u HERDR_CLIENT_SOCKET_PATH -u XDG_CONFIG_HOME \
  HOME="$TEST_HOME" MUYUN_PROBE_SOCKET="$TEST_SOCKET" \
  "$PWD/target/probe4/Contents/MacOS/window_probe"
```

每行一个 JSON，标准输出按顺序各回一行。`js` 为表达式（多语句用 IIFE），支持 Promise，结果直接为 JSON，undefined 转 null；失败返回 `{"error":"..."}`。不要输出完整页面正文。示例中首行只检查就绪，不会自行点击；确认目标唯一、确为自己的合成会话后才执行点击和发送。用真实测试的唯一 data-id 替换 `SESSION_ID`，更改首句前确认目的会话与调用授权。

```jsonl
{"js":"(async()=>{for(let i=0;i<100;i++){if(document.querySelector('.agent'))return true;await new Promise(r=>setTimeout(r,100))}return false})()"}
{"js":"document.querySelector('.agent[data-id=\"SESSION_ID\"]').click()"}
{"js":"!!document.querySelector('#input:enabled') && document.querySelector('.agent[aria-current]')?.dataset.id==='SESSION_ID'"}
{"js":"(()=>{if(document.querySelector('.agent[aria-current]')?.dataset.id!=='SESSION_ID')return false;const x=document.querySelector('#input:enabled');if(!x||x.value)return false;x.value='测试消息';x.dispatchEvent(new Event('input',{bubbles:true}));const b=document.querySelector('#send:enabled:not([hidden])');if(!b)return false;b.click();return true})()"}
{"js":"(()=>{const m=[...document.querySelectorAll('#rows .msg.user')].at(-1);return {sending:!!m?.classList.contains('sending'),uncertain:!!m?.querySelector('.sent-err [data-id=term]'),failure:!!document.querySelector('#dockNote [role=alert]'),draft:!!document.querySelector('#input')?.value}})()"}
{"shot":"/private/tmp/unique-test-window.png"}
{"quit":true}
```

第三行没返回 true 时只轮询该行。发送只调用一次，返回 true 仅代表点击成功，不代表 agent 已收到；轮询状态并在终端核对不确定回执。截图只能写绝对路径的新 `.png`，只截该窗口，不激活其他应用。probe4 只对测试窗口启用可见性覆盖，等页面绘制两帧再检查窗口内容区。隐藏、空白、已存在或不可写的图片返回 `{"ok":false,"error":"..."}`，不写白图。退出或 EOF 关测试窗口，不关后台。

### 遮挡和最小化（仅合成服务）
在工作树内构建 `window_probe` 后用 `swiftc crates/herdr-desktop/packaging/probe/cover.swift -o target/release/cover` 构建不激活的测试遮挡窗。运行 `python3 -B crates/herdr-desktop/packaging/probe/visibility.py target/release4/Muyun.app target/release <证据目录> mini cover`。必须在已解锁的桌面运行这两项：用系统真实可见性，断言 AppKit 确实最小化、WebKit 确实隐藏、恢复有内容、按钮不再忙，以及前台程序收到正文和回车的次数。只捕获测试窗口本身。使用已存在的空闲桌面，不要更改锁屏、睡眠设置。
锁屏时改为 `locked-mini out-written out`。第一项尝试真实最小化，若系统不允许则输出未验证，只检查隐藏时回执。后两项仅给测试窗口可见性覆盖，再以 orderOut/显示使 WK 实际经历 visible → hidden → visible，分别验证写入成功和未确认。模拟可见不替代真实用户解锁/最小化。旧 bounds/send 若在锁屏运行，可显式传 `DESKTOP_PROBE_VISIBLE=1`，只在示例进程使用；若全屏前后尺寸没有变化，不计作全屏验收。

重新暂存：`cargo build --locked --release -p herdr-desktop --example window_probe` 后，在一个新目录 `Contents/MacOS/` 放 `target/release/examples/window_probe` 和同一包的 `Contents/MacOS/herdr`，将该包 `Contents/Resources/` 复制为同级 `Contents/Resources/`。不修改已签名的正式包。自测：`python3 -B crates/herdr-desktop/packaging/probe/control.py target/release3/Muyun.app target/release target/probe4/Contents/MacOS/window_probe`。
