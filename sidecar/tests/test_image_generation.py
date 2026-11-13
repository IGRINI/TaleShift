import base64
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import image_generation as image


class ExternalComfyTests(unittest.TestCase):
    def setUp(self):
        temporary = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(temporary)
        self.enterContext(mock.patch.multiple(
            image,
            IMAGE_ENABLED=True,
            IMAGE_EXTERNAL=True,
            IMAGE_COMFY_WORKFLOW=None,
            IMAGE_COMFY_URL="http://127.0.0.1:8188",
            IMAGE_OUTPUT_DIR=self.root / "generated",
            _catalog_cache=None,
            _catalog_expires=0.0,
        ))
        self.enterContext(mock.patch.dict(image.STATE, image_warm=False, image_error=""))
        self.online = self.enterContext(mock.patch.object(image, "_image_server_up", return_value=True))
        self.spawn = self.enterContext(mock.patch.object(image.subprocess, "Popen"))

    def generate(self, model):
        request = SimpleNamespace(prompt="a castle", negative_prompt="fog", steps=None, seed=1,
                                  width=None, height=None, batch=None, batch_size=None, cfg=None, model=model)
        images = [("example.png", "", "output")]
        with mock.patch.object(image, "_submit_image_workflow", return_value=(1.0, "success", images, {})) as submit, \
                mock.patch.object(image, "_fetch_image_blob", return_value=b"png"), \
                mock.patch.object(image, "_delete_comfy_outputs") as delete:
            result = image.generate(request)
        self.spawn.assert_not_called()
        delete.assert_not_called()
        return result, submit.call_args.args[0]

    def test_external_checkpoints_are_discovered_and_selected(self):
        def object_info(path, **_):
            node = path.rsplit("/", 1)[-1]
            self.assertEqual(node, "CheckpointLoaderSimple")
            return {node: {"input": {"required": {"ckpt_name": [["first.safetensors", "second.safetensors"]]}}}}

        with mock.patch.object(image, "_comfy_get_json", side_effect=object_info) as query:
            self.assertEqual(image.status()["models"], ["first.safetensors", "second.safetensors"])
            result, graph = self.generate("second.safetensors")
        query.assert_called_once()
        self.assertEqual(result["model"], "second.safetensors")
        self.assertEqual(graph["1"]["inputs"]["ckpt_name"], "second.safetensors")
        self.assertEqual(graph["3"]["inputs"]["text"], "fog")

    def test_existing_workflow_keeps_its_configured_diffusion_model(self):
        workflow = self.root / "workflow.json"
        nodes = {
            "UNETLoader": {"unet_name": "custom_qwen.safetensors"},
            "TextEncodeQwenImage21": {},
            "EmptyLatentImage": {},
            "KSampler": {},
            "SaveImage": {"filename_prefix": "test"},
        }
        workflow.write_text(json.dumps({key: {"class_type": key, "inputs": inputs} for key, inputs in nodes.items()}))
        with mock.patch.object(image, "IMAGE_COMFY_WORKFLOW", workflow), \
                mock.patch.object(image, "_model_choices", return_value=["another.safetensors"]):
            self.assertEqual(image.status()["models"], ["custom_qwen.safetensors", "another.safetensors"])
            result, graph = self.generate("custom_qwen")
        self.assertEqual(result["model"], "custom_qwen.safetensors")
        self.assertEqual(graph["UNETLoader"]["inputs"]["unet_name"], "custom_qwen.safetensors")
        self.assertEqual(graph["TextEncodeQwenImage21"]["inputs"]["prompt"], "a castle")

    def test_offline_comfy_recovers_without_starting_a_local_process(self):
        self.online.return_value = False
        self.assertFalse(image.status()["up"])
        self.assertIn("unavailable", image.status()["error"])
        self.online.return_value = True
        with mock.patch.object(image, "_model_choices", return_value=["checkpoint.safetensors"]):
            self.assertTrue(image.start()["image"]["up"])
        self.spawn.assert_not_called()


def png_bytes(size=(64, 96), colour=(200, 40, 40, 255)):
    from PIL import Image

    buffer = io.BytesIO()
    Image.new("RGBA", size, colour).save(buffer, "PNG")
    return buffer.getvalue()


def reference(blob):
    return base64.b64encode(blob).decode("ascii")


QWEN_WORKFLOW = {
    "1": {"class_type": "UNETLoader", "inputs": {"unet_name": "qwen21.safetensors", "weight_dtype": "default"}},
    "2": {"class_type": "CLIPLoader", "inputs": {"clip_name": "encoder.safetensors", "type": "qwen_image", "device": "default"}},
    "3": {"class_type": "VAELoader", "inputs": {"vae_name": "qwen_vae.safetensors"}},
    "5": {"class_type": "TextEncodeQwenImage21", "inputs": {"clip": ["2", 0], "prompt": "%prompt%", "negative_prompt": "", "resolution": 1024}},
    "6": {"class_type": "EmptyLatentImage", "inputs": {"width": 1, "height": 1, "batch_size": 1}},
    "7": {"class_type": "KSampler", "inputs": {"model": ["1", 0], "positive": ["5", 0], "negative": ["5", 1], "latent_image": ["6", 0],
                                               "seed": 1, "steps": 1, "cfg": 1, "sampler_name": "euler", "scheduler": "simple", "denoise": 1}},
    "8": {"class_type": "VAEDecode", "inputs": {"samples": ["7", 0], "vae": ["3", 0]}},
    "9": {"class_type": "SaveImage", "inputs": {"images": ["8", 0], "filename_prefix": "test"}},
}


class ReferenceImageTests(unittest.TestCase):
    def setUp(self):
        self.real_upload = image._comfy_upload
        temporary = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(temporary)
        self.enterContext(mock.patch.multiple(
            image,
            IMAGE_ENABLED=True,
            IMAGE_EXTERNAL=True,
            IMAGE_COMFY_WORKFLOW=None,
            IMAGE_COMFY_URL="http://127.0.0.1:8188",
            IMAGE_OUTPUT_DIR=self.root / "generated",
            _catalog_cache=None,
            _catalog_expires=0.0,
        ))
        self.enterContext(mock.patch.dict(image.STATE, image_warm=False, image_error=""))
        self.enterContext(mock.patch.object(image, "_image_server_up", return_value=True))
        self.upload = self.enterContext(mock.patch.object(
            image, "_comfy_upload", side_effect=lambda blob, name, subfolder="gmlab": f"{subfolder}/{name}"))

    def run_generate(self, model, references, models):
        request = SimpleNamespace(prompt="Edit <image1>: new outfit", negative_prompt="", steps=None, seed=7,
                                  width=768, height=1344, batch=None, batch_size=None, cfg=None, model=model,
                                  references=references)
        images = [("example.png", "", "output")]
        with mock.patch.object(image, "_external_models", return_value=models), \
                mock.patch.object(image, "_submit_image_workflow", return_value=(1.0, "success", images, {})) as submit, \
                mock.patch.object(image, "_fetch_image_blob", return_value=b"png"):
            result = image.generate(request)
        return result, submit.call_args.args[0]

    def test_qwen_workflow_receives_references_through_the_text_encoder(self):
        workflow = self.root / "qwen.api.json"
        workflow.write_text(json.dumps(QWEN_WORKFLOW))
        with mock.patch.object(image, "IMAGE_COMFY_WORKFLOW", workflow):
            result, graph = self.run_generate(
                "qwen21", [reference(png_bytes()), reference(png_bytes(colour=(10, 10, 200, 255)))],
                {"qwen21.safetensors": "workflow"})
        encoder = graph["5"]["inputs"]
        self.assertEqual(result["references_used"], 2)
        self.assertEqual(encoder["vae"], ["3", 0])
        self.assertEqual(encoder["images.image_1"], ["gmlab_ref_1", 0])
        self.assertEqual(encoder["images.image_2"], ["gmlab_ref_2", 0])
        self.assertEqual(graph["gmlab_ref_1"]["class_type"], "LoadImage")
        self.assertTrue(graph["gmlab_ref_1"]["inputs"]["image"].startswith("gmlab/gmlab_ref_"))
        self.assertEqual(encoder["prompt"], "Edit <image1>: new outfit")
        self.assertEqual(graph["6"]["inputs"]["width"], 768)

    def test_klein_references_chain_reference_latents_on_both_conditionings(self):
        with mock.patch.multiple(image, IMAGE_EXTERNAL=False), \
                mock.patch.object(image, "_ensure_image_server"), \
                mock.patch.object(image, "_delete_comfy_outputs"):
            result, graph = self.run_generate("nvfp4", [reference(png_bytes())], {})
        self.assertEqual(result["references_used"], 1)
        self.assertEqual(graph["ref_latent_1"]["class_type"], "VAEEncode")
        self.assertEqual(graph["ref_pos_1"]["inputs"]["conditioning"], ["13", 0])
        self.assertEqual(graph["ref_neg_1"]["inputs"]["conditioning"], ["14", 0])
        guider = graph["15"]["inputs"]
        self.assertEqual(guider["positive"], ["ref_pos_1", 0])
        self.assertEqual(guider["negative"], ["ref_neg_1", 0])

    def test_checkpoint_models_ignore_references_without_uploading(self):
        result, graph = self.run_generate("sdxl.safetensors", [reference(png_bytes())], {"sdxl.safetensors": "checkpoint"})
        self.assertEqual(result["references_used"], 0)
        self.upload.assert_not_called()
        self.assertNotIn("LoadImage", {node["class_type"] for node in graph.values()})

    def test_requests_without_references_keep_the_original_graph(self):
        workflow = self.root / "qwen.api.json"
        workflow.write_text(json.dumps(QWEN_WORKFLOW))
        with mock.patch.object(image, "IMAGE_COMFY_WORKFLOW", workflow):
            result, graph = self.run_generate("qwen21", None, {"qwen21.safetensors": "workflow"})
        self.assertEqual(result["references_used"], 0)
        self.assertNotIn("vae", graph["5"]["inputs"])
        self.upload.assert_not_called()

    def test_references_are_flattened_capped_and_validated(self):
        from PIL import Image

        flat = image._prepare_reference(png_bytes((40, 40), (255, 0, 0, 0)))
        with Image.open(io.BytesIO(flat)) as opened:
            self.assertEqual(opened.mode, "RGB")
            self.assertEqual(opened.getpixel((1, 1)), (255, 255, 255))
        with mock.patch.object(image, "IMAGE_REFERENCE_MAX_PIXELS", 10_000):
            small = image._prepare_reference(png_bytes((400, 400)))
        with Image.open(io.BytesIO(small)) as opened:
            self.assertLessEqual(opened.width * opened.height, 10_000)
            self.assertEqual(opened.width % 16, 0)
        with self.assertRaises(image.ImageRequestError) as raised:
            image._prepare_reference(b"not an image")
        self.assertEqual(raised.exception.status_code, 400)
        with mock.patch.object(image, "IMAGE_REFERENCE_MAX_BYTES", 4):
            with self.assertRaises(image.ImageRequestError) as raised:
                image._reference_blobs([reference(b"123456789")])
        self.assertEqual(raised.exception.status_code, 413)
        self.assertEqual(len(image._reference_blobs([reference(b"a")] * 9)), image.IMAGE_MAX_REFERENCES)

    def test_upload_posts_multipart_and_returns_the_comfy_relative_name(self):
        class Response:
            def __enter__(self):
                return self

            def __exit__(self, *_):
                return False

            def read(self):
                return json.dumps({"name": "stored.png", "subfolder": "gmlab", "type": "input"}).encode()

        with mock.patch.object(image.urllib.request, "urlopen", return_value=Response()) as opened:
            name = self.real_upload(b"png-bytes", "ref.png")
        request = opened.call_args.args[0]
        self.assertEqual(name, "gmlab/stored.png")
        self.assertTrue(request.full_url.endswith("/upload/image"))
        self.assertIn("multipart/form-data", request.get_header("Content-type"))
        self.assertIn(b'filename="ref.png"', request.data)
        self.assertIn(b"png-bytes", request.data)
