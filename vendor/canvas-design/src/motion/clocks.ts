// What a browser plays or loads by itself in a scene: films, CSS animations, fonts and pictures.
import { SAME_TIME } from './timeline';

/** How far a film that plays may be from its time, in seconds, before it is put right. */
const OFF = 0.12;
/** How far ahead of the scene a film may jump, in seconds, when its jumps take long. */
const LEAD = 0.5;
/** How long to wait for a picture of a film that a browser does not show, as in a tab behind others. */
const LONGEST = 3000;
// A render takes the timers away from a scene, so this is the one that was there before.
const { setTimeout: later, clearTimeout: never } = globalThis;

/** Keeps them all at the time of the scene. They would run on the clock otherwise. */
export class Clocks {
  private time = 0;
  private running = false;
  /** A browser does not list an animation that has ended, and it is needed again on the way back. */
  private animations = new Set<Animation>();
  private broken = new WeakSet<EventTarget>();
  /** Called when a film that something waits for may have gone. */
  private waiting = new Set<() => void>();
  /** How much later than the scene each film was put last. A cut changes it. */
  private later = new WeakMap<HTMLVideoElement, number>();
  /** The films that wait for their time in the timeline. */
  private waited = new WeakSet<HTMLVideoElement>();
  /** How long the last jump of a film took while it played, in seconds. */
  private jumps = new WeakMap<HTMLVideoElement, number>();
  private began = new WeakMap<HTMLVideoElement, number>();
  /** Whether the scene itself went to another moment, and not on from the one before. */
  private moved = false;
  private pictures = new Map<string, Promise<void>>();
  /** The films that have shown a picture. */
  private shown = new WeakSet<HTMLVideoElement>();
  /** The films whose next picture is not on the page yet. */
  private coming = new WeakSet<HTMLVideoElement>();
  private watched = new WeakSet<HTMLVideoElement>();
  /** The films that jumped again before the picture of an earlier jump was there. */
  private hurried = new WeakSet<HTMLVideoElement>();

  constructor(private readonly svg: SVGSVGElement) {
    svg.addEventListener('error', this.fails, true);
  }

  stop(): void {
    this.svg.removeEventListener('error', this.fails, true);
    this.lookAgain();
  }

  private lookAgain(): void {
    for (const look of this.waiting) look();
  }

  private fails = (event: Event) => {
    if (event.target) this.broken.add(event.target);
  };

  /** `running` is whether the next moments follow at once, so that films can play by themselves. */
  set(time: number, running = false): void {
    this.moved = time < this.time || time > this.time + 1;
    this.time = time;
    this.running = running;
    for (const film of this.svg.querySelectorAll('video')) {
      if (!this.plays(film)) film.pause();
      film.muted = true;
      film.preload = 'auto';
      const goes = this.place(film);
      if (!goes) film.pause();
      // It says no when the page may not play it, and then it goes from jump to jump.
      // One that has ended would start again.
      if (goes && this.plays(film) && film.paused && !film.ended) film.play()?.catch(() => {});
    }
    this.lookAgain();
    // `<animate>` and its kind. The engine's small DOM has no animations of any kind.
    for (const svg of [
      this.svg,
      ...this.svg.querySelectorAll<SVGSVGElement>('foreignObject svg'),
    ]) {
      svg.pauseAnimations?.();
      svg.setCurrentTime?.(time);
    }
    for (const animation of this.svg.getAnimations?.({ subtree: true }) ?? []) {
      // A transition is about what was there before, and a frame knows nothing of that.
      if ('transitionProperty' in animation) animation.finish();
      else this.animations.add(animation);
    }
    for (const animation of this.animations) {
      const target = (animation.effect as KeyframeEffect | null)?.target;
      if (animation.playState === 'idle' || !target || !this.svg.contains(target)) {
        this.animations.delete(animation);
        continue;
      }
      animation.pause();
      animation.currentTime = time * 1000;
    }
  }

  /** Wait until everything shows the time that was set last. */
  async ready(): Promise<void> {
    // Fonts load once the page knows that it needs them.
    this.svg.getBoundingClientRect();
    await this.svg.ownerDocument.fonts.ready;
    // One that cannot be read shows nothing, as it would on any page.
    const pictures = [...this.svg.querySelectorAll<HTMLImageElement>('img, image')];
    const films = [...this.svg.querySelectorAll('video')];
    await Promise.all([
      ...pictures.map((picture) => picture.decode().catch(() => {})),
      ...this.inStyles().map((address) => this.picture(address)),
      ...films.map((film) => this.there(film)),
    ]);
  }

  /** The addresses of pictures that a style or a filter shows, which no element can be asked about. */
  private inStyles(): string[] {
    const names = ['background-image', 'mask-image', 'border-image-source', 'list-style-image'];
    const window = this.svg.ownerDocument.defaultView!;
    const styles = [...this.svg.querySelectorAll('foreignObject *')].map((element) => {
      const style = window.getComputedStyle(element);
      return names.map((name) => style.getPropertyValue(name)).join(' ');
    });
    const found = [...styles.join(' ').matchAll(/url\("((?:[^"\\]|\\.)*)"\)/g)];
    const filters = [...this.svg.querySelectorAll('feImage')].map((it) => it.getAttribute('href'));
    return [...found.map((it) => it[1]!.replace(/\\(.)/g, '$1')), ...filters]
      .filter((address) => address !== null)
      .filter((address) => address && !address.startsWith('#'));
  }

  private picture(address: string): Promise<void> {
    let ready = this.pictures.get(address);
    if (!ready) {
      const picture = new Image();
      picture.src = address;
      ready = picture.decode().catch(() => {});
      this.pictures.set(address, ready);
    }
    return ready;
  }

  /** Whether a film goes on by itself now. Only one that the timeline places does. */
  private plays(film: HTMLVideoElement): boolean {
    const { time, waits } = film.dataset;
    return this.running && time !== undefined && waits === undefined;
  }

  /** Put a film at its time. Answers whether it may go on by itself from there. */
  private place(film: HTMLVideoElement): boolean {
    const { duration } = film;
    // A film in the timeline has a time of its own.
    let time = film.dataset.time === undefined ? this.time : Number(film.dataset.time);
    if (Number.isFinite(duration)) {
      time = film.loop && duration > 0 ? time % duration : Math.min(time, duration);
    }
    if (film.dataset.time !== undefined) return this.follow(film, time);
    // The first picture is let through before the first jump. It can come late, and would be taken for
    // the one that was asked for.
    if (!this.shown.has(film) && this.watch(film)) return true;
    if (Math.abs(film.currentTime - time) <= SAME_TIME) return true;
    if (this.coming.has(film)) this.hurried.add(film);
    film.currentTime = time;
    this.watch(film);
    return true;
  }

  /**
   * Put a film of the timeline at its time, or leave it when it is near enough and goes on by itself. Only
   * a page has these: a render draws their pictures from files.
   */
  private follow(film: HTMLVideoElement, time: number): boolean {
    const apart = Number(film.dataset.time) - this.time;
    const cut = this.moved || Math.abs(apart - (this.later.get(film) ?? NaN)) > SAME_TIME;
    this.later.set(film, apart);
    // One that waited is at its first moment already, and a jump would only hold it up.
    const waited = this.waited.delete(film);
    if (film.dataset.waits !== undefined) this.waited.add(film);
    const plays = this.plays(film);
    const goes = plays && !cut;
    // A new jump would start the one that is on its way again, and the film would never move.
    if (goes && film.seeking) return true;
    const ahead = film.currentTime - time;
    // One that jumped too far waits for the scene.
    if (goes && ahead > (film.paused ? SAME_TIME : OFF) && ahead <= LEAD) return false;
    if (Math.abs(ahead) <= (goes || (plays && waited) ? OFF : SAME_TIME)) return true;
    // The scene goes on while a film jumps, so it jumps to where the scene will be.
    if (goes) time += this.jumps.get(film) ?? 0;
    const { duration } = film;
    film.currentTime = Number.isFinite(duration) ? Math.min(time, duration) : time;
    const began = plays ? performance.now() : NaN;
    this.began.set(film, began);
    if (!plays) return true;
    const arrived = () => {
      // Another jump took the place of this one.
      if (this.began.get(film) !== began) return;
      this.jumps.set(film, Math.min(LEAD, (performance.now() - began) / 1000));
    };
    film.addEventListener('seeked', arrived, { once: true });
    return true;
  }

  /**
   * Notice when the next picture of a film is on the page, which is a moment after the film says that it
   * is there. Every jump to another time gives one, also within the same picture and out of sight.
   */
  private watch(film: HTMLVideoElement): boolean {
    if (!film.requestVideoFrameCallback) return false;
    this.coming.add(film);
    if (this.watched.has(film)) return true;
    this.watched.add(film);
    film.requestVideoFrameCallback(() => {
      this.watched.delete(film);
      // The picture can be there just before the film is done seeking. After two jumps it can also be
      // that of the first.
      if (this.hurried.has(film) && film.seeking) this.watch(film);
      else this.came(film);
    });
    return true;
  }

  private came(film: HTMLVideoElement): void {
    this.coming.delete(film);
    this.hurried.delete(film);
    if (!this.shown.has(film)) {
      this.shown.add(film);
      this.place(film);
    }
    this.lookAgain();
  }

  private async there(film: HTMLVideoElement): Promise<void> {
    if (film.readyState < film.HAVE_METADATA) {
      await this.until(film, () => film.readyState >= film.HAVE_METADATA);
      this.place(film);
    }
    const there = () => !film.seeking && film.readyState >= film.HAVE_CURRENT_DATA;
    await this.until(film, there);
    // A film can be only sound.
    while (film.videoWidth > 0 && this.coming.has(film) && this.svg.contains(film) && !film.error) {
      const timer = later(() => this.came(film), LONGEST);
      await this.until(film, () => !this.coming.has(film));
      never(timer);
      await this.until(film, there);
    }
  }

  /** Wait until a film is so, or until it never will be. */
  private async until(film: HTMLVideoElement, so: () => boolean): Promise<void> {
    const lost = () => {
      if (film.error || !this.svg.contains(film)) return true;
      if (film.hasAttribute('src') || film.srcObject) return false;
      // A film that has a choice of files does not say that none could be read. The files do.
      return [...film.querySelectorAll('source')].every((source) => this.broken.has(source));
    };
    // Some of these come once in the life of a film and others on every jump. Any one only means: look
    // again.
    const events = ['loadedmetadata', 'loadeddata', 'canplay', 'seeked', 'emptied', 'error'];
    while (!so() && !lost()) {
      await new Promise<void>((done) => {
        const heard = () => {
          for (const event of events) film.removeEventListener(event, heard, true);
          this.waiting.delete(heard);
          done();
        };
        this.waiting.add(heard);
        for (const event of events) film.addEventListener(event, heard, true);
      });
    }
  }
}
