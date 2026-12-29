import base64
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import image_generation as image
from comfy_workflow import component_defaults


def png_bytes(size=(64, 96), colour=(200, 40, 40, 255)):
    buffer = io.BytesIO()
    Image.new("RGBA", size, colour).save(buffer, "PNG")
    return buffer.getvalue()


def reference(blob):
    return base64.b64encode(blob).decode("ascii")


class ExternalComfyTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.h3 = component_defaults("h3")
        self.p = component_defaults("h3", "p-image-oss_w4a8.safetensors")
        self.qwen = component_defaults("qwen21")
        self.choices = {
            "UNETLoader": [self.h3["model"], self.p["model"], self.qwen["model"], "Qwenvy2.1.safetensors", "flux2"],
            "CLIPLoader": [self.h3["text_encoder"], self.p["text_encoder"], self.qwen["text_encoder"], "t5"],
            "VAELoader": [self.h3["vae"], self.p["vae"], self.qwen["vae"], "pixel_space"],
            "LoraLoaderModelOnly": ["style.safetensors"],
        }
        self.enterContext(mock.patch.multiple(image, IMAGE_ENABLED=True,
                                             _configured_url="http://127.0.0.1:8000",
                                             IMAGE_OUTPUT_DIR=self.root / "generated", _catalog_cache={}))
        self.enterContext(mock.patch.dict(image.STATE, warm_url=None, image_error=""))
        self.online = self.enterContext(mock.patch.object(image, "_image_server_up", return_value=True))
        self.queries = self.enterContext(mock.patch.object(image, "_model_choices",
                                         side_effect=lambda url, node, key: self.choices[node]))
        self.spawn = self.enterContext(mock.patch.object(image.subprocess, "Popen"))
        self.real_upload = image._comfy_upload
        self.upload = self.enterContext(mock.patch.object(image, "_comfy_upload",
                                        side_effect=lambda url, blob, name: f"gmlab/{name}"))
        self.source = png_bytes((323, 482))
        self.fetch = self.enterContext(mock.patch.object(image, "_fetch_image_blob", return_value=self.source))
        self.real_submit = image._submit_image_workflow
        self.submit = self.enterContext(mock.patch.object(image, "_submit_image_workflow", return_value=(
                    1.0, "success", [("out.png", "", "output")], {"status": {"messages": [
                        ["execution_start", {"timestamp": 1100}], ["execution_success", {"timestamp": 1850}]]}})))

    def request(self, **options):
        request = SimpleNamespace(prompt="a castle", family="h3", comfy_port=8189, model=None,
                                  text_encoder=None, vae=None, lora=None, lora_strength=1.0, lora_trigger="",
                                  megapixels=16, downscale_to_requested=False, require_references=False,
                                  edit_picture=None, use_requested_size=False, preserve_frame=False, steps=None, seed=7,
                                  width=160, height=240, batch=None, batch_size=None, cfg=None, references=[])
        vars(request).update(options)
        return request

    def test_taleshift_scenes_use_the_saved_pair_without_example_inputs(self):
        def node(kind, *values, mode=0):
            return {"type": kind, "widgets_values": values, "mode": mode}

        template = {"nodes": [
            node("UNETLoader", "story.safetensors", "default"),
            node("CLIPLoader", "encoder.safetensors", "minimax", "default"),
            node("VAELoader", "vae.safetensors"),
            node("PrimitiveStringMultiline", "SAMPLE PROMPT"),
            node("MiniMaxH3ImageConditioning"),
            node("KSampler", 99, "randomize", 6, 1, "lcm", "simple", 1),
            node("LoadLoraModel", 2, "disabled", 1, False, "watercolor", .5, True),
            node("ResolutionSelector", "2:3 (Portrait Photo)", 4, 32),
            node("ImageScaleToTotalPixels", "lanczos", 4, 32),
            *[node("LoadImage", "example.png", mode=4 if i else 0) for i in range(5)],
        ]}
        with mock.patch.object(image, "_comfy_get_json", return_value=template) as fetch:
            for count in (0, 1, 2, 5):
                self.upload.reset_mock()
                refs = [reference(png_bytes(colour=(20 + 30 * i, 0, 255, 255))) for i in range(count)]
                prompt = "Man from <Image 1> gives Woman from <Image 2> a rose." if count >= 2 else "a castle"
                result = image.generate(self.request(taleshift_scene=True, comfy_port=8188,
                    prompt=prompt, references=refs))
                self.assertEqual(result["references_used"], count)
                self.assertIn("TaleShift%2F03" if count else "TaleShift%2F01", fetch.call_args.args[1])
                endpoint, graph, _ = self.submit.call_args.args
                self.assertEqual(endpoint, "http://127.0.0.1:8188")
                self.assertEqual(graph["size"]["class_type"], "GetImageSize" if count else "ResolutionSelector")
                self.assertEqual(graph["sample"]["inputs"]["seed"], 7)
                self.assertEqual(graph["loras"]["inputs"]["loras.0.lora_name"], "watercolor")
                self.assertEqual(graph["encode"]["inputs"]["prompt"], prompt)
                slots = [i for i in graph["encode"]["inputs"] if i.startswith("images.")]
                self.assertEqual(slots, [f"images.image_{i}" for i in range(count)])
                self.assertEqual(self.upload.call_count, count)
                for i, call in enumerate(self.upload.call_args_list):
                    with Image.open(io.BytesIO(call.args[1])) as uploaded:
                        self.assertEqual(uploaded.getpixel((0, 0))[0], 20 + 30 * i)
                    self.assertEqual(graph[f"ref_{i}"]["inputs"]["image"], f"gmlab/{call.args[2]}")
                    self.assertEqual(graph["encode"]["inputs"][slots[i]], [f"ref_{i}", 0])
                self.assertNotIn("example.png", json.dumps(graph))
                self.assertNotIn("SAMPLE PROMPT", json.dumps(graph))
            with self.assertRaisesRegex(image.ImageRequestError, "at most 5"):
                image.generate(self.request(taleshift_scene=True, references=[reference(self.source)] * 6))
        self.queries.assert_not_called()
        self.spawn.assert_not_called()

    def test_port_override_preserves_scheme_host_and_base_path(self):
        with mock.patch.object(image, "_configured_url", "https://[::1]:8000/comfy/"):
            self.assertEqual(image._endpoint(None).url, "https://[::1]:8000/comfy")
            self.assertEqual(image._endpoint(8189).url, "https://[::1]:8189/comfy")
            for bad in (0, 65536):
                with self.assertRaisesRegex(image.ImageRequestError, "port"):
                    image._endpoint(bad)

    def test_discovery_uses_the_port_and_family_even_while_generation_disabled(self):
        endpoint = image._endpoint(8189)
        with mock.patch.object(image, "IMAGE_ENABLED", False):
            self.assertFalse(image.status("h3", 8189)["up"])
            h3 = image.model_catalog("h3", endpoint).options()
            qwen = image.model_catalog("qwen21", endpoint).options()
        self.assertEqual(h3["diffusion_models"], [self.h3["model"], self.p["model"]])
        self.assertEqual(h3["model_defaults"][self.p["model"]]["vae"], self.p["vae"])
        self.assertEqual(qwen["models"], [self.qwen["model"], "Qwenvy2.1.safetensors"])
        self.assertEqual(qwen["text_encoders"], [self.qwen["text_encoder"]])
        self.assertEqual(qwen["vaes"], [self.qwen["vae"]])
        self.assertEqual(qwen["loras"], ["style.safetensors"])
        self.assertEqual(qwen["default_steps"], 25)
        self.assertEqual((h3["max_references"], qwen["max_references"]), (8, 6))
        self.assertEqual(self.queries.call_count, 8)
        image.model_catalog("h3", endpoint)
        self.assertEqual(self.queries.call_count, 8)
        image.model_catalog("h3", image._endpoint(8188))
        self.assertEqual(self.queries.call_count, 12)
        self.assertEqual(self.queries.call_args.args[0], "http://127.0.0.1:8188")

    def test_all_remote_operations_stay_on_the_requested_port_and_use_p_image_defaults(self):
        reference_images = [reference(png_bytes(colour=(0, i, 255, 255))) for i in range(8)]
        stages = []
        req = self.request(model=self.p["model"], references=reference_images, lora="style.safetensors",
                           lora_trigger="castle-style", lora_strength=0.4)
        result = image.generate(req, stages.append)
        url, graph, _ = self.submit.call_args.args
        self.assertEqual(url, "http://127.0.0.1:8189")
        for recorded in (self.queries, self.online, self.upload, self.fetch):
            self.assertTrue(all(call.args[0] == url for call in recorded.call_args_list))
        self.spawn.assert_not_called()
        self.assertEqual(result["text_encoder"], self.p["text_encoder"])
        self.assertEqual(result["vae"], self.p["vae"])
        self.assertEqual(result["references_used"], 8)
        self.assertEqual(result["steps"], 8)
        self.assertEqual(graph["encode"]["inputs"]["prompt"], "a castle castle-style")
        self.assertEqual(graph["lora"]["inputs"]["strength_model"], 0.4)
        self.assertEqual(result["comfy_execution_ms"], 750)
        self.assertEqual((result["width"], result["height"]), (323, 482))
        self.assertEqual(stages, ["models", "worker_queue", "references", "workflow", "comfy_submit", "save_file"])
        self.assertEqual(image.generated_image_path(result["run_id"], "image_0.png").read_bytes(), self.source)

    def test_downscales_each_batch_image_to_requested_size_after_latent_rounding(self):
        self.submit.return_value = (1, "success", [("a.png", "", "output"), ("b.png", "", "output")], {})
        self.fetch.side_effect = [png_bytes((323, 482)), png_bytes((321, 477))]
        result = image.generate(self.request(downscale_to_requested=True, batch=2))
        self.assertEqual((result["width"], result["height"]), (160, 240))
        for item in result["images"]:
            path = image.generated_image_path(result["run_id"], item["filename"])
            self.assertEqual(path.stat().st_size, item["bytes"])
            with Image.open(path) as output:
                self.assertEqual(output.size, (160, 240))

    def test_downscale_is_postprocessing_and_keeps_the_same_edit_graph(self):
        for family in ("qwen21", "h3"):
            with self.subTest(family=family):
                request = self.request(family=family, references=[reference(png_bytes())], edit_picture=True)
                raw = image.generate(request)
                graph = self.submit.call_args.args[1]
                request.downscale_to_requested = True
                small = image.generate(request)
                downsized_graph = self.submit.call_args.args[1]
                graph["save"]["inputs"].pop("filename_prefix")
                downsized_graph["save"]["inputs"].pop("filename_prefix")
                self.assertEqual(graph, downsized_graph)
                self.assertEqual((raw["width"], raw["height"]), (323, 482))
                self.assertEqual((small["width"], small["height"]), (160, 240))

    def test_portrait_with_a_reference_preserves_both_edges_when_downscaled(self):
        source = Image.new("RGB", (480, 240))
        source.paste("red", (0, 0, 24, 240))
        source.paste("blue", (456, 0, 480, 240))
        blob = io.BytesIO()
        source.save(blob, "PNG")
        self.fetch.return_value = blob.getvalue()
        result = image.generate(self.request(family="qwen21", references=[reference(png_bytes())],
                                width=160, height=120, edit_picture=True, use_requested_size=True,
                                preserve_frame=True, downscale_to_requested=True))
        graph = self.submit.call_args.args[1]
        self.assertEqual(graph["size"]["inputs"], {"width": 160, "height": 120, "batch_size": 1})
        with Image.open(image.generated_image_path(result["run_id"], "image_0.png")) as output:
            self.assertEqual(output.size, (160, 80))
            self.assertEqual(output.getpixel((0, 40)), (255, 0, 0))
            self.assertEqual(output.getpixel((159, 40)), (0, 0, 255))

    def test_downscale_never_enlarges_small_or_narrow_images(self):
        small = png_bytes((98, 120))
        self.assertEqual(image._output_image(small, 160, 240, True), (small, (98, 120)))
        self.assertEqual(image._output_image(png_bytes((100, 480)), 160, 240, True)[1], (50, 240))

    def test_missing_batch_output_cleans_up_partial_files(self):
        self.submit.return_value = (1, "success", [("a", "", "output"), ("b", "", "output")], {})
        self.fetch.side_effect = [self.source, OSError("disconnected")]
        with self.assertRaises(OSError):
            image.generate(self.request(batch=2))
        self.assertEqual(list(image.IMAGE_OUTPUT_DIR.iterdir()), [])

    def test_qwen_uses_requested_steps_and_references_for_new_compositions(self):
        result = image.generate(self.request(family="qwen21", steps=9, references=[reference(png_bytes())],
                                             edit_picture=False, lora_trigger="unused"))
        graph = self.submit.call_args.args[1]
        self.assertEqual(result["steps"], 9)
        self.assertEqual(graph["sample"]["inputs"]["steps"], 9)
        self.assertIn("images.image_1", graph["encode"]["inputs"])
        self.assertEqual(graph["sample"]["inputs"]["latent_image"], ["size", 0])
        self.assertEqual(graph["encode"]["inputs"]["prompt"], "a castle")
        self.assertNotIn("lora", graph)
        result = image.generate(self.request(family="qwen21", steps=0))
        self.assertEqual(result["steps"], 25)

    def test_invalid_or_incompatible_explicit_settings_fail_before_enqueue(self):
        for options, message in [
            ({"model": self.qwen["model"]}, "diffusion model"),
            ({"text_encoder": self.qwen["text_encoder"]}, "text encoder"),
            ({"model": self.p["model"], "text_encoder": self.h3["text_encoder"]}, "text encoder"),
            ({"model": self.h3["model"], "vae": self.p["vae"]}, "VAE"),
            ({"vae": "missing"}, "VAE"),
            ({"lora": "missing"}, "LoRA"),
            ({"lora_strength": 1.01}, "strength"),
            ({"megapixels": 17}, "megapixels"),
            ({"require_references": True}, "source image"),
            ({"edit_picture": True}, "source image"),
            ({"family": "qwen21", "references": ["invalid"] * 7}, "at most 6"),
            ({"references": ["invalid"] * 9}, "at most 8"),
            ({"references": ["invalid"]}, "base64"),
        ]:
            with self.subTest(options=options), self.assertRaisesRegex(image.ImageRequestError, message):
                image.generate(self.request(**options))
        self.upload.assert_not_called()
        self.submit.assert_not_called()

    def test_managed_klein_is_only_used_on_the_installed_port(self):
        (self.root / "main.py").touch()
        with mock.patch.multiple(image, _configured_url="", IMAGE_PYTHON=self.root / "main.py",
                                 IMAGE_COMFY_DIR=self.root, IMAGE_COMFY_PORT=8188):
            self.assertTrue(image._endpoint(None).managed)
            self.assertFalse(image._endpoint(8189).managed)
            managed = image.model_catalog("h3", image._endpoint(8188)).options()
            self.assertEqual(managed["family"], "managed")
            self.assertEqual(managed["models"], ["nvfp4"])
            with mock.patch.object(image, "_ensure_image_server"), mock.patch.object(image, "_delete_comfy_outputs"):
                result = image.generate(self.request(comfy_port=8188, references=[reference(png_bytes())]))
                self.assertEqual(result["model"], "nvfp4")
                self.assertIn("ref_latent_1", self.submit.call_args.args[1])
                with self.assertRaisesRegex(image.ImageRequestError, "is not available"):
                    image.generate(self.request(comfy_port=8188, model=self.h3["model"]))

    def test_offline_comfy_recovers_without_spawning_a_process(self):
        self.online.return_value = False
        self.assertIn("8189", image.status("h3", 8189)["error"])
        self.online.return_value = True
        self.assertTrue(image.start("h3", 8189)["image"]["up"])
        self.spawn.assert_not_called()

    def test_debug_preview_uses_each_uploaded_png_after_resizing_and_flattening(self):
        original = png_bytes((400, 200), (255, 0, 0, 0))
        captured = []
        with mock.patch.object(image, "IMAGE_REFERENCE_MAX_PIXELS", 10_000):
            image._upload_references("http://comfy", [original], report_prepared=captured.append)
        uploaded = self.upload.call_args.args[1]
        self.assertNotEqual(uploaded, original)
        self.assertEqual(base64.b64decode(captured[0][0]), uploaded)
        with Image.open(io.BytesIO(uploaded)) as picture:
            self.assertLessEqual(picture.width * picture.height, 10_000)
            self.assertEqual(picture.getpixel((0, 0)), (255, 255, 255))

        self.upload.side_effect = ["first", image.ImageRequestError(503, "failed")]
        captured.clear()
        with self.assertRaises(image.ImageRequestError):
            image._upload_references("http://comfy", [uploaded, original, original], report_prepared=captured.append)
        self.assertEqual(captured, [[None]])

    def test_upload_posts_multipart_and_returns_the_comfy_relative_name(self):
        response = io.BytesIO(json.dumps({"name": "stored.png", "subfolder": "gmlab", "type": "input"}).encode())
        with mock.patch.object(image.urllib.request, "urlopen", return_value=response) as opened:
            name = self.real_upload("http://localhost:8189/comfy", b"png-bytes", "ref.png")
        request = opened.call_args.args[0]
        self.assertEqual(name, "gmlab/stored.png")
        self.assertEqual(request.full_url, "http://localhost:8189/comfy/upload/image")
        self.assertIn("multipart/form-data", request.get_header("Content-type"))
        self.assertIn(b'filename="ref.png"', request.data)
        self.assertIn(b"png-bytes", request.data)

    def test_comfy_progress_waits_for_this_prompt_to_run(self):
        complete = {"job": {"status": {"status_str": "success"}, "outputs": {
            "save": {"images": [{"filename": "result.png"}]}
        }}}
        history = iter([{}, {}, complete])
        queue = iter([{"queue_running": [[1, "other"]]}, {"queue_running": [[2, "job"]]}])
        def result(url, path, **_):
            return next(queue) if path == "/queue" else next(history)

        stages = []
        with mock.patch.object(image, "_comfy_post", return_value={"prompt_id": "job"}), \
                mock.patch.object(image, "_comfy_get_json", side_effect=result), \
                mock.patch.object(image.time, "sleep"), \
                mock.patch.object(image.time, "monotonic", side_effect=range(100)):
            _, status, images, _ = self.real_submit("http://localhost:8189", {}, stages.append)
        self.assertEqual(stages, ["comfy_queue", "rendering"])
        self.assertEqual(status, "success")
        self.assertEqual(images, [("result.png", "", "output")])
