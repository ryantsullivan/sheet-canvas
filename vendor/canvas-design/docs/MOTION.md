# Animated scenes

A scene is two files. The TSX file says what is on the frame. The timeline file beside it says when and
how things move. A drag on a timeline never touches code, and a changed word never touches timing.

`engine/crates/canvas-motion` reads, checks and writes the timeline file, and
[`src/motion/timeline.v1.schema.json`](../src/motion/timeline.v1.schema.json) is its schema.
`@canvas/design/motion` plays a scene in a page. Where the two files are kept, how long a scene lasts and
in what order scenes play belong to the canvas.

## The scene's code

```tsx
import { useValue } from '@motion';

export default function Days() {
  const days = useValue('total', '--days', 0);
  return (
    <g fontFamily="Inter">
      <rect width={1920} height={1080} fill="#f7f5f0" />
      <text data-dc-id="total" x={160} y={540} fontSize={120}>
        {Math.round(days)} days
      </text>
    </g>
  );
}
```

The default export is a React component that draws SVG, in the pixels of the frame. The player puts it in
an `<svg>` of the frame's size. HTML goes in a `<foreignObject>`, and a scene that has some can only be
rendered in a browser.

**The scene is drawn once, and the timeline then moves what it drew.** Most scenes know nothing of time.
One that draws something else at another time, such as a number that counts up, reads it from `@motion`,
and only the components that do are drawn again for each frame.

| From `@motion`                  | What it gives                                                                 |
| ------------------------------- | ----------------------------------------------------------------------------- |
| `useValue(id, name, otherwise)` | The value now of a property of the scene's own, such as `--days`, on a track. |
| `useTime()`                     | Seconds from the start of the scene.                                          |
| `useFrame()`                    | `width`, `height` and `length`, in seconds.                                   |
| `useKeyframes(keyframes)`       | The value now of keyframes that the code works out itself.                    |
| `at(keyframes, time)`           | Their value at any time, with the eases that every kit has.                   |
| `<Film>`                        | A film, as its track says. See [Films](#films).                               |
| `random(seed)`                  | A function that gives numbers from 0 to 1, the same ones on every render.     |

**A frame depends on nothing but the scene's files and the time.** The same frame can be asked for twice,
in any order and in several processes at once, so a scene does not use the clock, `Math.random`, timers,
the network, or state that it changes as it goes. A library may, for ids for example. In a render
the clock and `Math.random` then go by the time of the frame, timers never fire, and nothing reaches the
network.

An element with `data-fixed` stays where it is on the frame when the camera moves. Use it outside
anything else that has a transform, for a background or a caption, and on the `<foreignObject>` and not
on the HTML inside it.

A check can ask what a frame says: `Renderer::words` in canvas-motion gives the words that a frame shows, with
the place, the size, each color and the color behind them. It goes by the drawn frame and the one before
it, so it also says which words are on their way. Words that are faded out, cut or masked are left out,
and words under a shape are not told apart from the rest.

CSS animations, `<animate>` and films go by the time of the scene. An animated GIF runs on the clock, so
use a film instead.

## The timeline file

```json
{
  "version": 1,
  "tracks": {
    "title": {
      "enter": { "at": 0.2, "dur": 0.6, "preset": "rise" },
      "exit": { "at": 7.2, "dur": 0.4, "preset": "fade" }
    },
    "bar-access": {
      "x": [
        [2, 0],
        [4.5, 120, "out"]
      ]
    }
  },
  "camera": {
    "zoom": [
      [4, 1],
      [5.2, 1.4]
    ]
  }
}
```

| Field     | Required | What it is                                                                |
| --------- | -------- | ------------------------------------------------------------------------- |
| `version` | yes      | `1`. A file with a newer version is not opened, and never written over.   |
| `tracks`  | no       | How each element moves, by its id. An element with no track stands still. |
| `camera`  | no       | How the view moves. The whole frame, standing still, when missing.        |

The key of a track is the `data-dc-id` that the scene's source gives the element. It has to be written
there (the `pin` edit of `canvas-tsx` does that), because ids that are worked out from the place of an
element shift when something is added before it.

Times are seconds from the start of the scene, to the millisecond. Frame `n` shows the time `n / fps`,
worked out from the whole number each time and never added up, so 30 and 60 frames a second meet the
same keyframes. Two times less than half a millisecond apart are the same moment.

Fields that a version does not know are kept as they are. A file with the same field twice in one
place is not opened, since only one of them could be kept. A save writes one line for each entrance,
exit and property, so a drag is a change of one line. It writes times to the millisecond and values
to four decimals, except those of the scene's own properties (`--name`), which it writes in full.

### Tracks

| Field        | What it is                                                                                                           |
| ------------ | -------------------------------------------------------------------------------------------------------------------- |
| `enter`      | How it arrives. It is not on the frame before.                                                                       |
| `exit`       | How it leaves. It is not on the frame after.                                                                         |
| `origin`     | The point it scales and turns around, as parts of its box from the top left. `[0.5, 0.5]`, the centre, when missing. |
| `film`       | The pieces of a film, for a `<Film>` (see [Films](#films)).                                                          |
| any property | Its keyframes (see [Keyframes](#keyframes)).                                                                         |

`enter` and `exit` have the same fields:

| Field     | Required | What it is                                                                                              |
| --------- | -------- | ------------------------------------------------------------------------------------------------------- |
| `at`      | yes      | When it starts.                                                                                         |
| `dur`     | yes      | How long it takes.                                                                                      |
| `preset`  | no       | What it does. `fade` when missing.                                                                      |
| `ease`    | no       | `out` for an entrance and `in` for an exit when missing.                                                |
| `stagger` | no       | For an element drawn in a loop: how much later each copy starts than the one before it. 0 when missing. |

These presets are in every kit, and a kit can add its own. The name says which way the element moves,
when it arrives and when it leaves.

| Preset                      | What it does                                                                     |
| --------------------------- | -------------------------------------------------------------------------------- |
| `cut`                       | Nothing moves. It is there from `at`, or gone at `at` + `dur`.                   |
| `fade`                      | Fades.                                                                           |
| `rise`, `drop`              | Fades while it moves up or down by a twenty-fifth of the frame's height.         |
| `slide-left`, `slide-right` | Fades while it moves left or right by the same distance.                         |
| `scale`                     | Fades while it grows from four fifths of its size, or shrinks to it.             |
| `grow-up`, `grow-right`     | Grows from nothing, from its bottom or left edge unless `origin` says otherwise. |
| `draw`                      | Its lines draw themselves.                                                       |

### Keyframes

A list of `[at, value]` or `[at, value, ease]`, in time order. The ease says how the value gets there
from the keyframe before, and is `in-out` when missing. Before the first keyframe the property has the
first value, and after the last it has the last. To jump, use `hold`.

| Property         | What it is                                                                               |
| ---------------- | ---------------------------------------------------------------------------------------- |
| `x`, `y`         | How far it is from its place in the scene, in the scene's pixels.                        |
| `scale`          | Its size, where 1 is as drawn. `scaleX` and `scaleY` stretch it one way.                 |
| `rotate`         | Degrees, clockwise.                                                                      |
| `opacity`        | From 0 to 1, times its own.                                                              |
| `draw`           | How much of its lines is drawn, from 0 to 1.                                             |
| `blur`           | The radius, in the scene's pixels, up to 1,000.                                          |
| `fill`, `stroke` | A colour, as `#336699`.                                                                  |
| `--name`         | A property of the scene's own, a number or a text, which the scene reads and draws with. |

A property and an entrance or exit can run at the same time: offsets add up, and sizes and opacities
multiply. A text jumps from one value to the next unless both are colours.

An ease is `linear`, `in`, `out`, `in-out`, `back` (goes a little too far and comes back), `hold` (stays
until the time of the keyframe), a name the kit adds, or the four numbers of a cubic Bézier curve as in
CSS.

### Films

```tsx
<Film data-dc-id="desk" x={160} y={90} width={960} height={540} />
```

The code says where a film is on the frame, and its track says what plays there:

```json
"desk": {
  "film": [
    { "src": "media/desk.mp4", "at": 0.5, "in": 2, "out": 4.5 },
    { "src": "media/desk.mp4", "at": 3, "in": 6, "out": 8, "muted": true }
  ]
}
```

| Field       | Required | What it is                                                               |
| ----------- | -------- | ------------------------------------------------------------------------ |
| `src`       | yes      | The file, by its path in the clip.                                       |
| `at`        | yes      | When the piece starts on the frame.                                      |
| `in`, `out` | `out`    | The part of the file that plays, in seconds. `in` is 0 when missing.     |
| `gain`      | no       | Decibels that its sound is louder or softer. The canvas mixes the sound. |
| `muted`     | no       | `true` leaves its sound out.                                             |

Pieces are in time order and do not overlap. A trim or a split changes only them, and never the file.
Outside its pieces a film shows nothing. A file that ends before `out` stays on its last frame.

At the time `t` a piece shows the last frame of the file that starts at or before `in + t - at`, to within a
millisecond, whatever the frame rates of the two are.

`fit` is `cover` when missing, which loses what does not fit the box, or `contain`. With `cover`, `align` says
which part shows: `start` for the left or the top, `end` for the right or the bottom, or the `middle`. Other attributes go to the
SVG element that holds the film.

A page plays the file, from the address that `films.address` of `playScene` gives. A render needs no
browser for it: `Ffmpeg::footage` has the machine's ffmpeg write the frames that are needed to a folder,
before the scene is drawn, and both render paths read them there. So a render shows every format that ffmpeg
reads, see-through parts included. Films made for bright (HDR) screens get the colours of an ordinary one.

### Camera

`x` and `y` are the point of the scene in the middle of the frame, `zoom` is 1 for the scene as drawn (from 0.01 to 1,000),
and `rotate` turns the view in degrees. Each is a list of keyframes.
