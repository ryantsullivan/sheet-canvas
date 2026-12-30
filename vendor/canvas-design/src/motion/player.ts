// Plays a scene in a page: the canvas's preview, the browser render path and, on a small DOM, the
// engine's own renderer all run this, so they show the same frame at the same time.
import { Component, createElement, type ComponentType, type ReactNode } from 'react';
import { flushSync } from 'react-dom';
import { createRoot } from 'react-dom/client';
import { Clocks } from './clocks';
import type { KitMotion } from './pose';
import { MomentContext, type Films } from './scene';
import { browserRuler, Stage, type Ruler } from './stage';
import type { Timeline } from './timeline';

export interface SceneInput {
  /** The default export of the scene's module. It draws SVG, in the frame's pixels. */
  Scene: ComponentType;
  timeline: Timeline;
  width: number;
  height: number;
  /** How long the scene lasts, in seconds. */
  length: number;
  kit?: KitMotion;
  ruler?: Ruler;
  /** Where the films are that the timeline names. Without it, a `Film` shows nothing. */
  films?: Films;
  /** Called with what the scene throws, which is thrown on without it. It draws nothing from then on. */
  onError?: (error: unknown) => void;
}

export interface Player {
  /** The frame: an `<svg>` of the scene's size. */
  readonly svg: SVGSVGElement;
  /**
   * Show the scene as it is at a time, in seconds. Ready when this returns. While the scene is
   * `running`, films play by themselves and are only put right when they are off, which is smooth
   * where a jump for each frame is not.
   */
  seek(time: number, running?: boolean): void;
  /**
   * Wait until what the browser loads by itself shows this moment too: fonts, pictures, and films,
   * which play along with the scene.
   */
  ready(): Promise<void>;
  /** Play another timeline from here, at the same time. */
  setTimeline(timeline: Timeline): void;
  /** The ids of tracks for which the scene draws no element. */
  missing(): string[];
  /**
   * Read something of the scene as it is drawn, with nothing moved or hidden by the timeline: this is how
   * the box is measured that a track turns and scales around. Right after it the scene shows its moment again.
   */
  unposed<T>(read: () => T): T;
  unmount(): void;
}

/** How many times a scene may draw something else once it is there, each because of the last. */
const EFFECTS = 3;

export function playScene(container: Element, input: SceneInput): Player {
  const {
    Scene,
    width,
    height,
    length,
    kit = {},
    ruler = browserRuler,
    films = {},
    onError,
  } = input;
  let { timeline } = input;
  let time = 0;
  let running = false;
  const document = container.ownerDocument;
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', `0 0 ${width} ${height}`);
  svg.setAttribute('width', String(width));
  svg.setAttribute('height', String(height));
  const view = document.createElementNS('http://www.w3.org/2000/svg', 'g');
  svg.append(view);
  container.append(svg);

  // Only what reads the time draws again when it changes, and most scenes read nothing.
  let reads = false;
  const onRead = () => {
    reads = true;
  };
  const scene = createElement(Scene);
  let rendering = false;
  /** The time that the scene was drawn for last. */
  let known = time;
  let drawn = false;
  // Tells when React draws. From inside an effect of the page it does so only afterwards.
  class Drawn extends Component<{ children?: ReactNode }> {
    override getSnapshotBeforeUpdate() {
      stage.release();
      return null;
    }
    override componentDidMount() {
      drawn = true;
      if (!rendering) show();
    }
    override componentDidUpdate() {
      this.componentDidMount();
    }
    override render() {
      return this.props.children;
    }
  }
  const draw = () => {
    known = time;
    const value = { time, length, width, height, timeline, kit, films, onRead };
    return createElement(Drawn, null, createElement(MomentContext.Provider, { value }, scene));
  };
  // React would throw it later, where nobody waits for it.
  let thrown: { error: unknown } | null = null;
  const failed = (error: unknown) => {
    if (rendering) thrown ??= { error };
    else if (onError) onError(error);
    else reportError(error);
  };
  const root = createRoot(view, {
    onUncaughtError: failed,
    // The scene has dealt with these itself.
    onCaughtError: () => {},
  });
  const stage = new Stage(view, { width, height }, timeline, kit, ruler);

  const render = () => {
    stage.release();
    const element = draw();
    rendering = true;
    drawn = false;
    // Again for what the scene changes in effects of its own. The same element costs next to nothing.
    for (let i = 0; i < EFFECTS; i++) flushSync(() => root.render(element));
    rendering = false;
    const failure = thrown;
    thrown = null;
    if (failure && !onError) throw failure.error;
    if (failure) onError!(failure.error);
    if (drawn || failure) stage.find();
  };
  const clocks = new Clocks(svg);
  const pose = () => {
    if (stage.blind) {
      stage.release();
      stage.find();
    }
    stage.pose(time);
    clocks.set(time, running);
  };
  // After something changed that the player did not do: letters of another font take another space, and
  // a scene can draw more when it is ready.
  const show = () => {
    // Something that came late read the time of the last drawing.
    if (reads && known !== time) render();
    stage.release();
    stage.find();
    pose();
    changes?.takeRecords();
  };
  const changes = typeof MutationObserver === 'undefined' ? null : new MutationObserver(show);
  changes?.observe(view, {
    attributes: true,
    childList: true,
    characterData: true,
    subtree: true,
  });
  const unmount = () => {
    document.fonts?.removeEventListener('loadingdone', show);
    changes?.disconnect();
    clocks.stop();
    root.unmount();
    svg.remove();
  };
  try {
    render();
    pose();
  } catch (error) {
    unmount();
    throw error;
  }
  document.fonts?.addEventListener('loadingdone', show);
  let measured = false;
  return {
    svg,
    seek(next, plays = false) {
      time = next;
      running = plays;
      if (reads && known !== time) render();
      pose();
      changes?.takeRecords();
    },
    setTimeline(next) {
      timeline = next;
      stage.setTimeline(next);
      render();
      pose();
      changes?.takeRecords();
    },
    missing: () => stage.missing(),
    unposed(read) {
      stage.release();
      try {
        return read();
      } finally {
        pose();
        changes?.takeRecords();
      }
    },
    async ready() {
      const late = !measured || document.fonts.status === 'loading';
      await clocks.ready();
      if (late) show();
      measured = true;
    },
    unmount,
  };
}
