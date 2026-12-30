// The page's side of a view inside a conversation: the MCP Apps extension, version 2026-01-26. The app
// that shows the page is its only way out. It gives the page its theme and room, and passes its calls on
// to the plugin's engine. The engine's side is `views.rs`.

const VERSION = '2026-01-26';
/** How long the app may take to say hello, in ms. */
const HELLO = 30_000;
/** How long it may take for the rest: it may ask the person first, and a tool can be slow. */
const PATIENCE = 10 * 60_000;
/** How long the app is kept waiting for what the page does at its end. */
const END = 5_000;

export type DisplayMode = 'inline' | 'fullscreen' | 'pip';

/** What a page knows of the app around it. Every part can be missing. */
export interface HostContext {
  theme?: 'light' | 'dark';
  styles?: { variables?: Record<string, string | undefined> };
  displayMode?: DisplayMode;
  availableDisplayModes?: readonly string[];
  /** `height` is a height that the app has set, `maxHeight` one that the page may grow to. */
  containerDimensions?: { width?: number; maxWidth?: number; height?: number; maxHeight?: number };
  safeAreaInsets?: { top: number; right: number; bottom: number; left: number };
}

/** What a tool answered, as the engine's `ToolOutput` is sent. */
export interface ToolAnswer {
  content?: readonly { type: string; text?: string }[];
  structuredContent?: unknown;
  isError?: boolean;
}

export interface HostState {
  context: HostContext;
  /** The answer that the page was opened for. Null until it is there. */
  opened: ToolAnswer | null;
  /** Whether the call that opened the page was stopped. */
  cancelled: boolean;
}

interface Message {
  jsonrpc?: string;
  id?: number | string;
  method?: string;
  params?: Record<string, unknown>;
  result?: Record<string, unknown>;
  error?: { message?: string };
}

interface Waiting {
  done(result: Record<string, unknown>): void;
  failed(why: Error): void;
  timer: ReturnType<typeof setTimeout>;
}

/** Why something that was asked of the app was not done. */
export class CallFailed extends Error {
  constructor(
    message: string,
    /** Whether the tool said so itself, in words for the person. The app's own can be technical. */
    readonly byTool = false,
  ) {
    super(message);
  }
}

const words = ({ content }: ToolAnswer) =>
  content?.find((part) => part.type === 'text' && part.text)?.text;

export class Host {
  private next = 1;
  private readonly waiting = new Map<number | string, Waiting>();
  private readonly listeners = new Set<() => void>();
  private state: HostState = { context: {}, opened: null, cancelled: false };
  private can: Record<string, unknown> = {};
  private readonly ended: (() => unknown)[] = [];

  private constructor(private readonly app: Window) {
    window.addEventListener('message', this.hear);
  }

  /** Says hello to the app. It rejects when nothing around the page answers. */
  static async connect(name: string, version: string, app: Window = window.parent): Promise<Host> {
    const host = new Host(app);
    try {
      const about = {
        protocolVersion: VERSION,
        appInfo: { name, version },
        appCapabilities: { availableDisplayModes: ['inline', 'fullscreen'] },
      };
      const said = await host.ask('ui/initialize', about, HELLO);
      host.can = (said.hostCapabilities ?? {}) as Record<string, unknown>;
      host.learn((said.hostContext ?? {}) as HostContext);
    } catch (why) {
      window.removeEventListener('message', host.hear);
      throw why;
    }
    // The app sends nothing before it hears this.
    host.tell('ui/notifications/initialized', {});
    return host;
  }

  getState = (): HostState => this.state;
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  /** Whether the app passes calls on to the engine. */
  get callsTools(): boolean {
    return 'serverTools' in this.can;
  }
  get opensLinks(): boolean {
    return 'openLinks' in this.can;
  }
  get takesMessages(): boolean {
    return 'message' in this.can;
  }
  /** Whether the page can ask to be shown in this way. */
  shows(mode: DisplayMode): boolean {
    return !!this.state.context.availableDisplayModes?.includes(mode);
  }

  /**
   * Calls a tool of the engine that the page came from, and gives its structured answer. A tool that
   * only reads can have less patience, in ms, and be called again. One that changes something may have
   * done so also when the page stopped waiting.
   */
  async call<T>(name: string, args: object, patience?: number): Promise<T> {
    const params = { name, arguments: args };
    const answer = (await this.ask('tools/call', params, patience)) as ToolAnswer;
    if (answer.isError) throw new CallFailed(words(answer) ?? 'That could not be done.', true);
    return answer.structuredContent as T;
  }

  /** Writes to Claude in the person's name, so only when the person asked for it. */
  async say(text: string): Promise<void> {
    // An app can refuse in either way.
    const params = { role: 'user', content: [{ type: 'text', text }] };
    if ((await this.ask('ui/message', params)).isError)
      throw new CallFailed('The app did not take the message.');
  }

  async openLink(url: string): Promise<void> {
    if ((await this.ask('ui/open-link', { url })).isError)
      throw new CallFailed('The app did not open the link.');
  }

  /** Asks to be shown in another way. The app may say no, and then nothing changes. */
  async show(mode: DisplayMode): Promise<void> {
    if (!this.shows(mode)) return;
    const { mode: now } = await this.ask('ui/request-display-mode', { mode });
    if (typeof now === 'string') this.learn({ displayMode: now as DisplayMode });
  }

  /** Keeps the frame as high as an element of the page, which must not follow the frame's height. */
  fit(element: Element): () => void {
    let last = 0;
    const tell = () => {
      const { height } = element.getBoundingClientRect();
      const now = Math.ceil(height);
      if (!now || now === last) return;
      last = now;
      this.tell('ui/notifications/size-changed', { width: window.innerWidth, height: now });
    };
    const observer = new ResizeObserver(tell);
    observer.observe(element);
    tell();
    return () => observer.disconnect();
  }

  /** Runs when the app is about to take the page away. The app waits a little for a promise. */
  onEnd(run: () => unknown): void {
    this.ended.push(run);
  }

  private async end(id: number | string): Promise<void> {
    // One that fails keeps neither the others nor the app waiting.
    const all = Promise.allSettled(this.ended.splice(0).map(async (run) => run()));
    await Promise.race([all, new Promise((done) => setTimeout(done, END))]);
    this.post({ id, result: {} });
  }

  private hear = (event: MessageEvent): void => {
    if (event.source !== this.app) return;
    const message = event.data as Message | null;
    if (!message || typeof message !== 'object' || message.jsonrpc !== '2.0') return;
    const { id, method, params = {} } = message;
    if (method === undefined) {
      const waiting = id === undefined ? undefined : this.waiting.get(id);
      if (!waiting) return;
      this.waiting.delete(id!);
      clearTimeout(waiting.timer);
      if (message.error)
        waiting.failed(new CallFailed(message.error.message || 'The app did not do that.'));
      else waiting.done(message.result ?? {});
      return;
    }
    if (method === 'ui/notifications/tool-result') this.set({ opened: params as ToolAnswer });
    else if (method === 'ui/notifications/tool-cancelled') this.set({ cancelled: true });
    else if (method === 'ui/notifications/host-context-changed') this.learn(params as HostContext);
    if (id === undefined) return;
    if (method === 'ui/resource-teardown') return void this.end(id);
    this.post(
      method === 'ping'
        ? { id, result: {} }
        : { id, error: { code: -32601, message: `Unknown method ${method}.` } },
    );
  };

  private set(change: Partial<HostState>): void {
    this.state = { ...this.state, ...change };
    for (const listener of [...this.listeners]) listener();
  }

  /** Takes in what is new about the app, and dresses the page for it. */
  private learn(news: HostContext): void {
    const context = { ...this.state.context, ...news };
    const root = document.documentElement;
    if (context.theme) root.dataset.theme = context.theme;
    // The rest of the palette stays the canvas's own, whose contrasts are checked.
    const ground = context.styles?.variables?.['--color-background-primary'];
    if (ground) root.style.setProperty('--color-canvas', ground);
    root.dataset.display = context.displayMode ?? 'inline';
    this.set({ context });
  }

  private post(message: object): void {
    // The page cannot know the app's origin. What it sends goes to its own parent only.
    this.app.postMessage({ jsonrpc: '2.0', ...message }, '*');
  }

  private tell(method: string, params: object): void {
    this.post({ method, params });
  }

  private ask(
    method: string,
    params: object,
    patience = PATIENCE,
  ): Promise<Record<string, unknown>> {
    const id = this.next++;
    return new Promise((done, failed) => {
      const timer = setTimeout(() => {
        this.waiting.delete(id);
        failed(new CallFailed('The app did not answer.'));
      }, patience);
      this.waiting.set(id, { done, failed, timer });
      this.post({ id, method, params });
    });
  }
}
