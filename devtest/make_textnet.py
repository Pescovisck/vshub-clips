"""Makes the two text models the app ships (app/textnet) from PaddleOCR's.

python -m pip install onnx onnxconverter-common numpy
python devtest/make_textnet.py <folder with PP-OCRv6_*_small.onnx> <out folder>

PaddleOCR's PP-OCRv6 small models, as packed by RapidOCR, are under the Apache
License 2.0. Changed here: the reading one only knows the letters names in the
game have (it came with 18,708 others), so it is half as big and its answer is
two hundred times smaller; both count in half precision.
"""
import os
import sys
import warnings

import numpy as np
import onnx
from onnx import numpy_helper
from onnxconverter_common import float16

warnings.filterwarnings("ignore", module="onnxconverter_common")
src, out = sys.argv[1:3]
os.makedirs(out, exist_ok=True)


def save(m, name):
    # Sizes noted along the way, no longer right.
    del m.graph.value_info[:]
    half = float16.convert_float_to_float16(m, keep_io_types=True)
    onnx.save(half, os.path.join(out, name + ".onnx"))
    if "--full" in sys.argv:
        onnx.save(m, os.path.join(out, name + "-full.onnx"))


save(onnx.load(os.path.join(src, "PP-OCRv6_det_small.onnx")), "find")

m = onnx.load(os.path.join(src, "PP-OCRv6_rec_small.onnx"))
known = next(p.value for p in m.metadata_props if p.key == "character").rstrip("\n").split("\n")
# Its first answer is "nothing", its last a space.
keep = [(i + 1, c) for i, c in enumerate(known) if len(c) == 1 and "!" <= c <= "~"] + [(len(known) + 1, " ")]
at = [0] + [i for i, _ in keep]
for i in m.graph.initializer:
    if len(known) + 2 in i.dims:
        i.CopyFrom(numpy_helper.from_array(np.ascontiguousarray(numpy_helper.to_array(i)[..., at]), i.name))
m.graph.output[0].type.tensor_type.shape.dim[2].dim_value = len(at)
del m.metadata_props[:]
onnx.helper.set_model_props(m, {"letters": "".join(c for _, c in keep)})
save(m, "read")
print(len(keep), "letters")
