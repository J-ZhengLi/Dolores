const supportedSlots = new Set(['settings.section']);

export function createClientServices(bridge, language) {
  const contributions = new Map();
  const dictionaries = new Map();
  const provided = new Map();
  const cleanups = [];
  const active = language?.toLowerCase().startsWith('zh') ? 'zh' : 'en';

  function retain(dispose) {
    if (typeof dispose === 'function') cleanups.push(dispose);
  }

  const context = {
    effect(make) {
      retain(make());
    },
    slots: {
      inject(name, make) {
        return supportedSlots.has(name) ? make() : () => {};
      },
      register(contract, Component) {
        if (!supportedSlots.has(contract.name)) throw new Error('This plugin slot is unavailable.');
        const id = contract.id ?? contract.key;
        const key = JSON.stringify([contract.name, id]);
        if (!id || contributions.has(key)) throw new Error('Plugin slot identity is missing or repeated.');
        contributions.set(key, { ...contract, Component });
        return () => contributions.delete(key);
      },
    },
    connection: {
      rpc: { call: (route, endpoint, args, signal) => bridge.request('rpc', { route, endpoint, args }, signal) },
    },
    locale: {
      register(namespace, messages) {
        dictionaries.set(namespace, messages);
        return () => dictionaries.delete(namespace);
      },
      bind(namespace) {
        return (key, values) => {
          const dict = dictionaries.get(namespace);
          const translation = dict?.[active]?.[key] ?? dict?.en?.[key] ?? key;
          return typeof translation === 'string' && values
            ? translation.replace(/\{(\w+)\}/g, (field, name) => values[name] ?? field)
            : translation;
        };
      },
      getLocale: () => ({ active }),
    },
    workspaces: Object.freeze({}),
    provide(name, service) {
      provided.set(name, service);
    },
    get: name => provided.get(name),
  };

  return {
    add(entry) {
      if (typeof entry?.apply !== 'function') throw new Error('The plugin has no client entry.');
      const missing = (entry.inject ?? []).filter(name => !context[name]);
      if (missing.length) throw new Error(`Unavailable client services: ${missing.join(', ')}.`);
      retain(entry.apply(context));
    },
    slot(name, id) {
      return contributions.get(JSON.stringify([name, id]));
    },
    dispose() {
      for (const cleanup of cleanups.reverse()) cleanup();
      cleanups.length = 0;
      provided.clear();
      dictionaries.clear();
      contributions.clear();
    },
  };
}
