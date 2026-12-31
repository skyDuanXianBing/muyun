// 宿主是 Rust（WKWebView）时的实现。
// 去程：webkit.messageHandlers.host.postMessage({method, params})，返回 Promise。
// 回程：Rust 调用 window.hostReceive([{event, data}, …])，一次可以带多个事件。
export function createHost(emit) {
  const handler = globalThis.webkit.messageHandlers.host;
  Object.defineProperty(window, 'hostReceive', {
    value: (batch) => { for (const { event, data } of batch) emit(event, data); },
  });
  return {
    async call(method, params) {
      const reply = await handler.postMessage({ method, params });
      if (reply?.ok) return reply.result;
      throw reply?.error || { code: 'internal', message: '宿主没有返回结果' };
    },
  };
}
