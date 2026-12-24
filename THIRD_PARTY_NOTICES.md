# Third-party models and runtimes

TaleShift source code is licensed under Apache-2.0. Models, voice references and external
runtimes are separate works and keep their own licenses. `setup.ps1` downloads
them directly from the sources below; they are not relicensed by TaleShift.

| Component | Immutable source | Declared license |
|---|---|---|
| Qwen3 Embedding 0.6B | `Qwen/Qwen3-Embedding-0.6B@97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3` | Apache-2.0 |
| Jina Reranker v3 | `jinaai/jina-reranker-v3@10fb694fc21f7a710a563ff1eb977a460f3868e4` | CC BY-NC 4.0 |
| OpenAI Whisper Small | `openai/whisper-small@973afd24965f72e36ca33b3055d56a652f456b4d` | Apache-2.0 |
| OmniVoice runtime | [omnivoice 0.2.1](https://pypi.org/project/omnivoice/0.2.1/) | Apache-2.0 |
| OmniVoice weights | [k2-fsa/OmniVoice@c5fdb5ccb189668d56333f77ba2629f4cd7535f4](https://huggingface.co/k2-fsa/OmniVoice) | CC BY-NC |
| Qwen3 TTS 1.7B Base | `Qwen/Qwen3-TTS-12Hz-1.7B-Base@fd4b254389122332181a7c3db7f27e918eec64e3` | Apache-2.0 |
| faster-qwen3-tts and reference WAV files | `andimarafioti/faster-qwen3-tts@7cdef7e40195108b51a808f2ce5c7d5f3e235a79` | MIT repository |
| FLUX.2 Klein 4B NVFP4 | `black-forest-labs/FLUX.2-klein-4b-nvfp4@1db2b2f776c24b76f1122e5f69ab1949fc620068` | Apache-2.0 |
| FLUX.2 FP4 text encoder and VAE files | `Comfy-Org/vae-text-encorder-for-flux-klein-4b@a9e4ca87c16db4c4e1a16406a9ddb300ab0ae246` | No license declared by the repository |
| ComfyUI | `comfyanonymous/ComfyUI@1a510f04234e5a213d3985a1a54f65652623f4bc` | GPL-3.0 |
| Hugging Face Diffusers | `huggingface/diffusers@bd2c91958881b777260eedb1c3d61d01c03e800f` | Apache-2.0 |
| PyAV 18.0.0 and bundled media libraries | Python runtime wheel | PyAV: BSD-3-Clause; bundled libraries retain their upstream licenses |

The complete machine-readable list, file names, sizes and SHA-256 values is in
[`sidecar/models.json`](sidecar/models.json).

## Portrait previews

The server embeds [YuNet from OpenCV Zoo](https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet)
(`face_detection_yunet_2023mar.onnx`, SHA-256 `8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4`).
See the [MIT license](crates/gml-server/src/visuals/portrait/LICENSE-YuNet).
The test fixture is a detail from the public-domain NASA photograph of Eileen Collins
distributed with [scikit-image](https://scikit-image.org/docs/stable/api/skimage.data.html#skimage.data.astronaut).

## Important restrictions

Historical design notes in `docs/narrative-rules` discuss the rules of *Fate Condensed*, a product of Evil Hat
Productions, LLC, developed, authored and edited by PK Sullivan, Lara Turner,
Fred Hicks, Richard Bellingham, Robert Hanz and Sophie Lagacé. The notes include TaleShift examples for solo play.
[Fate Condensed](https://evilhat.com/product/fate-condensed/) ·
[Fate SRD](https://fate-srd.com/fate-condensed) ·
[Creative Commons Attribution 3.0 Unported](https://creativecommons.org/licenses/by/3.0/).

- `jina-reranker-v3` is licensed under CC BY-NC 4.0. Commercial use requires
  separate permission or a replacement reranker.
- The Comfy-Org repository used for the exact FP4 text encoder and VAE does not
  declare a license. Accepting the setup warning does not create a license
  grant. Do not redistribute or use these files commercially until their terms
  are clarified.
- The three reference WAV files are tracked by the MIT-licensed
  faster-qwen3-tts repository, but separate performer consent or voice rights
  are not documented there. Review those rights before public or commercial
  use of cloned voices.
- ComfyUI runs as a separate process and is downloaded into the local inference
  directory. If you redistribute ComfyUI itself, comply with GPL-3.0.

This notice is informational and is not legal advice. Always review the
upstream model cards and license texts before redistribution.
