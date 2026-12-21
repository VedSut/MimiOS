"""Голос Mimi: варианты через Qwen3-TTS VoiceDesign. Пишет cand_*.wav рядом со скриптом."""
import os, sys, time
import numpy as np, soundfile as sf, torch
os.add_dll_directory(os.path.join(os.path.dirname(torch.__file__), "lib"))
from qwen_tts import Qwen3TTSModel

HERE = os.path.dirname(os.path.abspath(__file__))
TEXT = ("Привет-привет! Я Мими, и сегодня я помогу тебе поставить систему. "
        "Не переживай, это совсем быстро. Я буду рядом на каждом шаге, договорились?")
INSTRUCTS = {
    "a": "Молодая девушка лет 18, милый звонкий голос, говорит по-русски игриво и дружелюбно, "
         "с лёгкой улыбкой в голосе, как персонаж аниме, живая интонация, средний темп.",
    "b": "Cute young female voice, around 17, native Russian speaker, soft and slightly shy but warm, "
         "gentle breathy timbre, playful rising intonation, like a friendly anime mascot.",
    "c": "Energetic cheerful girl, about 19, native Russian pronunciation, bright high-pitched voice, "
         "confident and a bit cheeky, fast lively pace, sounds like she is smiling, cartoon character energy.",
}
model = Qwen3TTSModel.from_pretrained("Qwen/Qwen3-TTS-12Hz-1.7B-VoiceDesign",
                                      device_map="cuda:0", dtype=torch.float16, attn_implementation="sdpa")
for key, ins in INSTRUCTS.items():
    torch.manual_seed(42)
    t = time.time()
    wavs, sr = model.generate_voice_design(text=TEXT, language="Russian", instruct=ins)
    w = np.asarray(wavs[0], dtype=np.float32)
    print(key, f"{len(w)/sr:.1f}s in {time.time()-t:.1f}s peak {np.abs(w).max():.2f}", flush=True)
    sf.write(os.path.join(HERE, f"cand_{key}.wav"), w, sr)
