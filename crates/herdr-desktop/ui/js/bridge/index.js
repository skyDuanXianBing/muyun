// 页面与宿主之间唯一的通道。接口约定见 ../../bridge.md。
// 界面代码只用这里导出的 call / on，不知道对面是 Rust 还是演示数据。
export class BridgeError extends Error {
  constructor(code, message, size) {
    super(message || code);
    Object.assign(this, { name: 'BridgeError', code, size });
  }
}

const listeners = new Map();
let host = null;

export async function connect() {
  const native = Boolean(globalThis.webkit?.messageHandlers?.host);
  const { createHost } = native ? await import('./native.js') : await import('../../mock/index.js');
  host = await createHost(emit);
  document.documentElement.dataset.host = native ? 'native' : 'demo';
}

/** 调用宿主方法；失败时抛出 BridgeError。 */
export async function call(method, params = {}) {
  try {
    return await host.call(method, params);
  } catch (err) {
    if (err instanceof BridgeError) throw err;
    const failure = new BridgeError(err?.code || 'internal', err?.message, err?.size);
    if (err?.clearable === true) failure.clearable = true;
    if (err?.residue === true && (method === 'session.send' || (method === 'session.create' && err.code === 'attachment_failed' && params.attachments?.length))) failure.residue = true;
    if (typeof err?.reason === 'string') failure.reason = err.reason;
    if (Number.isSafeInteger(err?.changed)) failure.changed = err.changed;
    if (method === 'session.send' && failure.code === 'history_identity_pending') {
      if (Number.isSafeInteger(err.candidateCount) && err.candidateCount > 0) failure.candidateCount = err.candidateCount;
      if (typeof err.terminalSessionId === 'string') failure.terminalSessionId = err.terminalSessionId;
    }
    if (method === 'session.create' && typeof err.terminalSessionId === 'string' && /^tmp-[A-Za-z0-9_-]{1,252}$/.test(err.terminalSessionId)) {
      failure.terminalSessionId = err.terminalSessionId;
    }
    throw failure;
  }
}

/** 只通知、不关心结果的调用（例如保存偏好、拖动窗口）。 */
export function send(method, params = {}) {
  call(method, params).catch((err) => console.warn(`bridge ${method}:`, err.code));
}

export function on(event, fn) {
  if (!listeners.has(event)) listeners.set(event, new Set());
  listeners.get(event).add(fn);
  return () => listeners.get(event).delete(fn);
}

function emit(event, data) {
  for (const fn of listeners.get(event) || []) {
    try { fn(data); } catch (err) { console.error(`event ${event}:`, err); }
  }
}
