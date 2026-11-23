import SessionQueryEngine, { SessionQueryError } from '@deepseek-ai/dsh-session-query';
import { nativeWork } from './authority.mjs';

export async function installSessionQuery(ctx, authority, native) {
  class NativeSessionQuery extends SessionQueryEngine {
    constructor(owner) {
      super(owner);
      const lifetime = new AbortController();
      owner.effect(() => () => lifetime.abort());
      this.journalPage = async (sessionId, before, signal) => {
        if (sessionId !== authority.sessionId) {
          throw new SessionQueryError('The DSH session is outside this installation.', 'SESSION_QUERY_SESSION_NOT_FOUND');
        }
        const work = nativeWork.getStore();
        const cancellation = AbortSignal.any([lifetime.signal, ...[signal, work?.signal].filter(Boolean)]);
        cancellation.throwIfAborted();
        return native({ ...authority, before, ...(work && { run: work.run }) }, cancellation);
      };
    }

    async searchSessions() { throw disabledSearch(); }
    async searchEvents() { throw disabledSearch(); }

    // Durable journal references use a segment and sequence. Sequence numbers
    // alone address the live Session, whose projection can be rebuilt.
    async readJournal(sessionId, { before, signal } = {}) {
      return this.journalPage(sessionId, before, signal);
    }
  }
  await ctx.plugin(NativeSessionQuery);
}

function disabledSearch() {
  return new SessionQueryError('Ranked search is unavailable for this DSH installation. Use its session filters or journal pages.', 'SESSION_QUERY_SEARCH_DISABLED');
}
