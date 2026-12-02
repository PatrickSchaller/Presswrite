"""Evaluate Presswrite on the same audio. Requires macOS and a built app."""
import argparse
import os
import pathlib
import re
import subprocess
import tempfile
import time
import wave

ROOT = pathlib.Path(__file__).resolve().parents[1]
APP = ROOT / "dist/Presswrite.app/Contents/MacOS/Presswrite"
SMALL = ROOT / ".build/deps/small.en.bin"
CASES = [
    ("message", "Samantha", "165", "Please send the revised budget to the design team before lunch.", None),
    ("correction", "Daniel", "170", "Schedule the review for Tuesday, actually, Thursday at noon.",
     "Schedule the review for Thursday at noon."),
    ("jargon", "Samantha", "175", "Do not merge the PostgreSQL migration until Priya checks the staging database.", None),
]

def words(text):
    return re.findall(r"[\w']+", text.casefold())

def edit_distance(reference, actual):
    row = list(range(len(actual) + 1))
    for i, expected in enumerate(reference, 1):
        new = [i]
        for j, found in enumerate(actual, 1):
            new.append(min(new[-1] + 1, row[j] + 1, row[j - 1] + (expected != found)))
        row = new
    return row[-1]

def evaluate(path, name, expected):
    with wave.open(str(path)) as wav:
        duration = wav.getnframes() / wav.getframerate()
    if duration == 0:
        raise RuntimeError(f"{path} contains no audio")
    env = os.environ.copy()
    if SMALL.is_file():
        env.setdefault("PRESSWRITE_SMALL_MODEL", str(SMALL))
    use_small = "PRESSWRITE_SMALL_MODEL" in env or (APP.parent.parent / "Resources/small.en.bin").is_file()
    for model in ("base", "small") if use_small else ("base",):
        start = time.monotonic()
        result = subprocess.run([APP, "--transcribe", path, model], capture_output=True, text=True, env=env)
        if result.returncode:
            raise RuntimeError(result.stderr or f"Transcription exited with {result.returncode}")
        actual = result.stdout.strip()
        reference = words(expected)
        edits = edit_distance(reference, words(actual))
        score = f"{edits}/{len(reference)} word edits" if reference else ("unexpected text" if actual else "empty transcript")
        print(f"{name:12} {model:5} {duration:5.1f}s audio  {time.monotonic() - start:5.1f}s cold  "
              f"{score}  {actual}", flush=True)
        if not expected and actual:
            raise RuntimeError("Silence produced text")

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jfk", type=pathlib.Path, help="optional whisper.cpp samples/jfk.wav")
    parser.add_argument("--fixtures", type=pathlib.Path, help="use existing message/correction/jargon WAV files")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        for name, voice, rate, spoken, edited in CASES:
            path = (args.fixtures or pathlib.Path(tmp)) / f"presswrite-{name}.wav"
            if args.fixtures is None:
                subprocess.run(["say", "-v", voice, "-r", rate, "-o", path, "--file-format=WAVE",
                                "--data-format=LEI16@16000", spoken], check=True)
            evaluate(path, name, edited or spoken)
        if args.jfk:
            evaluate(args.jfk, "JFK", "And so my fellow Americans ask not what your country can do for you "
                     "ask what you can do for your country")
        silence = pathlib.Path(tmp) / "silence.wav"
        with wave.open(str(silence), "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            wav.writeframes(bytes(32000))
        evaluate(silence, "silence", "")

if __name__ == "__main__":
    main()
