export function handlePanelEscape(event, close) {
  // The browser has the composition state that a Win32 accelerator lacks.
  if (event.key !== 'Escape' || event.defaultPrevented || event.repeat ||
      event.isComposing || event.keyCode === 229) return;
  event.preventDefault();
  close();
}

export function connect(webview, receive, timeout = 8000) {
  const pending = new Map();
  let sequence = 0;
  let active = true;
  const send = (type, detail = {}) => webview.postMessage({ v: 1, type, ...detail });

  function listen({ data }) {
    if (!data || data.v !== 1) return;
    if (data.type === 'result') {
      pending.get(data.id)?.(data);
    } else {
      receive(data);
    }
  }

  webview.addEventListener('message', listen);
  return {
    ready: () => send('ready'),
    emit: send,
    request(operation, payload, signal) {
      if (!active || signal?.aborted) return Promise.reject(new DOMException('Panel closed.', 'AbortError'));
      if (pending.size >= 16) return Promise.reject(new Error('Too many plugin requests.'));
      return new Promise((resolve, reject) => {
        const id = ++sequence;
        const abort = () => finish({ abort: true });
        const timer = setTimeout(() => finish({ error: 'The plugin request timed out.' }), timeout);
        function finish(reply) {
          pending.delete(id);
          clearTimeout(timer);
          signal?.removeEventListener('abort', abort);
          if (reply.abort) reject(new DOMException('Plugin request cancelled.', 'AbortError'));
          else if (reply.error) reject(new Error(reply.error));
          else resolve(reply.result);
        }
        pending.set(id, finish);
        signal?.addEventListener('abort', abort, { once: true });
        try {
          send('request', { id, operation, payload });
        } catch {
          finish({ error: 'Could not send the plugin request.' });
        }
      });
    },
    close() {
      active = false;
      webview.removeEventListener('message', listen);
      for (const finish of pending.values()) finish({ abort: true });
    },
  };
}
