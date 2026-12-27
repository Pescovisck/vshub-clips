"""How fast PaddleOCR's models run on this PC's graphics card (DirectML).

In an environment of its own: pip install rapidocr onnxruntime-directml numpy
(and pip uninstall onnxruntime if rapidocr brought it along), then
python devtest/gpu_ocr_bench.py [--device N] [--cpu]
"""
import glob
import os
import sys
import threading
import time

import numpy as np
import onnxruntime as ort
import rapidocr

models = os.path.join(os.path.dirname(rapidocr.__file__), "models")
find = lambda kind: sorted(glob.glob(os.path.join(models, f"*{kind}*.onnx")))[-1]
device = int(sys.argv[sys.argv.index("--device") + 1]) if "--device" in sys.argv else 0
providers = ["CPUExecutionProvider"] if "--cpu" in sys.argv else [("DmlExecutionProvider", {"device_id": device})]


def session(path):
    o = ort.SessionOptions()
    o.enable_mem_pattern = False
    o.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
    return ort.InferenceSession(path, o, providers=providers)


def bench(name, path, shape, threads=1):
    ss = [session(path) for _ in range(threads)]
    x = np.random.default_rng(1).random(shape, dtype=np.float32)
    key = ss[0].get_inputs()[0].name
    for s in ss:
        for _ in range(3):
            s.run(None, {key: x})
    done = [0] * threads
    end = time.time() + 2.5

    def go(i):
        while time.time() < end:
            ss[i].run(None, {key: x})
            done[i] += 1

    t = time.time()
    ts = [threading.Thread(target=go, args=(i,)) for i in range(threads)]
    [k.start() for k in ts]
    [k.join() for k in ts]
    n = sum(done) * shape[0]
    print(f"{name:34} batch {shape[0]:2} x{threads}: {(time.time() - t) * 1000 / n:7.2f} ms each")


print(ort.__version__, ort.get_available_providers(), "device", device)
det, rec = find("det"), find("rec")
print(os.path.basename(det), os.path.basename(rec))
for name, h, w in (("find text, kill feed", 256, 1120), ("find text, centre", 576, 1088), ("find text, half screen", 544, 960)):
    for batch, threads in ((1, 1), (8, 1), (8, 2)):
        bench(name, det, (batch, 3, h, w), threads)
for batch, threads in ((1, 1), (8, 1), (32, 1), (32, 2)):
    bench("read a piece of text", rec, (batch, 3, 48, 320), threads)
