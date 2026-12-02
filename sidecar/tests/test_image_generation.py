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
            _catalog_cache={},
        ))
        self.enterContext(mock.patch.dict(image.STATE, image_warm=False, image_error=""))
        self.online = self.enterContext(mock.patch.object(image, "_image_server_up", return_value=True))
        self.spawn = self.enterContext(mock.patch.object(image.subprocess, "Popen"))

    def generate(self, model, **options):
        request = SimpleNamespace(prompt="a castle", negative_prompt="fog", steps=None, seed=1,
                                  width=None, height=None, batch=None, batch_size=None, cfg=None, model=model)
        vars(request).update(options)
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
            if node != "CheckpointLoaderSimple":
                return {}
            return {node: {"input": {"required": {"ckpt_name": [["first.safetensors", "second.safetensors"]]}}}}

        with mock.patch.object(image, "_comfy_get_json", side_effect=object_info) as query:
            self.assertEqual(image.status()["models"], ["first.safetensors", "second.safetensors"])
            result, graph = self.generate("second.safetensors")
        self.assertEqual(query.call_count, 4)
        self.assertEqual(result["model"], "second.safetensors")
        self.assertEqual(graph["1"]["inputs"]["ckpt_name"], "second.safetensors")
        self.assertEqual(graph["3"]["inputs"]["text"], "")

    def test_bundled_workflow_lists_and_applies_diffusion_and_encoder_choices_independently(self):
        template = image._load_comfy_workflow()
        choices = {"UNETLoader": ["another-unet", template.model], "CLIPLoader": ["another-encoder", template.encoder],
                   "VAELoader": [template.inputs("VAELoader")["vae_name"]], "CheckpointLoaderSimple": ["checkpoint"]}
        with mock.patch.object(image, "_model_choices", side_effect=lambda node, _: choices[node]), \
                mock.patch.object(image, "_comfy_get_json", return_value={"AUSBOSS_NODES_Resolution": {}}):
            status = image.status()
            self.assertEqual(status["models"], [template.model, "another-unet", "checkpoint"])
            self.assertEqual(status["diffusion_models"], [template.model, "another-unet"])
            self.assertEqual(status["text_encoders"], choices["CLIPLoader"])
            self.assertEqual(status["default_text_encoder"], template.encoder)
            result, graph = self.generate("another-unet", text_encoder="another-encoder")
            with self.assertRaisesRegex(image.ImageRequestError, "text encoder is not available"):
                self.generate(template.model, text_encoder="missing")
        self.assertEqual(graph["diffusion_model"]["inputs"]["unet_name"], result["model"])
        self.assertEqual(result["model"], "another-unet")
        self.assertEqual(graph["text_encoder"]["inputs"]["clip_name"], "another-encoder")
        self.assertEqual(result["text_encoder"], "another-encoder")
        self.assertEqual(result["steps"], 8)
        self.assertEqual(graph["encode"]["inputs"]["negative_prompt"], "")
        self.assertEqual(graph["turbo_sigmas"], image._load_comfy_workflow().graph["turbo_sigmas"])
        self.assertFalse(graph["auto_prompt"]["inputs"]["switch"])
        self.assertFalse(graph["edit_size"]["inputs"]["switch"])
        self.assertFalse(json.loads(graph["consistency_lora"]["inputs"]["loras"])[0]["enabled"])

    def test_settings_can_discover_workflow_models_while_local_generation_is_disabled(self):
        template = image._load_comfy_workflow("standard")
        choices = {"UNETLoader": [template.model, "another-unet"], "CLIPLoader": [template.encoder, "another-encoder"],
                   "VAELoader": [template.inputs("VAELoader")["vae_name"]], "CheckpointLoaderSimple": []}
        with mock.patch.object(image, "IMAGE_ENABLED", False), \
                mock.patch.object(image, "_model_choices", side_effect=lambda node, _: choices[node]), \
                mock.patch.object(image, "_comfy_get_json", return_value={"AUSBOSS_NODES_Resolution": {}}):
            self.assertEqual(image.status("standard")["models"], [])
            catalog = image.model_catalog("standard").options("standard")
            self.assertEqual(catalog["diffusion_models"], choices["UNETLoader"])
            self.assertEqual(catalog["text_encoders"], choices["CLIPLoader"])
            self.assertEqual(catalog["default_model"], template.model)
            self.assertFalse(image.status("standard")["enabled"])
        self.spawn.assert_not_called()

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
            self.assertTrue(image._load_comfy_workflow("standard").standard)
            self.assertEqual(image.status()["models"], ["custom_qwen.safetensors", "another.safetensors"])
            result, graph = self.generate("custom_qwen")
        self.assertEqual(result["model"], "custom_qwen.safetensors")
        self.assertEqual(graph["UNETLoader"]["inputs"]["unet_name"], "custom_qwen.safetensors")
        self.assertEqual(graph["TextEncodeQwenImage21"]["inputs"]["prompt"], "a castle")

    def test_switching_workflows_uses_their_own_weights_and_sampling_defaults(self):
        turbo = image._load_comfy_workflow()
        standard = image._load_comfy_workflow("standard")
        choices = {"UNETLoader": [turbo.model, standard.model], "CLIPLoader": [turbo.encoder, standard.encoder],
                   "VAELoader": [standard.inputs("VAELoader")["vae_name"]], "CheckpointLoaderSimple": []}
        with mock.patch.object(image, "_model_choices", side_effect=lambda node, _: choices[node]), \
                mock.patch.object(image, "_comfy_get_json", return_value={"AUSBOSS_NODES_Resolution": {}}):
            for mode, template, steps in [("turbo", turbo, 8), ("standard", standard, 25), ("turbo", turbo, 8)]:
                with self.subTest(mode=mode):
                    self.assertEqual(image.status(mode)["default_model"], template.model)
                    result, graph = self.generate(None, workflow=mode)
                    self.assertEqual((result["workflow"], result["steps"], result["cfg"]), (mode, steps, 1.0))
                    self.assertEqual(graph["diffusion_model"]["inputs"]["unet_name"], template.model)
                    self.assertEqual(graph["text_encoder"]["inputs"]["clip_name"], template.encoder)
                    if mode == "standard":
                        self.assertEqual(graph["sample"]["inputs"]["sigmas"], ["standard_schedule", 0])
                        self.assertEqual(graph["standard_schedule"]["inputs"], {
                            "model": ["consistency_lora", 0], "scheduler": "simple", "steps": 25, "denoise": 1,
                        })
                        self.assertNotIn("turbo_sigmas", graph)
                    else:
                        self.assertEqual(graph["sample"]["inputs"]["sigmas"], ["turbo_sigmas", 0])
            _, graph = self.generate(turbo.model, workflow="standard", steps=11, text_encoder=turbo.encoder)
            self.assertEqual(graph["standard_schedule"]["inputs"]["steps"], 11)
            self.assertEqual(graph["diffusion_model"]["inputs"]["unet_name"], turbo.model)
            self.assertEqual(graph["text_encoder"]["inputs"]["clip_name"], turbo.encoder)

    def test_standard_with_only_turbo_weights_requires_an_explicit_model(self):
        standard = image._load_comfy_workflow("standard")
        turbo_model = "qwen_image_2.1_turbo.safetensors"
        choices = {"UNETLoader": [turbo_model], "CLIPLoader": [standard.encoder],
                   "VAELoader": [standard.inputs("VAELoader")["vae_name"]], "CheckpointLoaderSimple": []}
        with mock.patch.object(image, "_model_choices", side_effect=lambda node, _: choices[node]), \
                mock.patch.object(image, "_comfy_get_json", return_value={"AUSBOSS_NODES_Resolution": {}}):
            self.assertIsNone(image.status("standard")["default_model"])
            with self.assertRaisesRegex(image.ImageRequestError, "Standard needs Qwen"):
                self.generate(None, workflow="standard")
            result, _ = self.generate(turbo_model, workflow="standard")
            self.assertEqual(result["steps"], 25)

    def test_offline_comfy_recovers_without_starting_a_local_process(self):
        self.online.return_value = False
        self.assertFalse(image.status()["up"])
        self.assertIn("unavailable", image.status()["error"])
        self.online.return_value = True
        with mock.patch.object(image, "_model_choices", return_value=["checkpoint.safetensors"]):
            self.assertTrue(image.start()["image"]["up"])
        self.spawn.assert_not_called()

    def test_comfy_progress_waits_for_this_prompt_to_run(self):
        complete = {"job": {"status": {"status_str": "success"}, "outputs": {
            "save": {"images": [{"filename": "result.png"}]}
        }}}
        history = iter([{}, {}, complete])
        queue = iter([{"queue_running": [[1, "other"]]}, {"queue_running": [[2, "job"]]}])
        def result(path, **_):
            return next(queue) if path == "/queue" else next(history)

        stages = []
        with mock.patch.object(image, "_comfy_post", return_value={"prompt_id": "job"}), \
                mock.patch.object(image, "_comfy_get_json", side_effect=result), \
                mock.patch.object(image.time, "sleep"), \
                mock.patch.object(image.time, "monotonic", side_effect=range(100)):
            _, status, images, _ = image._submit_image_workflow({}, stages.append)
        self.assertEqual(stages, ["comfy_queue", "rendering"])
        self.assertEqual(status, "success")
        self.assertEqual(images, [("result.png", "", "output")])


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
            _catalog_cache={},
        ))
        self.enterContext(mock.patch.dict(image.STATE, image_warm=False, image_error=""))
        self.enterContext(mock.patch.object(image, "_image_server_up", return_value=True))
        self.upload = self.enterContext(mock.patch.object(
            image, "_comfy_upload", side_effect=lambda blob, name, subfolder="gmlab": f"{subfolder}/{name}"))

    def run_generate(self, model, references, models, **options):
        request = SimpleNamespace(prompt="Edit <image1>: new outfit", steps=None, seed=7,
                                  width=768, height=1344, batch=None, batch_size=None, cfg=None, model=model,
                                  references=references)
        vars(request).update(options)
        catalog = image.ImageCatalog(models, [], None, next(iter(models), None))
        images = [("example.png", "", "output")]
        with mock.patch.object(image, "_external_catalog", return_value=catalog), \
                mock.patch.object(image, "_submit_image_workflow", return_value=(1.0, "success", images, {})) as submit, \
                mock.patch.object(image, "_fetch_image_blob", return_value=b"png"):
            result = image.generate(request)
        return result, submit.call_args.args[0]

    def test_ausboss_switches_and_picture_order(self):
        model = image._load_comfy_workflow().model
        refs = [reference(png_bytes(colour=(0, 0, index, 255))) for index in range(6)]
        for count in (0, 1, 6):
            for auto in (False, True):
                with self.subTest(count=count, auto=auto):
                    self.upload.reset_mock()
                    result, graph = self.run_generate(model, refs[:count], {model: "workflow"},
                                                      auto_prompt=auto, batch=2, steps=4)
                    self.assertEqual(result["references_used"], count)
                    self.assertEqual(graph["auto_prompt"]["inputs"]["switch"], auto)
                    self.assertEqual(graph["auto_prompt"]["inputs"]["on_false"], ["prompt", 0])
                    self.assertEqual(graph["auto_prompt"]["inputs"]["on_true"], ["writer", 0])
                    self.assertEqual(graph["writer_instruction"]["inputs"]["switch"], bool(count))
                    self.assertEqual(graph["edit_size"]["inputs"]["switch"], bool(count))
                    self.assertEqual(json.loads(graph["consistency_lora"]["inputs"]["loras"])[0]["enabled"], bool(count))
                    self.assertEqual(graph["sample"]["inputs"]["noise_seed"], 7)
                    self.assertEqual(len(graph["turbo_sigmas"]["inputs"]["sigmas"].split(",")), 5)
                    self.assertEqual(self.upload.call_count, count)
                    for i, call in enumerate(self.upload.call_args_list, 1):
                        loader = graph["encode"]["inputs"][f"images.image_{i}"][0]
                        self.assertEqual(graph[loader]["inputs"]["image"], f"gmlab/{call.args[1]}")
                        self.assertEqual(call.args[0], image._prepare_reference(base64.b64decode(refs[i - 1])))
                    if count:
                        self.assertEqual(graph["writer"]["inputs"]["image"], graph["encode"]["inputs"]["images.image_1"])
                        self.assertEqual(graph["edit_size"]["inputs"]["on_true"], ["edit_batch", 0])
                        self.assertEqual(graph["edit_batch"]["inputs"], {"samples": ["encode", 2], "amount": 2})
                    else:
                        self.assertNotIn("image", graph["writer"]["inputs"])
                        self.assertEqual(graph["size"]["inputs"]["batch_size"], 2)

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

    def test_standard_edit_scales_the_first_picture_and_restores_its_size(self):
        template = image._load_comfy_workflow("standard")
        refs = [reference(png_bytes((101, 173))), reference(png_bytes())]
        for edit in (True, False):
            _, graph = self.run_generate(template.model, refs, {template.model: "workflow"},
                                         workflow="standard", auto_prompt=True, edit_picture=edit, batch=2)
            encode = graph["encode"]["inputs"]
            self.assertEqual(encode["images.image_2"], ["gmlab_ref_2", 0])
            self.assertEqual(graph["size"]["inputs"]["width"], 768)
            self.assertTrue(graph["auto_prompt"]["inputs"]["switch"])
            self.assertEqual(graph["edit_size"]["inputs"]["switch"], edit)
            lora, = json.loads(graph["consistency_lora"]["inputs"]["loras"])
            self.assertEqual((lora["enabled"], lora["strength"]), (edit, 0.5))
            if edit:
                self.assertEqual(graph["edit_source"]["inputs"]["image"], ["gmlab_ref_1", 0])
                self.assertEqual(graph["edit_source"]["inputs"]["resolution_steps"], 32)
                self.assertEqual(graph["edit_source"]["inputs"]["megapixels"], 2.0)
                self.assertEqual(encode["images.image_1"], ["edit_source", 0])
                self.assertEqual(graph["writer"]["inputs"]["image"], encode["images.image_1"])
                self.assertEqual(graph["edit_batch"]["inputs"], {"samples": ["encode", 2], "amount": 2})
                self.assertEqual(graph["save"]["inputs"]["images"], ["restore_size", 0])
                self.assertEqual(graph["source_size"]["inputs"]["image"], ["gmlab_ref_1", 0])
            else:
                self.assertEqual(encode["images.image_1"], ["gmlab_ref_1", 0])
                self.assertNotIn("image", graph["writer"]["inputs"])
                self.assertEqual(graph["save"]["inputs"]["images"], ["decode", 0])

    def test_reference_guided_creation_keeps_the_requested_canvas(self):
        model = image._load_comfy_workflow().model
        refs = [reference(png_bytes())]
        result, graph = self.run_generate(model, refs, {model: "workflow"}, edit_picture=False, auto_prompt=True)
        self.assertEqual(result["references_used"], 1)
        self.assertFalse(result["edit_picture"])
        self.assertIn("images.image_1", graph["encode"]["inputs"])
        self.assertFalse(graph["edit_size"]["inputs"]["switch"])
        self.assertFalse(graph["writer_instruction"]["inputs"]["switch"])
        self.assertNotIn("image", graph["writer"]["inputs"])
        self.assertFalse(json.loads(graph["consistency_lora"]["inputs"]["loras"])[0]["enabled"])
        with self.assertRaisesRegex(image.ImageRequestError, "source image"):
            self.run_generate(model, [], {model: "workflow"}, edit_picture=True)

    def test_atlas_edits_sample_at_the_requested_size_in_both_qwen_workflows(self):
        refs = [reference(png_bytes((101, 173)))]
        for variant in ("turbo", "standard"):
            with self.subTest(variant=variant):
                model = image._load_comfy_workflow(variant).model
                _, graph = self.run_generate(
                    model, refs, {model: "workflow"}, workflow=variant, edit_picture=True,
                    use_requested_size=True, width=2048, height=1184,
                )
                size = graph["size"]["inputs"]
                self.assertEqual((size["width"], size["height"]), (2048, 1184))
                self.assertFalse(graph["edit_size"]["inputs"]["switch"])
                self.assertTrue(graph["writer_instruction"]["inputs"]["switch"])
                self.assertEqual(graph["encode"]["inputs"]["images.image_1"], ["gmlab_ref_1", 0])
                self.assertEqual(graph["save"]["inputs"]["images"], ["decode", 0])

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

    def test_character_identity_requires_a_reference_capable_model(self):
        with self.assertRaisesRegex(image.ImageRequestError, "character reference"):
            self.run_generate("sdxl", [reference(png_bytes())], {"sdxl": "checkpoint"}, require_references=True)
        self.upload.assert_not_called()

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
        with mock.patch.object(image, "IMAGE_STANDARD_EDIT_MAX_PIXELS", 20_000):
            source = image._prepare_reference(png_bytes((400, 200)), standard_edit_source=True)
        with Image.open(io.BytesIO(source)) as opened:
            self.assertEqual(opened.size, (200, 100))
        with self.assertRaises(image.ImageRequestError) as raised:
            image._prepare_reference(b"not an image")
        self.assertEqual(raised.exception.status_code, 400)
        with mock.patch.object(image, "IMAGE_REFERENCE_MAX_BYTES", 4):
            with self.assertRaises(image.ImageRequestError) as raised:
                image._reference_blobs([reference(b"123456789")])
        self.assertEqual(raised.exception.status_code, 413)
        with self.assertRaisesRegex(image.ImageRequestError, "at most"):
            image._reference_blobs([reference(b"a")] * 7)

    def test_debug_preview_uses_each_uploaded_png_after_resizing_and_flattening(self):
        from PIL import Image

        original = png_bytes((400, 200), (255, 0, 0, 0))
        captured = []
        with mock.patch.object(image, "IMAGE_REFERENCE_MAX_PIXELS", 10_000):
            image._upload_references([original], report_prepared=captured.append)
        uploaded = self.upload.call_args.args[0]
        self.assertNotEqual(uploaded, original)
        self.assertEqual(base64.b64decode(captured[0][0]), uploaded)
        with Image.open(io.BytesIO(uploaded)) as picture:
            self.assertLessEqual(picture.width * picture.height, 10_000)
            self.assertEqual(picture.getpixel((0, 0)), (255, 255, 255))

        self.upload.side_effect = ["first", image.ImageRequestError(503, "failed")]
        captured.clear()
        with self.assertRaises(image.ImageRequestError):
            image._upload_references([uploaded, original, original], report_prepared=captured.append)
        self.assertEqual(len(captured[0]), 2)
        self.assertIsNone(captured[0][0])
        self.assertEqual(base64.b64decode(captured[0][1]), self.upload.call_args.args[0])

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
