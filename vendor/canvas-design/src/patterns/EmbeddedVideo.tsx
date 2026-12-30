import { useEffect, useId, useMemo, useRef, useState, type CSSProperties } from 'react';
import clsx from 'clsx';
import { Button } from '../components/Button';
import { ChevronRight, ImageOff } from '../icons';
import { TooltipProvider } from '../components/Button';
import { PlayedVideo } from './VideoControls';

/** A file of an embed: a page loads `url`, and `src` is where it is in the project. */
export interface EmbedFile {
  type: string;
  src: string;
  url: string;
  bytes: number;
}

/** `video` in the engine's answer to `GET /api/embed`: one published version of a clip. */
export interface EmbedVideo {
  /** What the host stores in its reference to stay on this version. */
  view: string;
  /** The newest version, when it is not this one. */
  newer?: { view: string; title: string };
  seconds: number;
  width: number;
  height: number;
  sound: boolean;
  files: EmbedFile[];
  poster: EmbedFile;
  captions?: { language: string; label: string; file: EmbedFile }[];
  transcript?: string;
}

/** The captions to begin with: those in the language the reader likes best, or the first. */
function preferred(captions: NonNullable<EmbedVideo['captions']>): string | undefined {
  const short = (language: string) => language.toLowerCase().split('-')[0];
  for (const mine of navigator.languages) {
    const exact = captions.find((c) => c.language.toLowerCase() === mine.toLowerCase());
    const found = exact ?? captions.find((c) => short(c.language) === short(mine));
    if (found) return found.language;
  }
  return captions[0]?.language;
}

const calm = () => matchMedia('(prefers-reduced-motion: reduce)').matches;

/**
 * A published clip inside a doc, a slide or a design: its poster, and the video with captions once
 * someone plays it. It fills the width it is given and keeps the clip's shape.
 */
export function EmbeddedVideo({
  title,
  video,
  onUpdate,
  playing = false,
  transcript = false,
  className,
}: {
  title: string;
  video: EmbedVideo;
  /** Stores the view of the newer version. Without it, nothing is said of one. */
  onUpdate?: (view: string) => void;
  /**
   * Begins by itself, such as when its slide is shown. It waits for a press when the reader wants less
   * motion, and a browser may too.
   */
  playing?: boolean;
  /** Offers what is said as text under it. A slide has no room for that. */
  transcript?: boolean;
  className?: string;
}) {
  const player = useRef<HTMLVideoElement>(null);
  const play = useRef<HTMLButtonElement>(null);
  const label = useId();
  // Two clips both have a first version, so a clip is told from another by where its files are.
  const which = video.poster.url;
  // How many of its formats turned out not to play.
  const [tried, setTried] = useState({ which, formats: 0 });
  const formats = tried.which === which ? tried.formats : 0;
  const files = video.files.slice(formats);
  const captions = useMemo(() => video.captions ?? [], [video.captions]);
  const gone = files.length === 0;
  // What had the keyboard's place goes with a format, and what comes instead takes it.
  const hold = useRef(false);
  const again = useRef<HTMLButtonElement>(null);
  const keep = () => {
    hold.current ||= !!player.current?.parentElement?.contains(document.activeElement);
  };
  const giveUp = () => {
    keep();
    setTried({ which, formats: video.files.length });
  };
  const goOn = (at: HTMLVideoElement) => {
    keep();
    const broken = video.files.findIndex(
      ({ url }) => new URL(url, document.baseURI).href === at.currentSrc,
    );
    setTried({ which, formats: broken < 0 ? video.files.length : broken + 1 });
  };
  // Someone had begun to watch when a format broke or they tried again.
  const resume = useRef(false);
  useEffect(() => {
    const at = player.current;
    const going = resume.current;
    resume.current = false;
    if (!at) return;
    if (going || (playing && !calm())) void at.play().catch(() => {});
    else at.pause();
  }, [playing, which, formats]);
  useEffect(() => {
    if (hold.current) (play.current ?? again.current)?.focus();
    hold.current = false;
  }, [which, formats]);
  // The view that someone pressed the button for. The button goes once the clip shows it, which may be
  // much later or never, and by then they can be somewhere else.
  const wanted = useRef<string | null>(null);
  const figure = useRef<HTMLElement>(null);
  useEffect(() => {
    const at = document.activeElement;
    const lost = !at || at === document.body || !!figure.current?.contains(at);
    if (wanted.current === video.view && lost) (play.current ?? again.current)?.focus();
    wanted.current = null;
  }, [which, video.view]);
  return (
    <figure
      ref={figure}
      className={clsx('dc-video', className)}
      aria-labelledby={label}
      style={{ '--dc-video-shape': `${video.width} / ${video.height}` } as CSSProperties}
    >
      <figcaption id={label} className="dc-sr-only">
        {title}
      </figcaption>
      {gone ? (
        <div className="dc-video-gone">
          <img src={video.poster.url} alt="" />
          <p role="status">
            <ImageOff size={16} aria-hidden="true" />
            This clip cannot be played here.
          </p>
          <Button
            ref={again}
            size="sm"
            onClick={() => {
              resume.current = true;
              hold.current = true;
              setTried({ which, formats: 0 });
            }}
          >
            Try again
          </Button>
        </div>
      ) : (
        <TooltipProvider>
          <PlayedVideo
            key={`${which} ${formats}`}
            ref={play}
            video={player}
            seconds={video.seconds}
            sound={video.sound}
            captions={captions}
            language={preferred(captions)}
            playsInline
            preload="none"
            poster={video.poster.url}
            width={video.width}
            height={video.height}
            aria-label={title}
            onError={(e) => {
              // React also brings the errors of the sources here.
              if (e.target !== e.currentTarget) return;
              resume.current = true;
              goOn(e.currentTarget);
            }}
          >
            {files.map(({ url, type }, i) => (
              <source
                key={url}
                src={url}
                type={type}
                // Each source that does not play says so, and only the last one leaves nothing to try.
                onError={i === files.length - 1 ? giveUp : undefined}
              />
            ))}
            {captions.map(({ language, label, file }) => (
              <track
                key={language}
                kind="captions"
                src={file.url}
                srcLang={language}
                label={label}
              />
            ))}
          </PlayedVideo>
        </TooltipProvider>
      )}
      {video.newer && onUpdate && (
        <p className="dc-video-newer">
          <span>A newer version of this clip is available.</span>
          <Button
            size="sm"
            onClick={() => {
              wanted.current = video.newer!.view;
              onUpdate(video.newer!.view);
            }}
          >
            Update
          </Button>
        </p>
      )}
      {transcript && video.transcript && (
        <details className="dc-video-transcript">
          <summary>
            <ChevronRight size={14} aria-hidden="true" />
            Transcript
          </summary>
          <p>{video.transcript}</p>
        </details>
      )}
    </figure>
  );
}
