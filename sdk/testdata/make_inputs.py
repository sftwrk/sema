import sys
from PIL import Image, ImageDraw
# 1) An image with printed text (for OCR) + a simple scene (for caption).
img = Image.new("RGB", (384, 128), "white")
d = ImageDraw.Draw(img)
d.text((12, 40), "HELLO SEMA", fill="black")
d.rectangle([12, 90, 120, 118], outline="red", width=3)  # a red box -> caption cue
img.save("sdk/testdata/text.png")
print("wrote sdk/testdata/text.png")

# 2) A short WAV of a sine sweep (STT will likely transcribe nothing meaningful
#    from a tone; we also make a spoken clip via TTS below to feed back to STT).
import numpy as np, soundfile as sf
sr = 16000
t = np.linspace(0, 1.0, sr, endpoint=False)
tone = 0.2 * np.sin(2 * np.pi * 220 * t)
sf.write("sdk/testdata/tone.wav", tone.astype("float32"), sr)
print("wrote sdk/testdata/tone.wav")
