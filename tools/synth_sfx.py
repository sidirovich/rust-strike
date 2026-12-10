"""Synthesize placeholder SFX (CC0-free, agent-generated) into assets/weapon-sound.

Deterministic seeded noise bursts / thumps / clicks. These are PLACEHOLDERS
until the user supplies real content (MODERNIZATION.md phase 2 rule).
Run: python tools/synth_sfx.py
"""
import numpy as np
import wave
import os

SR = 22050
OUT = os.path.join(os.path.dirname(__file__), "..", "assets", "weapon-sound")


def write(name, samples):
    s = np.clip(samples, -1.0, 1.0)
    pcm = (s * 32767.0).astype("<i2")
    path = os.path.join(OUT, name + ".wav")
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SR)
        w.writeframes(pcm.tobytes())
    print("wrote", name, len(pcm) / SR, "s")


def env(n, a, d):
    t = np.arange(n) / SR
    e = np.minimum(t / max(a, 1e-4), 1.0) * np.exp(-t / max(d, 1e-4))
    return e


def noise(seed, n):
    rng = np.random.default_rng(seed)
    return rng.standard_normal(n)


def lowpass(x, k):
    y = np.zeros_like(x)
    acc = 0.0
    for i in range(len(x)):
        acc += (x[i] - acc) * k
        y[i] = acc
    return y


def step(seed, bright):
    n = int(SR * 0.09)
    x = noise(seed, n)
    x = lowpass(x, bright)
    # heel click + sole scuff
    e = env(n, 0.001, 0.022) + 0.5 * env(n, 0.004, 0.045)
    return x * e * 0.8


def thud(seed, dur, f):
    n = int(SR * dur)
    t = np.arange(n) / SR
    body = np.sin(2 * np.pi * f * t * np.exp(-t * 3.0))
    x = body * env(n, 0.002, dur * 0.35) + 0.25 * lowpass(noise(seed, n), 0.2) * env(n, 0.001, 0.03)
    return x * 0.9


def click(seed, dur, hp):
    n = int(SR * dur)
    x = noise(seed, n)
    x = x - lowpass(x, hp)
    return x * env(n, 0.0005, dur * 0.25) * 0.7


def tone(seed, dur, f0, f1, amp):
    n = int(SR * dur)
    t = np.arange(n) / SR
    f = np.linspace(f0, f1, n)
    ph = 2 * np.pi * np.cumsum(f) / SR
    return np.sin(ph) * env(n, 0.004, dur * 0.5) * amp


for i, b in enumerate([0.35, 0.30, 0.40, 0.32]):
    write(f"step_concrete{i+1}", step(100 + i, b))
write("land_thud", thud(7, 0.16, 70.0))
write("flesh_hit1", lowpass(noise(21, int(SR * 0.07)), 0.5) * env(int(SR * 0.07), 0.001, 0.02) * 0.9)
write("flesh_hit2", lowpass(noise(22, int(SR * 0.08)), 0.4) * env(int(SR * 0.08), 0.001, 0.025) * 0.9)
write("death1", thud(31, 0.35, 55.0) * 0.8)
write("hitmarker", click(41, 0.035, 0.5) * 0.8)
write("ui_click", click(42, 0.03, 0.7) * 0.6)
write("buy_ok", tone(43, 0.09, 660, 880, 0.5))
write("buy_deny", tone(44, 0.12, 220, 160, 0.5))
write("round_start", tone(45, 0.25, 440, 660, 0.5))
write("round_win", tone(46, 0.4, 523, 784, 0.5))
write("round_lose", tone(47, 0.4, 330, 220, 0.5))
print("done")