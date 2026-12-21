"""Реплики Mimi для установщика: голос A (cand_a.wav) клонируется моделью Qwen3-TTS Base.
Каждая реплика проверяется Whisper'ом, пишется в installer/assets/voice/<key>.wav (PCM16, 24 кГц).
Запуск из venv YaxCode/tts:  python gen_lines.py [key ...]"""
import os, sys, re, json, difflib, time
import numpy as np, soundfile as sf, torch, librosa
os.add_dll_directory(os.path.join(os.path.dirname(torch.__file__), "lib"))
from faster_whisper import WhisperModel
from qwen_tts import Qwen3TTSModel

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(os.path.dirname(HERE), "installer", "assets", "voice")
REF_TEXT = ("Привет-привет! Я Мими, и сегодня я помогу тебе поставить систему. "
            "Не переживай, это совсем быстро. Я буду рядом на каждом шаге, договорились?")
# --os: системные звуки и реплики питомца (apps/mimi/sounds), иначе — установщик
OS = "--os" in sys.argv
if OS:
    sys.argv.remove("--os")
    OUT = os.path.join(os.path.dirname(HERE), "apps", "mimi", "sounds")
    LINES = json.load(open(os.path.join(HERE, "os_lines.json"), encoding="utf-8"))
else:
    LINES = json.load(open(os.path.join(HERE, "lines.json"), encoding="utf-8"))


def letters(s):
    return re.sub(r"[^а-яё]", "", s.lower().replace("ё", "е"))


def trim(w, sr, pad=0.05):
    fr = int(sr * 0.02)
    rms = np.array([np.sqrt(np.mean(w[i:i + fr] ** 2)) for i in range(0, len(w) - fr, fr)])
    on = np.where(rms > max(0.008, rms.max() * 0.06))[0]
    return w[max(0, on[0] * fr - int(pad * sr)):min(len(w), (on[-1] + 1) * fr + int(pad * sr))]


def main(keys):
    os.makedirs(OUT, exist_ok=True)
    tts = Qwen3TTSModel.from_pretrained("Qwen/Qwen3-TTS-12Hz-1.7B-Base", device_map="cuda:0",
                                        dtype=torch.float16, attn_implementation="sdpa")
    prompt = tts.create_voice_clone_prompt(ref_audio=os.path.join(HERE, "cand_a.wav"), ref_text=REF_TEXT)
    asr = WhisperModel("large-v3-turbo", device="cpu", compute_type="int8")
    todo = [k for k in LINES if not keys or k in keys]
    for attempt in range(4):
        if not todo:
            break
        torch.manual_seed(1000 * attempt + 11)
        t = time.time()
        wavs, sr = tts.generate_voice_clone(text=[LINES[k] for k in todo], language="Russian",
                                            voice_clone_prompt=prompt)
        print(f"synth {len(todo)} lines in {time.time() - t:.0f}s (attempt {attempt})", flush=True)
        bad = []
        for k, w in zip(todo, wavs):
            w = trim(np.asarray(w, dtype=np.float32), sr)
            hyp = " ".join(s.text for s in asr.transcribe(librosa.resample(w, orig_sr=sr, target_sr=16000),
                                                           language="ru", beam_size=5)[0])
            sim = difflib.SequenceMatcher(None, letters(LINES[k]), letters(hyp)).ratio()
            per = len(w) / sr / max(1, len(letters(LINES[k])))
            short = len(letters(LINES[k])) <= 4
            ok = (sim >= 0.8 or (short and sim >= 0.5)) and 0.04 < per < (0.4 if short else 0.13)
            print(f"  {k:10s} {'ok ' if ok else 'BAD'} sim {sim:.2f} {len(w)/sr:.1f}s | {hyp.strip()}", flush=True)
            if ok or attempt == 3:
                # тихо, как системные звуки: RMS −24 dBFS (ОС) / −22 dBFS (установщик), пик не выше 0.89
                rms = float(np.sqrt(np.mean(w * w))) or 1e-6
                w = w * min(10 ** ((-24 if OS else -22) / 20) / rms, 0.89 / max(1e-6, float(np.abs(w).max())))
                sf.write(os.path.join(OUT, f"{k}.wav"), w, sr, subtype="PCM_16")
            else:
                bad.append(k)
        todo = bad


if __name__ == "__main__":
    main(sys.argv[1:])
