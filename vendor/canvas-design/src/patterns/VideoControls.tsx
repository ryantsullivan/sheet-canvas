import {
  forwardRef,
  useEffect,
  useRef,
  useState,
  type PointerEvent,
  type ReactNode,
  type RefObject,
  type VideoHTMLAttributes,
} from 'react';
import { IconButton } from '../components/Button';
import { Captions, Maximize, Minimize, Pause, Play, Volume2, VolumeX } from '../icons';

const clock = (seconds: number) => {
  const whole = Math.max(0, Math.floor(seconds));
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, '0')}`;
};
const wholeScreen = () => document.fullscreenElement;
/** How long the controls stay over a clip that plays, once the pointer rests. */
const REST = 2500;

type PhoneVideo = HTMLVideoElement & {
  webkitEnterFullscreen?: () => void;
  webkitSupportsFullscreen?: boolean;
};

interface Track {
  language: string;
  label: string;
}

/**
 * A video with controls of our own, so that it looks and reads the same in every browser. They lie over
 * its lower edge while it is paused, pointed at or used from the keyboard. `ref` is the play button.
 */
export const PlayedVideo = forwardRef<
  HTMLButtonElement,
  Omit<VideoHTMLAttributes<HTMLVideoElement>, 'controls'> & {
    video: RefObject<HTMLVideoElement | null>;
    seconds: number;
    sound: boolean;
    /** The languages of its `track` elements, in their order. */
    captions: Track[];
    /** The language to begin with. */
    language?: string;
    children: ReactNode;
  }
>(function PlayedVideo({ video, seconds, sound, captions, language, children, ...rest }, ref) {
  const frame = useRef<HTMLDivElement>(null);
  const [playing, setPlaying] = useState(false);
  const [begun, setBegun] = useState(false);
  const [at, setAt] = useState(0);
  const [end, setEnd] = useState(seconds);
  const [muted, setMuted] = useState(false);
  const [full, setFull] = useState(false);
  const [canFill, setCanFill] = useState(
    () => document.fullscreenEnabled || 'webkitEnterFullscreen' in HTMLVideoElement.prototype,
  );
  /** A pointer is over it and moves, or a finger has asked for the controls. */
  const [near, setNear] = useState(false);
  const woke = useRef(false);
  const [shown, setShown] = useState<string | null>(language ?? null);
  const [spoken, setSpoken] = useState('');
  const still = useRef<ReturnType<typeof setTimeout>>(undefined);

  // The time that a browser tells comes a few times a second, which is too rough for the bar.
  useEffect(() => {
    if (!playing) return;
    let next = requestAnimationFrame(function tick() {
      setAt(video.current?.currentTime ?? 0);
      next = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(next);
  }, [playing, video]);
  useEffect(() => {
    const change = () => setFull(!!frame.current && wholeScreen() === frame.current);
    document.addEventListener('fullscreenchange', change);
    return () => document.removeEventListener('fullscreenchange', change);
  }, []);
  useEffect(() => () => clearTimeout(still.current), []);
  // The captions are drawn here, above the controls, so the browser only reads them.
  useEffect(() => {
    const tracks = [...(video.current?.textTracks ?? [])];
    tracks.forEach((track, i) => {
      track.mode = captions[i]?.language === shown ? 'hidden' : 'disabled';
    });
    const track = tracks[captions.findIndex((one) => one.language === shown)];
    const say = () =>
      setSpoken(
        [...(track?.activeCues ?? [])]
          .map((cue) => (cue as VTTCue).getCueAsHTML().textContent ?? '')
          .join('\n'),
      );
    say();
    track?.addEventListener('cuechange', say);
    return () => track?.removeEventListener('cuechange', say);
  }, [captions, shown, video]);

  const toggle = () => {
    const it = video.current;
    if (!it) return;
    if (it.paused) void it.play().catch(() => {});
    else it.pause();
  };
  /** A phone may only let the video itself fill the screen, with the controls of the phone. */
  const fillAlone = () => {
    const it = video.current as PhoneVideo | null;
    const enter = () => {
      try {
        it?.webkitEnterFullscreen?.();
      } catch {
        // It stays where it is.
      }
    };
    if (!it || it.readyState >= HTMLMediaElement.HAVE_METADATA) return enter();
    // Before it knows its size it cannot, and playing it makes it load.
    it.addEventListener('loadedmetadata', enter, { once: true });
    void it.play().catch(() => {});
  };
  const fill = () => {
    if (!document.fullscreenEnabled) return fillAlone();
    void (full ? document.exitFullscreen() : frame.current!.requestFullscreen()).catch(() => {});
  };
  /** The controls stay for a while, and for as long as the pointer is on them. */
  const moved = (e: PointerEvent) => {
    const on = (e.target as Element).closest('.dc-video-bar');
    if (!on && e.pointerType === 'touch' && !near) return;
    setNear(true);
    clearTimeout(still.current);
    const lifted = e.pointerType === 'touch' && !e.buttons;
    if ((on && !lifted) || (e.pointerType === 'mouse' && e.buttons)) return;
    still.current = setTimeout(() => setNear(false), REST);
  };
  /** One language after another, and then none. */
  const nextCaptions = () => {
    const at = captions.findIndex((one) => one.language === shown);
    setShown(captions[at + 1]?.language ?? null);
  };
  const speaking = captions.find((one) => one.language === shown)?.label ?? 'off';
  const seek = (to: number) => {
    if (video.current) video.current.currentTime = to;
    setAt(to);
    setBegun(true);
  };
  return (
    <div
      ref={frame}
      className="dc-video-frame"
      data-begun={begun || undefined}
      data-playing={playing || undefined}
      data-near={near || undefined}
      onPointerDown={moved}
      onPointerMove={moved}
      onPointerUp={moved}
      onPointerCancel={moved}
      onPointerLeave={(e) => e.pointerType !== 'touch' && setNear(false)}
      // A press on the picture gives it the keys, and Space then does what the press did.
      tabIndex={-1}
      onKeyDown={(e) => {
        if (e.key !== ' ' || e.target !== e.currentTarget) return;
        e.preventDefault();
        if (!e.repeat) toggle();
      }}
    >
      {/* The button below does the same for the keyboard. */}
      <video
        {...rest}
        ref={video}
        muted={muted}
        onPointerDown={(e) => {
          // A finger first brings the controls back, as there is no pointer that rests over them.
          woke.current = e.pointerType === 'touch' && playing && !near;
          if (woke.current) setNear(true);
        }}
        onClick={() => (woke.current ? (woke.current = false) : toggle())}
        onPlay={() => {
          setPlaying(true);
          setBegun(true);
        }}
        onPause={() => setPlaying(false)}
        onEnded={() => setPlaying(false)}
        onLoadedMetadata={(e) => {
          const { webkitSupportsFullscreen } = e.currentTarget as PhoneVideo;
          if (!document.fullscreenEnabled && !webkitSupportsFullscreen) setCanFill(false);
        }}
        onTimeUpdate={(e) => setAt(e.currentTarget.currentTime)}
        onDurationChange={(e) => {
          const { duration } = e.currentTarget;
          if (Number.isFinite(duration)) setEnd(duration);
        }}
      >
        {children}
      </video>
      {spoken && (
        <p className="dc-video-caption" lang={shown ?? undefined}>
          <span>{spoken}</span>
        </p>
      )}
      {!begun && (
        <span className="dc-video-begin" aria-hidden="true">
          <Play size={24} />
        </span>
      )}
      <div className="dc-video-bar">
        <IconButton ref={ref} label={playing ? 'Pause' : 'Play'} onClick={toggle}>
          {playing ? <Pause size={16} aria-hidden="true" /> : <Play size={16} aria-hidden="true" />}
        </IconButton>
        <span className="dc-video-time">
          {clock(at)} / {clock(end)}
        </span>
        <input
          type="range"
          aria-label="Place in the clip"
          aria-valuetext={`${clock(at)} of ${clock(end)}`}
          min={0}
          max={end}
          step={0.01}
          value={Math.min(at, end)}
          style={{ ['--dc-done' as string]: `${end ? (Math.min(at, end) / end) * 100 : 0}%` }}
          onChange={(e) => seek(Number(e.target.value))}
          onKeyDown={(e) => {
            // A hundredth of a second is right for the pointer and far too little for a key.
            const by = { ArrowLeft: -1, ArrowDown: -1, ArrowRight: 1, ArrowUp: 1 }[e.key];
            if (!by) return;
            e.preventDefault();
            seek(Math.min(end, Math.max(0, at + by)));
          }}
        />
        {sound && (
          <IconButton label={muted ? 'Sound on' : 'Sound off'} onClick={() => setMuted(!muted)}>
            {muted ? (
              <VolumeX size={16} aria-hidden="true" />
            ) : (
              <Volume2 size={16} aria-hidden="true" />
            )}
          </IconButton>
        )}
        {captions.length > 1 && (
          // The browser's own list, since one of ours would open behind a clip that fills the screen.
          <select
            aria-label="Captions"
            value={shown ?? ''}
            onChange={(e) => setShown(e.target.value || null)}
          >
            <option value="">No captions</option>
            {captions.map(({ language, label }) => (
              <option key={language} value={language}>
                {label}
              </option>
            ))}
          </select>
        )}
        {captions.length > 1 && (
          // In place of the list where that has no room.
          <IconButton
            className="dc-video-next-captions"
            label={`Captions: ${speaking}`}
            onClick={nextCaptions}
          >
            <Captions size={16} aria-hidden="true" />
          </IconButton>
        )}
        {captions.length === 1 && (
          <IconButton
            label="Captions"
            pressed={shown !== null}
            onClick={() => setShown(shown === null ? captions[0]!.language : null)}
          >
            <Captions size={16} aria-hidden="true" />
          </IconButton>
        )}
        {canFill && (
          <IconButton label={full ? 'Leave full screen' : 'Full screen'} onClick={fill}>
            {full ? (
              <Minimize size={16} aria-hidden="true" />
            ) : (
              <Maximize size={16} aria-hidden="true" />
            )}
          </IconButton>
        )}
      </div>
    </div>
  );
});
