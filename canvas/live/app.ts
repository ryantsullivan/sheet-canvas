// A stand-in for an app that shows pages of a plugin inside a conversation (the MCP Apps extension,
// version 2026-01-26). It is as strict as the extension lets an app be: the page comes from an origin of
// its own in a sandboxed frame, and can load and reach nothing.
import type { FrameLocator, Page } from '@playwright/test';
import { Engine, project } from './engine';

const MIME = 'text/html;profile=mcp-app';
const POLICY =
  "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; media-src 'self' data:; connect-src 'none'";

/** An engine whose client shows pages. */
export const engineFor = (book: string): Promise<Engine> =>
  Engine.join(project(book), {
    extensions: { 'io.modelcontextprotocol/ui': { mimeTypes: [MIME] } },
  });

interface Tool {
  name: string;
  _meta?: { ui?: { resourceUri?: string; visibility?: string[] } };
}

export interface AppOptions {
  /** What the page is told about the app, as `HostContext`. */
  context?: Record<string, unknown>;
  capabilities?: Record<string, unknown>;
  width?: number;
}

export interface Shown {
  view: FrameLocator;
  /** The tools that the page called, with their arguments. */
  calls: { name: string; arguments: Record<string, unknown> }[];
  /** The other things it asked for, such as a link or a message. */
  asked: { method: string; params: Record<string, unknown> }[];
  /** How high it asked to be, one after the other. */
  heights: number[];
  /** What the browser kept the page from, or what went wrong in it. */
  problems: string[];
  /** Tells the page something about the app. */
  tell(context: Record<string, unknown>): Promise<void>;
}

/** Calls a tool as Claude does, and shows its page as the app does. */
export async function showIn(
  page: Page,
  engine: Engine,
  name: string,
  args: object,
  { context = {}, capabilities, width = 720 }: AppOptions = {},
): Promise<Shown> {
  const { tools } = (await engine.ask('tools/list', {})) as { tools: Tool[] };
  const uri = tools.find((tool) => tool.name === name)!._meta!.ui!.resourceUri!;
  const { contents } = (await engine.ask('resources/read', { uri })) as {
    contents: { text: string; mimeType: string }[];
  };
  if (contents[0]!.mimeType !== MIME) throw new Error('This is no page for a conversation.');
  const opened = await engine.ask('tools/call', { name, arguments: args });

  const calls: Shown['calls'] = [];
  const asked: Shown['asked'] = [];
  const heights: number[] = [];
  const problems: string[] = [];
  page.on('pageerror', (error) => problems.push(error.message));
  page.on('console', (said) => said.type() === 'error' && problems.push(said.text()));
  await page.exposeFunction('ask', async (method: string, params: Record<string, unknown>) => {
    if (method === 'tools/call') {
      const call = params as unknown as Shown['calls'][number];
      const { visibility } = tools.find((tool) => tool.name === call.name)?._meta?.ui ?? {};
      if (!visibility?.includes('app')) throw new Error('A page cannot call this tool.');
      calls.push(call);
      return engine.ask(method, params);
    }
    if (method === 'ui/notifications/size-changed') heights.push(params.height as number);
    else asked.push({ method, params });
    return {};
  });
  await page.route('http://view.example/', (route) =>
    route.fulfill({
      contentType: 'text/html',
      headers: { 'content-security-policy': POLICY },
      body: contents[0]!.text,
    }),
  );
  await page.route('http://app.example/', (route) =>
    route.fulfill({
      contentType: 'text/html',
      body: '<!doctype html><html lang="en"><title>App</title></html>',
    }),
  );
  await page.goto('http://app.example/');
  await page.evaluate(run, {
    opened,
    width,
    capabilities: capabilities ?? { serverTools: {}, openLinks: {}, message: { text: {} } },
    context: { displayMode: 'inline', availableDisplayModes: ['inline', 'fullscreen'], ...context },
  });
  return {
    view: page.frameLocator('iframe'),
    calls,
    asked,
    heights,
    problems,
    tell: (context) =>
      page.evaluate((context) => (window as unknown as { tell(c: object): void }).tell(context), context), // prettier-ignore
  };
}

/** The app itself, in the browser. */
function run(app: {
  opened: unknown;
  width: number;
  capabilities: object;
  context: Record<string, unknown>;
}) {
  const { ask } = window as unknown as { ask(method: string, params: object): Promise<unknown> };
  let { context } = app;
  const frame = document.createElement('iframe');
  frame.title = 'Workbook';
  frame.setAttribute('sandbox', 'allow-scripts allow-same-origin');
  frame.src = 'http://view.example/';
  const dress = () => {
    const dark = context.theme === 'dark';
    document.documentElement.style.colorScheme = dark ? 'dark' : 'light';
    document.body.style.cssText = `margin: 0; background: ${dark ? '#262624' : '#faf9f5'}`;
    const full = context.displayMode === 'fullscreen';
    frame.style.cssText = full
      ? 'position: fixed; inset: 0; width: 100%; height: 100%; border: 0'
      : `display: block; box-sizing: border-box; width: ${app.width}px; height: ${high}px; margin: 24px auto; border: 1px solid #8884; border-radius: 12px`;
  };
  let high = 60;
  const post = (message: object) =>
    frame.contentWindow!.postMessage({ jsonrpc: '2.0', ...message }, 'http://view.example');
  const tell = (news: Record<string, unknown>) => {
    context = { ...context, ...news };
    dress();
    post({ method: 'ui/notifications/host-context-changed', params: news });
  };
  Object.assign(window, { tell });
  addEventListener('message', async ({ source, data }) => {
    if (source !== frame.contentWindow) return;
    const { id, method, params } = data as {
      id?: number;
      method: string;
      params: Record<string, unknown>;
    };
    if (method === 'ui/notifications/size-changed') {
      // With the frame's own border.
      high = (params.height as number) + 2;
      void ask(method, params);
      dress();
    } else if (method === 'ui/notifications/initialized') {
      post({ method: 'ui/notifications/tool-input', params: { arguments: {} } });
      post({ method: 'ui/notifications/tool-result', params: app.opened });
    } else if (method === 'ui/initialize') {
      const result = {
        protocolVersion: '2026-01-26',
        hostInfo: { name: 'app', version: '0' },
        hostCapabilities: app.capabilities,
        hostContext: context,
      };
      post({ id, result });
    } else if (method === 'ui/request-display-mode') {
      post({ id, result: { mode: params.mode } });
      tell({ displayMode: params.mode });
    } else if (id !== undefined) {
      try {
        post({ id, result: await ask(method, params) });
      } catch (why) {
        post({ id, error: { code: -32000, message: (why as Error).message } });
      }
    }
  });
  document.body.append(frame);
  dress();
}
