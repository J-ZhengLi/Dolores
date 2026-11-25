import React from 'react';
import * as ReactDOM from 'react-dom';
import { createRoot } from 'react-dom/client';
import {
  ErrorBoundary, GenuiActionContext, GenuiBlock,
  isRenderableProcess, processGenuiSpec, setGenuiAssetBase,
} from '@changfenhuang/dsh-genui/embed';
import { connect, handlePanelEscape } from './bridge.mjs';
import { createClientServices } from './services.mjs';
import './panel.css';

const panel = document.getElementById('panel');
const root = createRoot(panel);
const moduleEntries = new Map();
const sharedModules = new Map([['react', React], ['react-dom', ReactDOM]]);
window.__ModuleLoader__ = Object.freeze({
  load({ id, factory }) {
    if (typeof id !== 'string' || moduleEntries.has(id) || typeof factory !== 'function') {
      throw new Error('Invalid or repeated plugin client module.');
    }
    moduleEntries.set(id, factory(name => {
      if (!sharedModules.has(name)) throw new Error(`Unavailable client module: ${name}.`);
      return sharedModules.get(name);
    }));
  },
});

function loadClient(module) {
  if (!/^[a-z0-9-]+$/.test(module)) return Promise.reject(new Error('Invalid plugin client asset.'));
  return new Promise((resolve, reject) => {
    const script = document.createElement('script');
    script.src = `./clients/${module}.js`;
    script.onload = resolve;
    script.onerror = () => reject(new Error('The local plugin client could not load.'));
    document.head.append(script);
  });
}

setGenuiAssetBase('./genui/');
let services;
let opened = false;
let disposed = false;
const bridge = connect(window.chrome.webview, (message) => {
  if (message.type === 'appearance') {
    applyAppearance(message);
  } else if (message.type === 'open' && !opened) {
    opened = true;
    render(message).catch(error => bridge.emit('failure', { detail: error.message }));
  }
});

function applyAppearance({ theme, reducedMotion, language }) {
  const html = document.documentElement;
  html.dataset.theme = theme === 'dark' ? 'dark' : 'light';
  html.classList.toggle('dark', theme === 'dark');
  html.toggleAttribute('data-reduced-motion', reducedMotion === true);
  if (language) html.lang = language;
}

function Rendered({ children }) {
  React.useEffect(() => bridge.emit('rendered'), []);
  return children;
}

async function render(message) {
  applyAppearance(message);
  if (message.kind === 'artifact') {
    panel.classList.add('genui-panel');
    const processed = processGenuiSpec(JSON.parse(message.spec));
    if (!isRenderableProcess(processed)) throw new Error('This saved GenUI specification could not render.');
    const action = (name, payload) => bridge.emit('action', {
      interaction: crypto.randomUUID(), name, payload,
    });
    root.render(
      <Rendered>
        <ErrorBoundary label="GenUI">
          <GenuiActionContext.Provider value={message.interactive ? action : undefined}>
            <GenuiBlock spec={processed.spec} stateKey={message.artifact}
              initialState={message.state ?? undefined}
              onStateChange={state => bridge.emit('state', { state })}
              animateEntrance={false} />
          </GenuiActionContext.Provider>
        </ErrorBoundary>
      </Rendered>,
    );
  } else if (message.kind === 'slot') {
    await loadClient(message.clientAsset);
    if (disposed) return;
    services = createClientServices(bridge, message.language);
    services.add(moduleEntries.get(message.client));
    const slot = services.slot(message.slot, message.contribution);
    if (!slot) throw new Error('The plugin did not provide this slot.');
    root.render(
      <Rendered>
        {message.notice && <p className="host-notice" role="note">{message.notice}</p>}
        <div inert={message.readOnly ? '' : undefined}>
          <slot.Component {...slot.inject?.()} {...message.props} />
        </div>
      </Rendered>,
    );
  } else {
    throw new Error('This plugin surface is unavailable.');
  }
}

const keydown = event => handlePanelEscape(event, () => bridge.emit('close'));

function dispose() {
  disposed = true;
  window.removeEventListener('keydown', keydown);
  root.unmount();
  bridge.close();
  services?.dispose();
}

window.addEventListener('keydown', keydown);
window.addEventListener('pagehide', dispose, { once: true });
bridge.ready();
