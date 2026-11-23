import { AsyncLocalStorage } from 'node:async_hooks';

export const nativeWork = new AsyncLocalStorage();
