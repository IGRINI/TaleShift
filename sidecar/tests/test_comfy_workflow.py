import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from comfy_workflow import build_workflow


class ComfyWorkflowTests(unittest.TestCase):
    def graph(self, family, **options):
        options = {"width": 960, "height": 640, "seed": 13, "prompt": "Stone gate",
                   "references": [], "run_id": "test", **options}
        graph = build_workflow(family=family, **options)
        reached = set()

        def visit(key):
            if key not in reached:
                reached.add(key)
                for value in graph[key]["inputs"].values():
                    if isinstance(value, list):
                        visit(value[0])

        for key, node in graph.items():
            if node["class_type"] == "SaveImage":
                visit(key)
        self.assertEqual(set(graph), reached)
        return graph

    def test_h3_text_canvas_matches_source_megapixel_units(self):
        g = self.graph("h3", width=512, height=512, steps=1, batch=2)
        encode = g["encode"]["inputs"]
        self.assertEqual((4096, 4096), (encode["width"], encode["height"]))
        self.assertEqual("lcm", g["sample"]["inputs"]["sampler_name"])
        self.assertEqual(6, g["sample"]["inputs"]["steps"])
        self.assertEqual({"samples": ["encode", 1], "amount": 2}, g["batch"]["inputs"])
        small = self.graph("h3", width=768, height=512, megapixels=1)["encode"]["inputs"]
        self.assertEqual((1248, 832), (small["width"], small["height"]))
        for mp in (0, 17):
            with self.assertRaisesRegex(ValueError, "megapixels"):
                self.graph("h3", megapixels=mp)

    def test_h3_edit_pins_components_lora_and_all_eight_references(self):
        refs = [f"ref-{n}.png" for n in range(8)]
        g = self.graph("h3", model="int8.safetensors", text_encoder="clip.safetensors", vae="vae.safetensors",
                       references=refs, megapixels=9, lora="style.safetensors", lora_strength=0.4,
                       lora_trigger="drawStyle")
        self.assertEqual("int8.safetensors", g["model"]["inputs"]["unet_name"])
        self.assertEqual("clip.safetensors", g["clip"]["inputs"]["clip_name"])
        self.assertEqual("vae.safetensors", g["vae"]["inputs"]["vae_name"])
        self.assertEqual("LoraLoaderBypassModelOnly", g["lora"]["class_type"])
        self.assertEqual(0.4, g["lora"]["inputs"]["strength_model"])
        self.assertEqual(["lora", 0], g["sample"]["inputs"]["model"])
        self.assertEqual("euler", g["sample"]["inputs"]["sampler_name"])
        self.assertEqual("Stone gate drawStyle", g["encode"]["inputs"]["prompt"])
        self.assertEqual(9, g["source_scale"]["inputs"]["megapixels"])
        for i, value in enumerate(refs):
            node, _ = g["encode"]["inputs"][f"images.image_{i}"]
            self.assertEqual(value, g[node]["inputs"]["image"])
        with self.assertRaisesRegex(ValueError, "8 references"):
            self.graph("h3", references=refs + ["extra.png"])

    def test_p_image_uses_its_encoder_vae_reference_slots_and_distilled_schedule(self):
        g = self.graph("h3", model="p-image-oss_w4a8.safetensors", references=["castle.png"] * 8,
                       lora="style.safetensors", batch=2, use_requested_size=True)
        self.assertEqual("p-image-oss_text_encoder_int8_convrot.safetensors", g["clip"]["inputs"]["clip_name"])
        self.assertEqual("p-image-oss_vae_int8_convrot.safetensors", g["vae"]["inputs"]["vae_name"])
        self.assertEqual("PH3ImageConditioning", g["encode"]["class_type"])
        self.assertEqual(["ref_8", 0], g["encode"]["inputs"]["images.image_8"])
        self.assertNotIn("images.image_0", g["encode"]["inputs"])
        self.assertNotIn("source_scale", g)
        self.assertEqual(["lora", 0], g["shift"]["inputs"]["model"])
        self.assertEqual("SamplerCustomAdvanced", g["sample"]["class_type"])
        self.assertEqual(9, len(g["sigmas"]["inputs"]["sigmas"].split(",")))
        self.assertEqual(14, g["noise_1"]["inputs"]["noise_seed"])
        self.assertEqual(["decode_1", 0], g["save_1"]["inputs"]["images"])
        renamed = self.graph("h3", model="P-Image-OSS/custom.safetensors")
        self.assertEqual("PH3ImageConditioning", renamed["encode"]["class_type"])

    def test_qwen_uses_requested_steps_and_source_specific_guidance(self):
        plain = self.graph("qwen21", lora="none", lora_trigger="ignored", batch=2)
        self.assertNotIn("cache", plain)
        self.assertNotIn("lora", plain)
        self.assertEqual("Stone gate", plain["encode"]["inputs"]["prompt"])
        self.assertEqual(25, plain["sample"]["inputs"]["steps"])
        self.assertEqual(3, plain["sample"]["inputs"]["cfg"])
        self.assertEqual(2, plain["size"]["inputs"]["batch_size"])
        g = self.graph("qwen21", steps=11, references=["house.png"] * 6, lora="style.safetensors")
        self.assertEqual(["ref_6", 0], g["encode"]["inputs"]["images.image_6"])
        self.assertEqual("LoraLoaderModelOnly", g["lora"]["class_type"])
        self.assertEqual(["lora", 0], g["cache"]["inputs"]["model"])
        self.assertEqual(["cache", 0], g["sample"]["inputs"]["model"])
        self.assertEqual(["encode", 2], g["sample"]["inputs"]["latent_image"])
        self.assertEqual(1, g["sample"]["inputs"]["cfg"])
        self.assertEqual(11, g["sample"]["inputs"]["steps"])
        with self.assertRaisesRegex(ValueError, "6 references"):
            self.graph("qwen21", references=["house.png"] * 7)
        requested = self.graph("qwen21", references=["house.png"], use_requested_size=True)
        self.assertEqual({"width": 960, "height": 640, "batch_size": 1}, requested["size"]["inputs"])
        self.assertEqual(["size", 0], requested["sample"]["inputs"]["latent_image"])
