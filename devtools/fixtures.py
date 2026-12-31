"""Generate original test tones with Windows FFmpeg."""
from pathlib import Path
import subprocess

root = Path(__file__).resolve().parent / "local"
titles = ["Björk - Jóga", "坂本龍一 - 戦場のメリークリスマス", "فيروز - نسم علينا الهوى",
          "Дельфин - Весна", "Sigur Rós - ( ) 🎧", "Cafe\u0301 - e\u0301te\u0301", "Test - & # + % ?"]


def tone(path, hz=440, seconds=0.5, *options):
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i",
                    f"sine=frequency={hz}:sample_rate=48000:duration={seconds}", *options, path], check=True)


if __name__ == "__main__":
    root.mkdir(exist_ok=True)
    for ext in ["flac", "mp3", "opus", "ogg", "wav", "aiff", "aac", "m4a"]:
        tone(root / ("tone." + ext))
    tone(root / "alac.m4a", 440, .5, "-c:a", "alac")
    tone(root / "surround.wav", 440, .5, "-ac", "6")
    tone(root / "auto.mp3", 330, 90)
    for i, song in enumerate(titles):
        artist, title = song.split(" - ")
        tone(root / f"{i}.flac", 880, 2, "-metadata", f"artist={artist}",
             "-metadata", f"title={title}", "-metadata", "album=Test")
