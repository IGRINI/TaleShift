import os
import sys

sys.path.insert(0, os.path.dirname(sys.argv[1]))
import main as worker

original_synthesize = worker._handle_synthesize


def usable_reaction(audio):
    samples = audio.reshape(-1)
    if samples.numel() < 2 or not (samples.abs().max() > 0.00316):
        return False
    high_pass_power = samples.diff().square().mean()
    return bool(high_pass_power > samples.square().mean() * 0.01)


def synthesize(message, output):
    if not message.get("ref_audio") or not message.get("ref_text"):
        return original_synthesize(message, output)

    model = worker._load_model(output)
    from services.audio_dsp import apply_mastering, normalize_audio
    from services.tts_backend import generate_with_cached_ref

    def render(text):
        audio = generate_with_cached_ref(
            model,
            text=text,
            ref_audio=message["ref_audio"],
            ref_text=message["ref_text"],
            language=message["language"],
            num_step=message["num_step"],
            seed=message["seed"],
            instruct=message.get("instruct"),
            speed=message.get("speed", 1.0),
        )[0]
        return apply_mastering(audio, sample_rate=model.sampling_rate)

    with worker._heartbeating(output, "generating"):
        text = message["text"]
        reaction = message.get("reaction")
        audio = render(f"{reaction} {text}" if reaction else text)
        if reaction and not usable_reaction(audio):
            audio = render(text)
        audio = normalize_audio(audio, target_dBFS=-2.0)
        pcm, rate, count = worker._tensor_to_pcm_b64(audio, model.sampling_rate)
    worker._send(output, {
        "op": "audio",
        "audio_pcm_b64": pcm,
        "audio_format": "s16le",
        "sample_rate": rate,
        "n_samples": count,
    })


worker._handle_synthesize = synthesize
sys.exit(worker.main())
