#!/bin/sh
# Makes the recordings in this folder with ffmpeg: a 1 kHz beep of 0.3 seconds, half a second in.
set -eu
cd "$(dirname "$0")"
run() { ffmpeg -nostdin -v error -y "$@"; }
exact="-fflags +bitexact -flags:a +bitexact -map_metadata -1"
beep="aevalsrc=0.5*sin(2*PI*1000*t)*between(t\,0.5\,0.8):d=1:s"
picture="color=c=gray:s=64x64:r=10:d=1.3"
run -f lavfi -i "$beep=48000" $exact -ac 1 beep.wav
run -f lavfi -i "$beep=44100" $exact -ac 1 beep-44.wav
run -i beep-44.wav $exact beep.flac
run -i beep-44.wav $exact -b:a 64k beep.mp3
run -i beep-44.wav $exact -b:a 64k beep.m4a
run -i beep-44.wav $exact -c:a libvorbis -q:a 2 beep.ogg
run -i beep.wav $exact -c:a libopus -b:a 48k beep.opus
run -i beep.wav $exact -c:a libopus -b:a 48k beep.webm
run -f lavfi -i "$picture" -i beep-44.wav $exact -c:v mpeg4 -b:a 64k -shortest video.mp4
run -f lavfi -i "$picture" -i beep.wav $exact -c:v mpeg4 -c:a pcm_s16le -shortest video.mov
run -f lavfi -i "$picture" -itsoffset 0.3 -i beep-44.wav $exact -c:v mpeg4 -b:a 64k late.mp4
run -f lavfi -i "$picture" -itsoffset 0.3 -i beep.wav $exact -c:v libvpx-vp9 -c:a libopus late.webm
run -f lavfi -i "$picture" $exact -c:v mpeg4 silent.mp4
run -i beep.wav $exact -af "pan=5.1|FC=c0" surround.flac
# In pieces, as a recorder writes it.
run -i video.mp4 $exact -c copy -movflags +delay_moov -frag_duration 100000 pieces.mp4
# A piece of a broadcast that began five minutes earlier.
run -i beep-44.wav $exact -c:a libvorbis -q:a 2 -output_ts_offset 300 stream.ogg
# The same video, with an edit list that plays 0.3 seconds from 0.4 seconds on: the first field is in
# thousandths of a second, and the second in samples, after the 1,024 that the encoder puts in front.
python3 - <<'PY'
data = bytearray(open('video.mp4', 'rb').read())
at = data.rindex(b'elst')
data[at + 12:at + 20] = (300).to_bytes(4, 'big') + (1024 + 17640).to_bytes(4, 'big')
open('trimmed.mp4', 'wb').write(data)
PY
