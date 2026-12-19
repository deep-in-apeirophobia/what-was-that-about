#!/usr/bin/env bash
# Regenerates the Opus fixtures and their reference decodes. Needs ffmpeg with libopus and libvpx.
# Each NAME.ext has a NAME.ref.flac: libopus's own decode, mixed to mono and resampled to 16 kHz
# by ffmpeg, padded with silence where the audio starts late or has a gap.
set -euo pipefail
cd "$(dirname "$0")"
ff() { ffmpeg -nostdin -hide_banner -loglevel error -y -fflags +bitexact "$@"; }

# A speech-like test signal: a gliding voiced tone with harmonics, a syllable-rate envelope and a
# little noise. Stereo channels differ so a wrong downmix shows.
voice() { # rate channels seconds
  local l='(0.25*sin(2*PI*(140+40*sin(2*PI*0.9*t))*t)+0.12*sin(2*PI*(420+90*sin(2*PI*0.9*t))*t)+0.06*sin(2*PI*2300*t))*(0.55+0.45*sin(2*PI*4*t))'
  local r='(0.2*sin(2*PI*(210+30*sin(2*PI*1.3*t))*t)+0.08*sin(2*PI*1700*t))*(0.5+0.5*sin(2*PI*3*t+1))'
  local expr="$l"
  [ "$2" = 2 ] && expr="$l|$r"
  [ "$2" = 6 ] && expr="$l|$r|0.3*$l|0.2*sin(2*PI*60*t)|0.5*$r|0.5*$l"
  echo "aevalsrc=exprs='$expr':s=$1:d=$3"
}
ref() { # input output [extra filters]
  ff -c:a libopus -i "$1" -vn -af "aresample=async=1:first_pts=0${3:+,$3}" -ac 1 -ar 16000 -sample_fmt s16 "$2"
}

# Opus in WebM with a VP8 video track, stereo, 48 kHz (BigBlueButton webcams.webm).
ff -f lavfi -i "$(voice 48000 2 1)" -f lavfi -i "testsrc=s=32x32:r=5:d=1" \
  -c:a libopus -b:a 48k -c:v libvpx -b:v 20k -shortest stereo-vp8.webm
ref stereo-vp8.webm stereo-vp8.ref.flac

# Opus in Ogg, mono from a 16 kHz source, SILK (speech) mode with 60 ms frames.
ff -f lavfi -i "$(voice 16000 1 1)" -c:a libopus -b:a 16k -application voip -frame_duration 60 mono-16k.opus
ref mono-16k.opus mono-16k.ref.flac

# Opus in Ogg, stereo from a 44.1 kHz source, CELT with 10 ms frames.
ff -f lavfi -i "$(voice 44100 2 1)" -c:a libopus -b:a 64k -application audio -frame_duration 10 stereo-44k.ogg
ref stereo-44k.ogg stereo-44k.ref.flac

# 5.1 Opus in Ogg (channel mapping family 1, four streams, two coupled).
ff -f lavfi -i "$(voice 48000 6 0.5)" -c:a libopus -b:a 96k -mapping_family 1 surround.opus
# ffmpeg's 5.1 downmix weights the channels; the app averages them, so the reference does too.
ref surround.opus surround.ref.flac "pan=mono|c0=0.1667*c0+0.1667*c1+0.1667*c2+0.1667*c3+0.1667*c4+0.1667*c5"

# Opus in MP4 (dOps box, big-endian header).
ff -f lavfi -i "$(voice 48000 1 0.5)" -c:a libopus -b:a 32k mono.mp4
ref mono.mp4 mono.ref.flac

# WebM where the audio starts 0.4 s after the video and has a 0.3 s hole at about 0.9 s (a muted
# microphone in a BigBlueButton recording). The hole is made by moving the timestamps of the
# later packets of an encoded stream; late-gap-source.opus is that stream without the hole.
tmp=$(mktemp -d)
ff -f lavfi -i "$(voice 48000 1 1)" -c:a libopus -b:a 32k late-gap-source.opus
ff -f lavfi -i "testsrc=s=32x32:r=5:d=1.8" -c:v libvpx -b:v 20k "$tmp/v.webm"
ff -i "$tmp/v.webm" -itsoffset 0.4 -i late-gap-source.opus -map 0:v -map 1:a -c copy \
  -bsf:a "setts=ts='if(gte(PTS,0.9/TB),PTS+0.3/TB,PTS)'" late-gap.webm
ref late-gap.webm late-gap.ref.flac
rm -r "$tmp"
