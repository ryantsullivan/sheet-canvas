import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Host } from '../src/view';

interface Sent {
  jsonrpc: '2.0';
  id?: number;
  method?: string;
  params?: Record<string, unknown>;
  result?: unknown;
  error?: { code: number };
}

/** The app around the page: keeps what the page sends, and answers with `answers`. */
class App {
  readonly sent: Sent[] = [];
  readonly answers: Record<string, (params: Record<string, unknown>) => object> = {};
  private readonly page = new EventTarget();
  readonly root = { dataset: {} as Record<string, string>, style: { setProperty: vi.fn() } };

  constructor(context: object = {}, capabilities: object = { serverTools: {} }) {
    this.answers['ui/initialize'] = () => ({
      result: {
        protocolVersion: '2026-01-26',
        hostCapabilities: capabilities,
        hostContext: context,
      },
    });
    vi.stubGlobal('window', this.page);
    vi.stubGlobal('document', { documentElement: this.root });
  }

  postMessage(message: Sent) {
    this.sent.push(message);
    const answer = message.method && this.answers[message.method];
    if (answer && message.id !== undefined)
      this.say({ id: message.id, ...answer(message.params ?? {}) });
  }

  say(message: object, source: unknown = this) {
    this.page.dispatchEvent(
      Object.assign(new Event('message'), { source, data: { jsonrpc: '2.0', ...message } }),
    );
  }

  connect = () => Host.connect('Test', '1.0.0', this as unknown as Window);
}

beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('a page inside a conversation', () => {
  it('says hello, dresses for the app and takes the answer it was opened for', async () => {
    const variables = { '--color-background-primary': 'light-dark(#fff, #30302e)' };
    const app = new App({ theme: 'dark', styles: { variables } });
    const host = await app.connect();
    expect(app.sent.map(({ method }) => method)).toEqual([
      'ui/initialize',
      'ui/notifications/initialized',
    ]);
    expect(app.sent[0]!.params).toEqual({
      protocolVersion: '2026-01-26',
      appInfo: { name: 'Test', version: '1.0.0' },
      appCapabilities: { availableDisplayModes: ['inline', 'fullscreen'] },
    });
    expect(app.root.dataset).toEqual({ theme: 'dark', display: 'inline' });
    expect(app.root.style.setProperty).toHaveBeenCalledWith(
      '--color-canvas',
      'light-dark(#fff, #30302e)',
    );

    const heard = vi.fn();
    host.subscribe(heard);
    app.say({
      method: 'ui/notifications/tool-result',
      params: { structuredContent: { path: 'a' } },
    });
    expect(host.getState().opened?.structuredContent).toEqual({ path: 'a' });
    app.say({ method: 'ui/notifications/host-context-changed', params: { theme: 'light' } });
    expect(app.root.dataset.theme).toBe('light');
    expect(heard).toHaveBeenCalledTimes(2);
  });

  it('calls tools, and says what they refuse', async () => {
    const app = new App();
    const host = await app.connect();
    app.answers['tools/call'] = ({ name }) =>
      name === 'read'
        ? { result: { structuredContent: { is: 1 } } }
        : { result: { isError: true, content: [{ type: 'text', text: 'It is gone.' }] } };
    await expect(host.call('read', { a: 1 })).resolves.toEqual({ is: 1 });
    expect(app.sent.at(-1)!.params).toEqual({ name: 'read', arguments: { a: 1 } });
    await expect(host.call('write', {})).rejects.toMatchObject({
      message: 'It is gone.',
      byTool: true,
    });
    app.answers['tools/call'] = () => ({ error: { code: -32000, message: 'Not allowed.' } });
    await expect(host.call('read', {})).rejects.toMatchObject({
      message: 'Not allowed.',
      byTool: false,
    });
  });

  it('waits long enough for a person to agree, and not for good', async () => {
    const app = new App();
    const host = await app.connect();
    const heard = vi.fn();
    const call = host.call('write', {}).catch(heard);
    const read = expect(host.call('read', {}, 30_000)).rejects.toThrow('The app did not answer.');
    await vi.advanceTimersByTimeAsync(5 * 60_000);
    await read;
    expect(heard).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(5 * 60_000);
    await call;
    expect(heard).toHaveBeenCalledOnce();
  });

  it('hears nobody but the app', async () => {
    const app = new App();
    const host = await app.connect();
    const result = { method: 'ui/notifications/tool-result', params: { content: [] } };
    app.say(result, {});
    expect(host.getState().opened).toBeNull();
    app.say(result);
    expect(host.getState().opened).not.toBeNull();
  });

  it('asks for the full screen only where there is one', async () => {
    const plain = new App();
    const host = await plain.connect();
    await host.show('fullscreen');
    expect(plain.sent).toHaveLength(2);

    const app = new App({ availableDisplayModes: ['inline', 'fullscreen'] });
    app.answers['ui/request-display-mode'] = () => ({ result: { mode: 'fullscreen' } });
    const other = await app.connect();
    await other.show('fullscreen');
    expect(app.root.dataset.display).toBe('fullscreen');
  });

  it('answers the app, and tidies up before it goes', async () => {
    const app = new App();
    const host = await app.connect();
    let saved = () => {};
    host.onEnd(() => {
      throw new Error('This one fails.');
    });
    host.onEnd(() => new Promise<void>((done) => (saved = done)));
    app.say({ id: 7, method: 'ping' });
    expect(app.sent.at(-1)).toEqual({ jsonrpc: '2.0', id: 7, result: {} });
    app.say({ id: 8, method: 'tools/list' });
    expect(app.sent.at(-1)!.error!.code).toBe(-32601);
    app.say({ id: 9, method: 'ui/resource-teardown', params: {} });
    await vi.advanceTimersByTimeAsync(1_000);
    expect(app.sent.at(-1)!.id).toBe(8);
    saved();
    await vi.advanceTimersByTimeAsync(0);
    expect(app.sent.at(-1)).toEqual({ jsonrpc: '2.0', id: 9, result: {} });

    host.onEnd(() => new Promise(() => {}));
    app.say({ id: 10, method: 'ui/resource-teardown', params: {} });
    await vi.advanceTimersByTimeAsync(5_000);
    expect(app.sent.at(-1)!.id).toBe(10);
  });
});
