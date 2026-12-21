"""Варианты реплики drivers с ударением дрА́йверы: пользователь выбирает на слух."""
import os, sys, numpy as np, soundfile as sf, torch, librosa, difflib
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gen_lines as g
from faster_whisper import WhisperModel
from qwen_tts import Qwen3TTSModel

OUT = os.path.join(g.HERE, "stress")
# заглавная ударная гласная: модель держит ударение (знак ́ и «+» она читает вслух)
VARIANTS = {
    "1": ("Если нужны свои дрАйверы, добавь их здесь. А если нет, просто жми дальше.", 11),
    "2": ("Если нужны свои дрАйверы, добавь их здесь. А если нет, просто жми дальше.", 23),
    "3": ("Есть что-то своё для железа? Добавь здесь. А если нет, просто жми дальше.", 11),
}
tts = Qwen3TTSModel.from_pretrained("Qwen/Qwen3-TTS-12Hz-1.7B-Base", device_map="cuda:0",
                                    dtype=torch.float16, attn_implementation="sdpa")
prompt = tts.create_voice_clone_prompt(ref_audio=os.path.join(g.HERE, "cand_a.wav"), ref_text=g.REF_TEXT)
asr = WhisperModel("large-v3-turbo", device="cpu", compute_type="int8")
wavs = []
for text, seed in VARIANTS.values():
    torch.manual_seed(seed)
    w, sr = tts.generate_voice_clone(text=[text], language="Russian", voice_clone_prompt=prompt)
    wavs.append(w[0])
gap = np.zeros(int(sr * 1.3), dtype=np.float32)
allw = []
for k, w in zip(VARIANTS, wavs):
    w = g.trim(np.asarray(w, dtype=np.float32), sr)
    w = w / max(1e-6, np.abs(w).max()) * 0.89
    hyp = " ".join(s.text for s in asr.transcribe(librosa.resample(w, orig_sr=sr, target_sr=16000), language="ru")[0])
    sim = difflib.SequenceMatcher(None, g.letters(VARIANTS[k][0]), g.letters(hyp)).ratio()
    print(f"{k}: sim {sim:.2f} {len(w)/sr:.1f}s |{hyp}", flush=True)
    sf.write(os.path.join(OUT, f"drivers_{k}.wav"), w, sr, subtype="PCM_16")
    allw += [w, gap]
sf.write(os.path.join(OUT, "drivers_all_1-2-3.wav"), np.concatenate(allw), sr, subtype="PCM_16")
