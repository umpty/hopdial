#!/usr/bin/env bash
set -euo pipefail

# Makes the pictures and sounds of the tests: grey that turns white for 80 ms each second, with a beep in the same 80 ms.
cd "$(dirname "$0")"
picture="color=gray:size=320x180:rate=25,drawbox=color=white:thickness=fill:enable='lt(mod(t,1),0.08)'"
sound="aevalsrc='0.5*sin(2*PI*1000*t)*lt(mod(t,1),0.08)':sample_rate=48000"
encode() {
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "$picture" -f lavfi -i "$sound" -t 12 "$@"
}
encode -c:v libx264 -preset slow -b:v 60k -g 25 -bf 2 -pix_fmt yuv420p -c:a mp2 -b:a 64k -f mpegts live.ts
encode -c:v libx264 -preset slow -b:v 60k -g 25 -bf 2 -pix_fmt yuv420p -c:a mp2 -b:a 64k \
  -vf "fps=50,interlace" -flags +ilme+ildct -f mpegts interlaced.ts
encode -c:v libx265 -x265-params log-level=error -b:v 60k -g 25 -pix_fmt yuv420p -c:a ac3 -b:a 96k -f mpegts hevc.ts
printf '1\n00:00:01,000 --> 00:00:11,000\nA line\n' > text.srt
ffmpeg -hide_banner -loglevel error -y -i live.ts -i text.srt -map 0 -map 0:a -map 1 -c copy -c:s srt \
  -metadata:s:a:0 language=nld -metadata:s:a:1 language=eng -metadata:s:s:0 language=nld film.mkv
rm text.srt
openssl enc -aes-128-cbc -K 000102030405060708090a0b0c0d0e0f -iv 00000000000000000000000000000001 -in live.ts -out locked.ts
ffmpeg -hide_banner -loglevel error -y -stream_loop 4 -i film.mkv -map 0 -c copy long.mkv
