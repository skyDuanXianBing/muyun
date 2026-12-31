// 用同一份会话记录拼出终端里大概的样子，只用于演示。
const NAME = { read: 'Read', run: 'Bash', edit: 'Edit' };
const TONE = { '+': 'add', '-': 'del', '@': 'dim' };

export function terminalLines({ session, messages, activity }, project, sources) {
  const source = sources.find((s) => s.id === session.source);
  const out = [];
  const put = (text = '', tone) => out.push(tone ? { text, tone } : { text });
  for (const m of messages.slice(-40)) for (const b of m.blocks) {
    if (b.type === 'plain') put(`❯ ${b.text}`, 'user');
    if (b.type === 'image') put(`  [图片] ${b.name}`, 'dim');
    if (b.type === 'text') b.md.split('\n').filter((l) => !l.startsWith('```') && !/^\|[-|:]+$/.test(l)).forEach((l, i) => put((i ? '  ' : '● ') + l.replace(/^#+ /, '').replace(/\*\*|`/g, ''), /^#/.test(l) ? 'strong' : undefined));
    if (b.type === 'tools') b.calls.forEach((c) => { put(`● ${NAME[c.kind] || 'Tool'}(${c.target})`, 'ok'); put(`  └ ${c.note || ''}`, 'dim'); });
    if (b.type === 'files') b.files.forEach((f) => { put(`● Update(${f.path})`, 'ok'); f.diff.split('\n').forEach((l) => put(`    ${l}`, TONE[l[0]])); });
    if (b.type === 'notice') put(`  ${b.text}`, 'dim');
    if (b.type === 'ask') { put('', 'rule'); put('运行命令', 'warn'); put(); put(`  ${b.detail}`); put(`  ${b.why}`, 'dim'); put(); put('是否继续？'); put('❯ 1. 允许', 'accent'); put('  2. 拒绝'); }
    put();
  }
  if (activity) { put(`✳ ${activity.text}… (esc 停止)`, 'warn'); put(); }
  if (session.state !== 'waiting') { put('', 'rule'); put('❯ '); put('', 'rule'); }
  put(`  ${source.name} · ${source.model} · ${project.path}`, 'dim');
  return out;
}
