"""Writes a 31 s beat of our own to try reels with music: beat.py <out.wav>

Mono at 44.1 kHz, the kind of file that has to be converted. Drums only for
the first quarter, then bass and melody. 124 beats a minute.
"""
import array, math, random, sys, wave

RATE, BEAT, BARS = 44100, 60 / 124, 16
total = int(RATE * BEAT * 4 * BARS)
buf = [0.0] * total
random.seed(1)


def add(at, secs, f):
    start = int(at * RATE)
    for i in range(min(int(secs * RATE), total - start)):
        buf[start + i] += f(i / RATE)


for b in range(BARS * 4):
    t = b * BEAT
    add(t, 0.35, lambda x: 0.8 * math.sin(2 * math.pi * (45 * x + 6 * (1 - math.exp(-x * 30)))) * math.exp(-x * 9))
    if b % 2:
        add(t, 0.2, lambda x: 0.35 * random.uniform(-1, 1) * math.exp(-x * 18))
    for k in range(4):
        add(t + k * BEAT / 4, 0.05, lambda x: 0.12 * random.uniform(-1, 1) * math.exp(-x * 70))
    if b >= BARS:
        bass = [55, 55, 65.4, 49][b // 4 % 4]
        lead = bass * 8 * [1, 1.2, 1.5, 2][b % 4]
        for k in (1, 2, 3):
            add(t + k * BEAT / 4, 0.12, lambda x: 0.22 * sum(math.sin(2 * math.pi * bass * h * x) / h for h in (1, 2, 3, 4)) * math.exp(-x * 8))
        add(t + BEAT / 2, 0.4, lambda x: 0.13 * (math.sin(2 * math.pi * lead * x) + 0.4 * math.sin(4 * math.pi * lead * x)) * math.exp(-x * 6))

with wave.open(sys.argv[1], "wb") as w:
    w.setnchannels(1)
    w.setsampwidth(2)
    w.setframerate(RATE)
    w.writeframes(array.array("h", [int(max(-1, min(1, v * 0.85)) * 32000) for v in buf]).tobytes())
