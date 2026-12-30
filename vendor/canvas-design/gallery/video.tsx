import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import '../src/styles/index.css';
import { Button, EmbeddedVideo, type EmbedVideo } from '../src';

const file = (type: string, version: string, name: string) => ({
  type,
  src: `clips/day-one/published/${version}/${name}`,
  url: `/api/motion/${version}/${name}`,
  bytes: 1000,
});

const published = (view: string, newer?: string): EmbedVideo => ({
  view,
  ...(newer ? { newer: { view: newer, title: 'Version 2' } } : {}),
  seconds: 2,
  width: 320,
  height: 180,
  sound: false,
  files: [file('video/mp4', view, 'clip.mp4'), file('video/webm', view, 'clip.webm')],
  poster: file('image/svg+xml', view, 'poster.svg'),
  captions: [
    { language: 'da', label: 'Dansk', file: file('text/vtt', view, 'da.vtt') },
    { language: 'en', label: 'English', file: file('text/vtt', view, 'en.vtt') },
  ],
  transcript: 'Fifteen days.\nDay one.',
});

/** For the tests: a clip on its first version, with a second one to go on to. */
function Page() {
  const [view, setView] = useState('v1');
  const [playing, setPlaying] = useState(false);
  const [offline, setOffline] = useState(false);
  return (
    <main style={{ padding: 40, width: 480 }}>
      <h1>A clip in a doc</h1>
      <EmbeddedVideo
        title="Access on day one"
        video={published(view, view === 'v1' ? 'v2' : undefined)}
        onUpdate={(view) => !offline && setView(view)}
        playing={playing}
        transcript
      />
      <Button onClick={() => setPlaying(!playing)}>Show the slide</Button>
      <Button onClick={() => setOffline(true)}>Go offline</Button>
      <Button onClick={() => setTimeout(() => setView('v2'), 300)}>Update as someone else</Button>
      <input aria-label="A note" />
    </main>
  );
}

createRoot(document.getElementById('root')!).render(<Page />);
