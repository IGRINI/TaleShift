import io
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import numpy as np
from PIL import Image, ImageDraw

import sprite_cutout as cutout


def figure(background=(255, 255, 255), size=(300, 500)):
    image = Image.new("RGB", size, background)
    draw = ImageDraw.Draw(image)
    draw.ellipse((120, 60, 180, 120), fill=(180, 120, 90))
    draw.rectangle((110, 120, 190, 330), fill=(40, 60, 160))
    draw.rectangle((115, 330, 145, 470), fill=(30, 30, 30))
    draw.rectangle((155, 330, 185, 470), fill=(30, 30, 30))
    return image


def encode(image):
    buffer = io.BytesIO()
    image.save(buffer, "PNG")
    return buffer.getvalue()


def decode(data):
    return np.asarray(Image.open(io.BytesIO(data)).convert("RGBA"))


class FakeSession:
    def __init__(self, matte, shape=(1, 3, 64, 64)):
        self.matte = matte
        self.shape = shape
        self.feed = None

    def get_inputs(self):
        return [SimpleNamespace(name="input", shape=list(self.shape))]

    def run(self, _names, feed):
        self.feed = feed
        return [self.matte]

    def get_providers(self):
        return ["CPUExecutionProvider"]


class CutoutTests(unittest.TestCase):
    def setUp(self):
        self.enterContext(mock.patch.dict(
            cutout._state, session=None, input_name="", shape=None, error="", comfy=None, comfy_checked=0.0))
        self.enterContext(mock.patch.object(cutout, "CUTOUT_ENABLED", True))
        self.enterContext(mock.patch.object(cutout, "CUTOUT_BACKEND", "auto"))
        self.enterContext(mock.patch.object(cutout, "CUTOUT_MODEL", Path("missing-model.onnx")))
        self.comfy_node = self.enterContext(mock.patch.object(cutout, "_comfy_node", return_value=None))

    def use_model(self, matte, shape=(1, 3, 64, 64)):
        session = FakeSession(matte, shape)
        cutout._state.update(input_name="input", shape=list(shape))
        self.enterContext(mock.patch.object(cutout, "_session", return_value=session))
        return session

    def test_fallback_clears_the_flat_background_and_trims_to_the_figure(self):
        png, meta = cutout.remove_background(encode(figure()))
        rgba = decode(png)
        self.assertEqual(meta["method"], "fallback")
        self.assertEqual(rgba[0, 0, 3], 0)
        self.assertEqual(rgba[-1, -1, 3], 0)
        height, width = rgba.shape[:2]
        self.assertEqual(rgba[height // 2, width // 2, 3], 255)
        self.assertLess(width, 110)
        self.assertLess(height, 450)
        self.assertEqual(rgba[-1, :, 3].max(), 255)

    def test_white_clothing_inside_the_figure_stays_opaque(self):
        image = figure()
        ImageDraw.Draw(image).rectangle((125, 150, 175, 300), fill=(255, 255, 255))
        png, _ = cutout.remove_background(encode(image))
        rgba = decode(png)
        left = 125 - 110 + 2
        top = 150 - 60 + 2
        self.assertEqual(rgba[top + 40, left + 20, 3], 255)
        self.assertGreater(int(rgba[top + 40, left + 20, :3].min()), 240)

    def test_soft_edges_lose_the_white_halo(self):
        big = figure(size=(1200, 2000)).resize((300, 500), Image.LANCZOS)
        png, _ = cutout.remove_background(encode(big))
        rgba = decode(png)
        edge = (rgba[..., 3] > 0) & (rgba[..., 3] < 255)
        self.assertTrue(edge.any())
        self.assertLess(float(rgba[edge][:, :3].mean()), 200.0)

    def test_model_matte_drives_the_alpha_and_gets_the_expected_input(self):
        logits = np.full((1, 1, 64, 64), -8.0, dtype=np.float32)
        logits[:, :, 12:52, 20:44] = 8.0
        session = self.use_model(logits)
        png, meta = cutout.remove_background(encode(figure()))
        rgba = decode(png)
        self.assertEqual(meta["method"], "model")
        tensor = session.feed["input"]
        self.assertEqual(tensor.shape, (1, 3, 64, 64))
        self.assertEqual(tensor.dtype, np.float32)
        self.assertAlmostEqual(float(tensor[0, 0, 0, 0]), (1.0 - 0.485) / 0.229, places=3)
        self.assertEqual(rgba[0, 0, 3], 0)
        height, width = rgba.shape[:2]
        self.assertEqual(rgba[height // 2, width // 2, 3], 255)
        self.assertLess(width, 230)

    def fake_comfy(self, alpha_box=(60, 40, 240, 460), fail=False):
        sent = {}
        alpha = Image.new("L", (300, 500), 0)
        ImageDraw.Draw(alpha).rectangle(alpha_box, fill=255)
        rgba = figure().convert("RGBA")
        rgba.putalpha(alpha)

        def submit(graph):
            sent["graph"] = graph
            if fail:
                raise RuntimeError("comfy exploded")
            return 1.0, "success", [("out.png", "gmlab", "output")], {}

        generation = SimpleNamespace(
            IMAGE_EXTERNAL=True,
            _image_lock=threading.Lock(),
            _comfy_upload=lambda blob, name, subfolder="gmlab": f"gmlab/{name}",
            _submit_image_workflow=submit,
            _fetch_image_blob=lambda *_: encode(rgba),
            _delete_comfy_outputs=lambda outputs: sent.setdefault("deleted", outputs),
        )
        self.comfy_node.return_value = {
            "models": ["BiRefNet-general", "BiRefNet_toonout"],
            "inputs": ["image", "model", "sensitivity", "mask_blur", "mask_offset", "invert_output",
                       "refine_foreground", "background", "background_color"],
        }
        self.enterContext(mock.patch.object(cutout, "_image_module", return_value=generation))
        return sent

    def test_comfy_birefnet_node_supplies_the_matte(self):
        sent = self.fake_comfy()
        png, meta = cutout.remove_background(encode(figure()))
        graph = sent["graph"]
        node = graph["2"]["inputs"]
        self.assertEqual(meta["method"], "comfy")
        self.assertEqual(graph["2"]["class_type"], "BiRefNetRMBG")
        self.assertEqual(node["model"], "BiRefNet_toonout")
        self.assertEqual(node["background"], "Alpha")
        self.assertNotIn("unload_model", node)
        self.assertTrue(graph["1"]["inputs"]["image"].startswith("gmlab/gmlab_cut_"))
        rgba = decode(png)
        self.assertEqual(rgba[0, 0, 3], 0)
        self.assertEqual(rgba[rgba.shape[0] // 2, rgba.shape[1] // 2, 3], 255)
        self.assertLess(rgba.shape[1], 200)
        self.assertNotIn("deleted", sent)

    def test_a_failing_comfy_node_falls_through_to_the_heuristic(self):
        self.fake_comfy(fail=True)
        _, meta = cutout.remove_background(encode(figure()))
        self.assertEqual(meta["method"], "fallback")

    def test_backend_preference_skips_other_sources(self):
        self.fake_comfy()
        with mock.patch.object(cutout, "CUTOUT_BACKEND", "fallback"):
            _, meta = cutout.remove_background(encode(figure()))
        self.assertEqual(meta["method"], "fallback")
        with mock.patch.object(cutout, "CUTOUT_BACKEND", "onnx"):
            _, meta = cutout.remove_background(encode(figure()))
        self.assertEqual(meta["method"], "fallback")

    def test_comfy_model_choice_prefers_the_configured_then_the_anime_model(self):
        self.assertEqual(cutout._comfy_model(["BiRefNet-general", "BiRefNet_toonout"]), "BiRefNet_toonout")
        with mock.patch.object(cutout, "COMFY_RMBG_MODEL", "BiRefNet-general"):
            self.assertEqual(cutout._comfy_model(["BiRefNet_toonout", "BiRefNet-general"]), "BiRefNet-general")
        self.assertEqual(cutout._comfy_model(["Other"]), "Other")
        self.assertIsNone(cutout._comfy_model([]))

    def test_a_failed_segmentation_falls_back_to_the_heuristic(self):
        for matte in (np.full((1, 1, 64, 64), -10.0, dtype=np.float32),
                      np.full((1, 1, 64, 64), 10.0, dtype=np.float32)):
            self.use_model(matte)
            _, meta = cutout.remove_background(encode(figure()))
            self.assertEqual(meta["method"], "fallback")

    def test_alpha_inputs_are_flattened_onto_white_first(self):
        rgba = figure().convert("RGBA")
        clear = Image.new("RGBA", rgba.size, (255, 255, 255, 0))
        clear.paste(rgba.crop((100, 50, 200, 480)), (100, 50))
        png, meta = cutout.remove_background(encode(clear))
        self.assertEqual(meta["method"], "fallback")
        self.assertEqual(decode(png)[0, 0, 3], 0)

    def test_process_stores_the_result_as_a_new_run(self):
        with tempfile.TemporaryDirectory() as root:
            result = cutout.process(encode(figure()), Path(root))
            image = result["images"][0]
            self.assertTrue(result["ok"])
            self.assertEqual(image["url"], f"/image-files/{result['run_id']}/sprite_0.png")
            stored = Path(root) / result["run_id"] / image["filename"]
            self.assertEqual(stored.stat().st_size, image["bytes"])
            with Image.open(stored) as opened:
                self.assertEqual(opened.mode, "RGBA")
                self.assertEqual(image["width"], opened.width)

    def test_bad_input_is_rejected_with_a_status(self):
        for payload, status in ((b"", 400), (b"not an image", 400),
                                (encode(Image.new("RGB", (80, 80), (255, 255, 255))), 422)):
            with self.assertRaises(cutout.CutoutError) as raised:
                cutout.remove_background(payload)
            self.assertEqual(raised.exception.status_code, status)
        with mock.patch.object(cutout, "CUTOUT_MAX_BYTES", 10):
            with self.assertRaises(cutout.CutoutError) as raised:
                cutout.remove_background(encode(figure()))
            self.assertEqual(raised.exception.status_code, 413)

    def test_disabled_cutout_refuses_work(self):
        with mock.patch.object(cutout, "CUTOUT_ENABLED", False), tempfile.TemporaryDirectory() as root:
            with self.assertRaises(cutout.CutoutError) as raised:
                cutout.process(encode(figure()), Path(root))
            self.assertEqual(raised.exception.status_code, 503)
            self.assertEqual(cutout.status()["backend"], "disabled")

    def test_status_names_the_backend_in_use(self):
        self.assertEqual(cutout.status()["backend"], "fallback")
        self.assertTrue(cutout.status()["up"])
        with tempfile.TemporaryDirectory() as root:
            model = Path(root) / "model.onnx"
            model.write_bytes(b"onnx")
            with mock.patch.object(cutout, "CUTOUT_MODEL", model):
                self.assertEqual(cutout.status()["backend"], "onnx")
                cutout._state["error"] = "sprite cutout model failed to load: boom"
                self.assertEqual(cutout.status()["backend"], "fallback")
                self.assertIn("boom", cutout.status()["error"])


if __name__ == "__main__":
    unittest.main()
