(command) => {
  const $ = (q) => document.querySelector(q);
  const input = $('#input');
  const type = (s) => { input.value = s; input.dispatchEvent(new Event('input')); };
  const report = (s) => { document.title = 'check:' + command + ':' + s; };
  const notice = $('#dockNote')?.innerText || '';
  const text = $('#rows')?.innerText || '';
  switch (command) {
    case 'N':
      if ($('#newBtn') && document.querySelector('.proj')) { $('#newBtn').click(); report('new'); }
      break;
    case 'I': case 'J': case 'K':
      if (!input || input.disabled || !document.querySelector('.start')) { report('disabled'); break; }
      $(`[data-key="ag-${({I:'pi',J:'codex',K:'cc101'})[command]}"]`).click();
      $('#input').value = "-核对引号 ' \" $HOME `echo example`\n第二行：--no-mac 和 --shell";
      $('#input').dispatchEvent(new Event('input'));
      $('#send').click(); $('#send').click();
      report('clicked');
      break;
    case 'U':
      if (input && $('.start')) {
        $('[data-key="ag-cc101"]').click();
        $('#input').value = '--no-mac'; $('#input').dispatchEvent(new Event('input')); $('#send').click();
        report('checked');
      }
      break;
    case 'Z':
      report(notice.includes('没能启动，你写的内容还在') ? 'failed' :
        notice.includes('不能确认') ? 'unknown' :
        notice.includes('识别成命令') && input?.value === '--no-mac' ? 'rejected' :
        notice.includes('正在启动') ? 'launching' :
        $('.start') ? input?.disabled ? 'disabled' : 'new' :
        $('.err') ? 'error' :
        notice.includes('在等你确认') && input?.placeholder === '处理完确认就能继续聊' ? 'waiting' :
        $('#term') ? 'terminal' : !text.includes('核对引号') ? 'loading' :
        input?.disabled ? input.placeholder === '正在启动，马上就能继续聊' ? 'provisional' : 'loading' : 'ready');
      break;
    case 'X':
      report(input?.value.startsWith('-核对引号') ? 'kept' : 'empty');
      break;
    case 'P':
      if ($('.err')?.innerText.includes('第一句请在终端里发')) report('first');
      break;
    case 'O':
      $('.err [data-id=term]')?.click();
      report('opening');
      break;
    case 'B':
      if ($('.agent[aria-current]') && !$('.agent[aria-current]').dataset.id.startsWith('tmp-')) report('formal');
      break;
    case 'G':
      if ($('#ghost:not([hidden])')) report('suggestion');
      else if (input?.disabled) report('readonly');
      else if ($('.err')) report('error');
      break;
    case 'T':
      input.dispatchEvent(new KeyboardEvent('keydown', {key:'Tab', bubbles:true}));
      report(input.value === '检查下一步' && $('#ghost').hidden ? 'filled' : 'missing');
      break;
    case 'S':
      if (!input || input.disabled || !$('#send') || $('#send').hidden) { report('disabled'); break; }
      type('检查下一步');
      $('#send').click(); $('#send').click();
      report('submitted');
      break;
    case 'D': type('后写的草稿'); report('draft'); break;
    case 'L': $('.agent')?.click(); report('live'); break;
    case 'H': case 'F': case 'C': {
      const target = Array.from(document.querySelectorAll('.sess')).find((e) => e.title.includes('历史' + command));
      if (target) { target.click(); report('open'); }
      break;
    }
    case 'R':
      if (input && !input.disabled && text.includes('历史')) report('history');
      break;
    case 'Y': report(document.visibilityState); break;
    case 'A': report($('#send')?.getAttribute('aria-busy') === 'true' ? 'pending' : 'settled'); break;
    case 'W':
      report((notice.includes('没能恢复') || notice.includes('还没确认会话是否恢复')) ? 'failed' : notice.includes('正在忙') ? 'busy' :
        notice.includes('在等你确认') ? 'blocked' : notice.includes('窗格') ? 'stale' :
        notice ? 'other-error' : text.includes('不确定') ? 'uncertain' :
        $('#now')?.innerText.includes('正在恢复') ? 'resuming' :
        $('.sending') ? 'sending' : input?.disabled ? 'readonly' :
        input?.value === '后写的草稿' ? 'draft' : $('.err') ? 'error' :
        text.includes('检查下一步') ? 'sent' : 'idle');
      break;
    case 'V':
      report(input?.value === '检查下一步' ? 'restored' : input?.value==='后写的草稿' ? 'draft' : 'empty');
      break;
    case 'E':
      report([...document.querySelectorAll('.msg.user')].filter(el=>el.innerText.includes('检查下一步')).length === 1 && $('#ghost')?.hidden ? 'unique' : 'mismatch');
      break;
  }
}
