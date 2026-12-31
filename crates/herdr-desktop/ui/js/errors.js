// 错误码 → 用户看得懂的话。错误码清单见 bridge.md。
const COMMON = {
  unavailable: '后台服务没有响应，稍后再试。',
  timeout: '等待太久，没有拿到结果。',
  internal: '出了点问题，请重试。',
};
const BY_AREA = {
  session: { too_large: '单条记录或消息过大，无法显示。可以先切到终端查看。', container_unavailable: '暂时读不到这个 cc101 会话的记录，请再试一次。', docker_unavailable: 'Docker 没有启动，启动以后才能看这个 cc101 会话。', binding_stale: '这条记录刚刚变过，请再试一次。', not_found: '记录文件不在了，可能已被清理。', unavailable: '记录文件暂时打不开。会话不受影响，也可以先在终端里继续。' },
  send: {
    blocked: '它在等你确认，先处理确认', busy: '现在还不能发送',
    history_ambiguous: '有多条记录或多个窗格对应这个会话，请先到终端核对。',
    history_stale: '会话记录或项目目录已变化，请刷新后重新选择。',
    original_folder_missing: '原来的文件夹不在了，消息没有发出。把文件夹放回原处再试，或到别的项目新建会话。',
    history_unavailable: '暂时读不到会话记录，请检查后台服务和记录来源。',
    workspace_not_found: '原来的项目已经关闭，请先重新打开项目。',
    history_launch_failed: '没能启动原来的 agent，请检查它是否可用。',
    cc101_launcher_unavailable: '找不到 cc101 启动程序，请检查终端配置。',
    unsupported_shell: '当前登录 shell 不支持恢复，请到终端操作。',
    first_message_requires_terminal: '第一句请在终端里发，之后就能在这里聊',
    resume_duplicate: '已经请求过恢复，请先到终端核对，消息没有重发。',
    resume_timeout: '还没确认会话是否恢复，请先到终端看一下。消息没有发出。',
    resume_failed: '会话没能恢复，消息没有发出', binding_stale: '没有发出去：这个窗格已经换成别的会话。',
    unavailable: '没有发出去：后台服务没有响应。', unsupported: '暂不能发送这条消息，请切到终端操作',
    denied: '请发送不超过 64 KiB 的普通文字。', attachment_expired: '附件放得太久，已经清理。请重新添加后再发。',
    unsupported_type: '这个 agent 不能接收这种附件，消息没有发出。', needs_confirm: '没有得到确认，消息没有发出。',
    still_exiting: '上一个还在退出，消息没有发出，请稍后再试。',
    option_gone: '这条命令有变动，没有发出。请删掉它，重新输入 / 选一次。',
    too_large: '附件太多或太大，消息没有发出。去掉几个再发。',
    attachment_failed: '图片没能放进终端，消息没有发出。',
  },
  attachment: {
    too_large: '太大了，没有添加。', unsupported: '现在还不能发送附件，可以把文件路径写在消息里。',
    unsupported_type: '不能接收这种文件，没有添加。', is_dir: '文件夹不能当附件，可以输入 @ 引用它。',
  },
  controls: {
    agent_working: '它正在运行，等这一轮结束再改。', terminal_draft: '终端里还有没发的内容，先处理它再改。',
    composer_unrecognized: '终端里开着别的界面，关掉以后再改。', blocked: '它在等你确认，先处理确认再改。',
    screen_changing: '终端画面还在变，请再试一次。', status_unknown: '看不出它现在的状态，没有改动。请再试一次。',
    option_gone: '这个选项已经没有了，请重新选。', needs_confirm: '没有得到确认，所以没有切换。',
    // 下面两个是 reason，比错误码具体
    needs_credits: '这个模型要另外购买额度，没有切换。', unexpected_dialog: '终端里弹出了一个没见过的确认框，已经退回，没有切换。',
    binding_stale: '这个窗格已经换成别的会话，没有改动。', unsupported: '这个会话不支持调整。', timeout: '等待太久，不确定有没有完成，请到终端看一下。',
  },
  queue: {
    queue_gone: '这条已经开始处理，不能再改了。', binding_stale: '这个窗格已经换成别的会话。', conflict: '队列刚变了，请再点一次',
    too_large: '太长了，请缩短后再保存。', unsupported: '这个会话不支持这样改。', timeout: '等待太久，不确定有没有改成，请看一下列表。',
    blocked: '它还在等你确认，先处理确认再继续。', terminal_draft: '终端里还有没发的内容，先处理它再继续。',
    composer_unrecognized: '终端里还开着别的界面，关掉以后再继续。', status_unknown: '还是看不出它现在的状态，请到终端看一下。', agent_working: '它正在运行，这一轮结束后会接着发。',
  },
  prompt: {
    prompt_changed: '确认框已经变了，刚才没有选上。请看最新的内容。', binding_stale: '这个窗格已经换成别的会话，刚才没有选上。',
    option_gone: '这个选项已经没有了，请看最新的内容。', unsupported: '这一步要到终端里处理。',
    needs_full_body: '内容没有显示全，不能在这里允许。请到终端看全文再决定。', needs_confirm: '没有得到确认，什么都没有选。',
  },
  side: {
    not_found: '它已经不在了，列表会自动更新。', denied: '系统不允许这个操作。', unsupported: '现在还不支持这个操作。',
    needs_confirm: '没有得到确认，什么都没有改。', name_invalid: '这个名字用不了，请换一个。', conflict: '已经有同名的，或别处刚改过，请再试一次。',
    timeout: '等待太久，不确定有没有完成，请看一下列表。',
    tags_full: '13 个分组都用上了，请先删除一个，或改用已有的分组。', offline: '它所在的磁盘没有挂上，接上后再试。', undo_gone: '已经不能撤销了，可以从“最近移走的”里重新添加。',
  },
  reopen: {
    history_identity_pending: '还不能确认其他终端是否在用这条记录。为避免重复打开，请稍后再试。',
    history_ambiguous: '有多个终端在用这条记录。请先检查“运行中”的会话。',
    history_unavailable: '暂时无法读取原来的会话记录，没有打开。请稍后再试。',
    history_stale: '原来的会话记录已变化，未能核实。请检查记录后再试。',
    binding_stale: '重新打开的凭据已失效。请从左栏历史里打开。',
    history_launch_failed: '没有启动原来的终端。请检查终端设置后再试。',
    resume_failed: '后台未能启动原来的会话，请稍后再试。',
    unsupported_shell: '当前终端不支持恢复会话。请检查终端设置后再试。',
    cc101_launcher_unavailable: '找不到 cc101 启动程序，请检查安装后再试。',
    busy: '这个会话还有操作没完成，请稍后再试。', conflict: '正在处理这个会话，请稍后再试。',
    blocked: '原来的会话在等确认，请先看终端。', unsupported: '当前工具不支持恢复这条记录。',
    still_exiting: '上一个还在退出，请稍后再试。', unavailable: '后台服务没有响应，没有打开。请稍后再试。',
    timeout: '还没确认有没有打开，请先看“运行中”里有没有它，不要重复操作。', internal: '没有收到有效的重开结果，请先检查“运行中”的会话。',
    original_folder_missing: '原来的文件夹不在了，没有打开。把文件夹放回原处再试。', workspace_not_found: '原来的项目已经关闭，请先重新打开项目。',
  },
  end: {
    not_found: '它已经不在了，列表会自动更新。', unsupported: '这个会话不能在这里结束，请到终端里退出。', denied: '系统不允许这个操作，没有结束。',
    needs_confirm: '没有得到确认，没有结束。', binding_stale: '这个窗格已经换成别的会话，没有结束。', unavailable: '后台服务没有响应，没有结束。稍后再试。',
    too_large: '排队的文字太长，放不回输入框，没有结束。请先处理排队的消息。', history_launch_failed: '没能先开好备用的终端标签，没有结束。请稍后再试。',
    timeout: '可能已经结束，排队的文字留在草稿里。请先看左栏里它还在不在，不要重复操作。',
  },
  project: {
    target_exists: '这个位置已经有同名的文件夹，而且不是空的。请换个名字或位置。', name_invalid: '这个名字不能用作文件夹名，请换一个。',
    denied: '没有权限在这里新建，请换个位置。', offline: '这个位置所在的磁盘没有挂上。', not_found: '这个位置不存在了，请重新选择。',
    url_invalid: '这不是能克隆的 Git 地址。', url_has_password: '地址里带了密码或令牌，请去掉。牧云会用你电脑上已有的 Git 登录。',
    auth_required: '远程要求登录。请先在终端里登录 Git，再试一次。', network: '连不上远程，请检查网络后再试。', git_missing: '这台电脑上没有可用的 Git。',
    conflict: '这个文件夹已经是另一个项目。', timeout: '等待太久，不确定有没有完成，请看一下左栏。', unsupported: '现在还不支持这个操作。',
  },
  changes: {
    not_repo: '这个项目没有用 Git。', changes_stale: '文件刚刚又变了，请再看一遍。', git_locked: '仓库正被另一个 Git 操作占用，稍后再试。',
    too_large: '这个文件的改动太多，不在这里显示。', not_found: '可能已经提交、还原或删除了。', denied: '没有权限改这个文件。',
    needs_confirm: '没有得到确认，什么都没有改。', unsupported: '这个文件不能这样处理。', timeout: '等待太久，不确定有没有完成，请看一下列表。',
  },
  message: {
    agent_working: '它正在运行，等这一轮结束再试。', blocked: '它在等你确认，先处理确认。', point_gone: '这条消息已经变了，正在重新读取。',
    binding_stale: '会话已经变了，正在重新读取。', needs_confirm: '没有得到确认，对话没有改动。', unsupported: '这个会话不支持这样做。',
    terminal_draft: '终端里还有没发的内容，先处理它再试。', attachment_expired: '附件放得太久，已经清理。请重新添加。',
    timeout: '等待太久，不确定有没有完成，请到终端看一下。', too_large: '这条消息太长，请缩短后再发。',
  },
  image: {
    denied: '当前会话无法查看这张原图，请重新读取会话。',
    binding_stale: '会话刚刚变过，请重新读取。', history_stale: '原来的记录已经变了，看不到这张图。', not_found: '这张图已经不在了，或引用过期了。',
    too_large: '这张图太大，不能在这里打开。', unsupported: '这种图片不能在这里打开。', unavailable: '没取到这张图，请再试一次。',
    container_unavailable: '暂时读不到 cc101 的记录，取不到这张图。', docker_unavailable: 'Docker 没有启动，取不到这张图。', timeout: '等待太久，没取到这张图。',
  },
  output: {
    denied: '当前会话无法查看这段完整输出，请重新读取会话',
    binding_stale: '会话刚刚变过，请重新读取', history_stale: '原来的记录已经变了', not_found: '后面的内容已经不在了，或引用过期了',
    too_large: '太大了，不能在这里显示', unsupported: '这种输出不能在这里显示', unavailable: '没读到，请再试一次',
    container_unavailable: '暂时读不到 cc101 的记录，请再试一次', docker_unavailable: 'Docker 没有启动，启动以后再试', timeout: '等待太久', internal: '没读到，请再试一次',
  },
  window: { not_found: '这个会话已经不在了。', unsupported: '现在还不支持单独的窗口。' },
  settings: { denied: '系统不允许发通知。', unsupported: '现在还不支持这一项。' },
  file: { not_found: '文件不存在，可能已被移动或删除。', denied: '没有权限读取这个文件。', too_large: '文件太大，不在这里显示。', is_dir: '这是一个文件夹。' },
  terminal: { conflict: '它的终端正在另一个窗口里显示。关掉那边的终端，再回到这里。', unsupported: '这个会话没有在运行，终端里没有内容。发一条消息就会恢复它。' },
};
export function explain(err, area, source) {
  if (err?.say) return err.say; // 已经写好的说明
  if (area === 'send' && err?.queueFull) return '排队已满 8 条，这条没有发出。等前面的发出去，或撤回几条再发。';
  if (area === 'send' && err?.code === 'denied' && err.withImages) return '后台读不到这张图片，消息没有发送。';
  if (area === 'send' && err?.code === 'history_identity_pending') {
    const name = /^cc[1-9][0-9]*$/.test(source) ? source : source === 'pi' ? 'Pi' : source === 'codex' ? 'Codex' : '其他';
    if (err.candidateCount > 1) return `有 ${err.candidateCount} 个 ${name} 会话还在等确认，先处理第一个再继续`;
    return `有个 ${name} 会话还在等确认，先处理它再继续`;
  }
  const text = BY_AREA[area]?.[err?.reason] || BY_AREA[area]?.[err?.code] || COMMON[err?.code] || (area === 'reopen' ? BY_AREA.reopen.internal : area === 'send' ? '没有发出去，请重试。' : COMMON.internal);
  if (area === 'attachment' && err?.file && err.code) return `“${err.file}”：${text}`;
  if (text.includes('cc101')) return text.replaceAll('cc101', /^cc[1-9][0-9]*$/.test(source) ? source : '容器版 cc');
  return area === 'session' && source && text.startsWith('记录文件') ? `${source} 的${text}` : text;
}
