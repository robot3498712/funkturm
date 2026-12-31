"""Check the continuous listener recording with an independent decoder."""
import array
import json
import subprocess
from fixtures import root

path = root / "listener.mp3"
stream = path.read_bytes()
offset = 0
gaps = []
while offset + 4 < len(stream):
    start = offset
    while offset + 4 < len(stream) and not (
        stream[offset:offset+2] == b"\xff\xfb" and stream[offset+2] & 0xfc == 0xb0
    ):
        offset += 1
    if offset != start and start:
        gaps.append(start / 24000)
    if offset + 4 < len(stream):
        offset += 626 + ((stream[offset+2] >> 1) & 1)
print("MP3 synchronization losses in seconds", gaps)
assert len(gaps) <= 2 and all(2 < t < 5 or 16 < t < 19 for t in gaps), gaps
info = json.loads(subprocess.check_output(["ffprobe", "-v", "error", "-show_streams", "-of", "json", path]))["streams"][0]
assert (info["codec_name"], info["sample_rate"], info["channels"], info["bit_rate"]) == ("mp3", "44100", 2, "192000")
audio = array.array("f", subprocess.check_output(["ffmpeg", "-v", "error", "-i", path, "-f", "f32le", "-"]))
for channel in [0, 1]:
    samples = audio[channel::2]
    sequence = []
    for i in range(0, len(samples)-44100, 44100):
        block = samples[i:i+44100]
        hz = sum(a < 0 <= b for a,b in zip(block, block[1:]))
        for tone in [330, 880]:
            if abs(hz-tone) < 10 and sequence[-1:] != [tone]:
                sequence.append(tone)
    assert sequence == [330, 880, 330], sequence
print("One continuous 192 kbps MP3, 44100 Hz stereo, auto -> DJ -> auto")
