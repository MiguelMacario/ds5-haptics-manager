#!/usr/bin/env bash
# encode.sh IN.wav OUT.ogg [LUFS]: stereo Ogg at one loudness, by default the one of `connected.ogg`.
set -euo pipefail
target=${3:--16.6}
both='pan=stereo|c0=c0|c1=c0'
now=$(ffmpeg -hide_banner -nostats -i "$1" -af "$both,ebur128" -f null - 2>&1 | awk '$1=="I:"{v=$2} END{print v}')
gain=$(awk -v t="$target" -v n="$now" 'BEGIN{printf "%.2f", t-n}')
ffmpeg -hide_banner -loglevel error -y -i "$1" -af "$both,volume=${gain}dB" -ar 48000 -map_metadata -1 \
       -fflags +bitexact -flags:a +bitexact -c:a libvorbis -q:a 6 "$2"
ffmpeg -hide_banner -nostats -i "$2" -af ebur128=peak=true -f null - 2>&1 |
    awk '$1=="I:"{i=$2} $1=="Peak:"{p=$2} END{print i" LUFS, pico "p" dB"; if (p > -1) {print "pico alto demais: vai distorcer" > "/dev/stderr"; exit 1}}'
