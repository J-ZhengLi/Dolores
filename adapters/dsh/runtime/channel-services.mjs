const methodName = /^[a-zA-Z0-9._-]{1,128}$/;
const routeName = /^\/api\/[a-zA-Z0-9._/-]{1,160}$/;

export function channelServices(native, signal) {
  const routes = new Map();
  const requireLive = () => signal.throwIfAborted();
  const credential = (operation, ref, value) => {
    requireLive();
    if (!methodName.test(ref) || typeof ref !== 'string') throw new TypeError('Invalid credential reference.');
    return native('credentials', { operation, ref, value }, signal);
  };
  const credentials = Object.freeze({
    resolve: ref => credential('resolve', ref),
    describe: ref => credential('describe', ref),
    set: (ref, value) => credential('set', ref, value),
    unset: ref => credential('unset', ref),
  });
  const connection = Object.freeze({ fetch: Object.freeze({
    register(route) {
      requireLive();
      if (typeof route?.path !== 'string' || !routeName.test(route.path)
          || !Array.isArray(route.methods) || route.methods.length === 0
          || typeof route.fetch !== 'function' || routes.has(route.path) || routes.size >= 128) {
        throw new TypeError('Invalid or duplicate connection route.');
      }
      const owned = Object.freeze({ methods: [...route.methods], fetch: route.fetch });
      routes.set(route.path, owned);
      return () => { if (routes.get(route.path) === owned) routes.delete(route.path); };
    },
  }) });
  const typertGateway = Object.freeze({
    async invoke({ namespace, method, args, signal: requestSignal }) {
      requireLive();
      if (typeof namespace !== 'string' || typeof method !== 'string'
          || !methodName.test(namespace) || !methodName.test(method)) {
        throw new TypeError('Invalid gateway route.');
      }
      const request = requestSignal ? AbortSignal.any([requestSignal, signal]) : signal;
      request.throwIfAborted();
      return native('gateway', { namespace, method, args }, request);
    },
    async *stream(request) {
      yield await typertGateway.invoke(request);
    },
  });
  const controller = name => Object.freeze({
    read: args => typertGateway.invoke({ namespace: name, method: 'read', args }),
    list: args => typertGateway.invoke({ namespace: name, method: 'list', args }),
  });
  signal.addEventListener('abort', () => routes.clear(), { once: true });
  return { connection, credentials, typertGateway,
    sessionController: controller('sessions'), workspaceController: controller('workspaces') };
}
