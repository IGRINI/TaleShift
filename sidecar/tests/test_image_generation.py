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
