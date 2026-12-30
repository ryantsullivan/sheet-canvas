# The sound of a clip

A clip does not store its sound. It lists cues: a piece of music, an effect as a number lands, a
narration, the sound of a video. `engine/crates/canvas-sound` turns the list into one mixed track that
is exactly as long as the clip's frames. Where the list is kept belongs to the canvas.

```json
[
  { "id": "bed", "kind": "music", "preset": "warm", "tempo": 90, "key": "D major" },
  { "id": "voice", "kind": "narration", "src": "media/take-2.wav", "scene": "the-wait", "at": 0.5 },
  { "id": "lands", "kind": "effect", "preset": "tick", "scene": "the-wait", "element": "number" },
  {
    "id": "film",
    "kind": "media",
    "src": "media/desk.mp4",
    "scene": "the-ask",
    "in": 2,
    "out": 6.5
  }
]
```

## Cues

| Field               | Required | What it is                                                                                                                                                                                  |
| ------------------- | -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `id`                | yes      | Names the cue.                                                                                                                                                                              |
| `kind`              | yes      | `music`, `effect`, `narration` or `media`, which is the sound of a video or another recording.                                                                                              |
| `muted`             | no       | `true` leaves it out.                                                                                                                                                                       |
| `scene`             | no       | The scene that `at` counts from. The start of the clip when missing. A cue in a hidden scene is left out.                                                                                   |
| `element`, `event`  | no       | An element of that scene that `at` counts from, and what happens to it: `enter` (starts to arrive), `landed` (has arrived, when missing), `exit` (starts to leave) or `gone` (has left).    |
| `at`                | no       | When it starts, in seconds. 0 when missing. Below 0, down to -60, is earlier than the scene or the element.                                                                                 |
| `seconds`           | no       | How long it sounds. When missing, music plays to the end of the clip, a recording to its own end, and an effect for as long as it rings.                                                    |
| `gain`              | no       | Decibels louder or softer than its kind usually is, from -60 to 12.                                                                                                                         |
| `fadeIn`, `fadeOut` | no       | Seconds. Music fades out for 2 seconds when missing.                                                                                                                                        |
| `duck`              | no       | For music and media: the decibels it goes down while someone speaks. Music makes way for narration and media, by 12 when missing. Media makes way for narration only, and not when missing. |

Times are to the millisecond. Music and effects are made from code, with no file:

| Field    | For           | What it is                                                                                                            |
| -------- | ------------- | --------------------------------------------------------------------------------------------------------------------- |
| `preset` | music, effect | Music: `warm` (when missing), `bright`, `calm` or `drive`. Effects: `tick`, `pop`, `chime`, `thud`, `whoosh`, `rise`. |
| `tempo`  | music         | Beats a minute, from 40 to 220. The preset's own when missing.                                                        |
| `key`    | music         | Such as `C`, `F#`, `Bb major` or `A minor`. The preset's own when missing.                                            |
| `seed`   | music         | A whole number. Another one is another tune in the same style. 0 when missing.                                        |

`seconds` stretches a `whoosh` or a `rise`, and cuts the other effects short. A `rise` ends at the
moment it builds up to, so start it that much earlier: `"seconds": 2, "at": -2`. Music ends on its home
chord, and the start of a piece stays the same when the clip gets longer.

Narration and media play a file:

| Field | Required | What it is                                                                                    |
| ----- | -------- | --------------------------------------------------------------------------------------------- |
| `src` | yes      | The file, by its path in the clip's folder.                                                   |
| `in`  | no       | Where in the file it starts, in seconds. 0 when missing.                                      |
| `out` | no       | Where in the file it ends. A trim or a split changes only `in` and `out`, and never the file. |

It reads WAV, MP3, AAC, ALAC, FLAC, Vorbis and Opus, by themselves or in an MP4, MOV, M4A, WebM,
Matroska or Ogg file, up to 20 minutes long. AAC has to be AAC-LC, and AAC and Opus mono or stereo. It does not need ffmpeg. The silence that encoders put in
front is taken out, a trim or a pause that an MP4 or MOV file lists is kept, and sound that starts later than its picture stays there, so a video's sound is
within a millisecond of its frames.

A cue that cannot be played is left out of the mix, and `Mix::problems` says why in a sentence. The rest
of the clip still sounds.

## The mix

- **On time.** The track has 48,000 samples a second. Frame `n` starts on sample
  `floor((n * 48000 + floor(fps / 2)) / fps)`, worked out from the whole number each time. A scene's cues count from
  the frame the scene starts on, so a sound stays with its picture at every frame rate.
- **The same each time.** A mix depends only on the cues, the files and the timing. Music, effects and
  the mix itself are the same to the last bit on every machine, and a test holds them to it.
- **Levels.** Narration is brought to -16 LUFS, media to -18 and music to -20, as ITU-R BS.1770 measures
  loudness, and `gain` counts from there. A quiet video is turned up by no more than 6 decibels in all, so that its room stays quiet. A
  recording is measured whole, so the parts of one take keep their levels.
- **Loudness.** All but the effects is then brought to -16 LUFS, though never up by more than 4 decibels. When every sound but the effects is turned
  down, the mix stays down by as much as the loudest of them. Effects have a level of their own, whatever
  else sounds.
- **Peaks.** Nothing goes over -1.5 decibels, between samples too. That leaves room for an encoder.
- **Parts.** `Track::part` cuts a scene or a range of frames out of the mix, so it sounds just as it does
  in the clip.

`Track::to_wav` is a 16-bit stereo WAV file, or there is no track when nothing sounds. Give the file to
the encoder as one input for the whole video. Never encode sound in pieces to join later, because
encoders put silence in front of each piece.

A clip longer than 20 minutes has no sound.
