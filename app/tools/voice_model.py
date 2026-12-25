"""Makes assets/voice.bin, the small model voice.rs uses to tell laughter and
shouting from talk, out of Google's YAMNet (Apache 2.0):

    pip install numpy h5py
    curl -O https://storage.googleapis.com/audioset/yamnet.h5
    python app/tools/voice_model.py yamnet.h5 app/assets/voice.bin

Only the first 20 of its 521 sounds are kept (the ones a voice makes). Batch
normalisation is folded into each layer, and the weights are rounded to 8 bits
with one scale per output channel.
"""
import sys

import h5py
import numpy as np

KEPT = 20
EPS = 1e-4


def tensors(path):
    out = {}
    with h5py.File(path) as f:
        f.visititems(lambda n, o: out.__setitem__(n, o[()]) if isinstance(o, h5py.Dataset) else None)
    return out


def main(src, dst):
    t = tensors(src)

    def get(layer, end):
        hits = [v for n, v in t.items() if n.startswith(layer + "/") and n.endswith(end + ":0")]
        assert len(hits) == 1, (layer, end, len(hits))
        return hits[0]

    parts = [b"VSV1"]

    # `w` is [..., output channel].
    def put(w, bias):
        w = w.reshape(-1, w.shape[-1])
        scale = np.maximum(np.abs(w).max(0), 1e-12) / 127
        parts.extend([scale.astype("<f4").tobytes(), bias.astype("<f4").tobytes(), np.rint(w / scale).astype(np.int8).tobytes()])

    def conv(layer, kernel):
        k = get(layer, kernel)
        if kernel == "depthwise_kernel":
            k = k[..., 0]
        by = 1 / np.sqrt(get(layer, "moving_variance") + EPS)
        put(k * by, get(layer, "beta") - get(layer, "moving_mean") * by)

    conv("layer1", "kernel")
    for n in range(2, 15):
        conv(f"layer{n}/depthwise_conv", "depthwise_kernel")
        conv(f"layer{n}/pointwise_conv", "kernel")
    put(get("logits", "kernel")[:, :KEPT], get("logits", "bias")[:KEPT])
    data = b"".join(parts)
    with open(dst, "wb") as f:
        f.write(data)
    print(len(data), "bytes")


main(*sys.argv[1:])
