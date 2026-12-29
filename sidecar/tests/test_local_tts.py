import asyncio
import os
import sys
import unittest
from importlib.util import find_spec
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

runtime = all(find_spec(name) for name in ("fastapi", "httpx", "numpy", "soundfile", "torch"))
if runtime:
    import httpx
    from starlette.requests import ClientDisconnect

    with (
        patch.dict(os.environ, EMBEDDER_ENABLED="0", RERANKER_ENABLED="0", STT_ENABLED="0",
                   TTS_ENABLED="1", GMLAB_SIDECAR_LOG=os.devnull),
        patch.object(sys, "stdout"), patch.object(sys, "stderr"),
    ):
        import serve


class Voice:
    sample_rate = 24000

    def generate_voice_clone(self, **kwargs):
        return [[0.25, -0.25]], self.sample_rate

    def generate_voice_clone_streaming(self, **kwargs):
        yield [0.25, -0.25], self.sample_rate, None


@unittest.skipUnless(runtime, "run with the managed sidecar interpreter")
class LocalTtsTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.expiry = asyncio.Event()

        async def sleep(seconds):
            self.assertEqual(seconds, 300)
            await self.expiry.wait()

        clock = self.enterContext(patch.object(serve, "asyncio", wraps=asyncio))
        clock.sleep = sleep
        self.enterContext(patch.object(serve, "_TTS_LOCK_TIMEOUT", 0.2))
        self.enterContext(patch.multiple(serve.image, IMAGE_ENABLED=False, shutdown=Mock()))
        self.enterContext(patch.dict(serve.STATE))
        self.load = self.enterContext(patch.object(serve, "_load_tts", side_effect=Voice))
        self.free = self.enterContext(patch.object(serve.torch.cuda, "empty_cache"))
        await self.enterAsyncContext(serve.lifespan(serve.app))
        self.engine = serve.STATE["tts"]
        self.client = await self.enterAsyncContext(httpx.AsyncClient(
            transport=httpx.ASGITransport(app=serve.app), base_url="http://test"
        ))

    async def expire(self):
        self.expiry.set()
        await asyncio.wait_for(self.engine.timer, timeout=5)
        self.expiry.clear()
        self.assertIsNone(self.engine.model)

    async def test_idle_keeps_service_available_and_reloads_for_wav_and_stream(self):
        await self.expire()
        self.free.assert_called_once()
        status = (await self.client.get("/health")).json()["tts"]
        self.assertTrue(status["up"])
        self.assertFalse(status["warm"])
        self.assertEqual((await self.client.post("/speak", json={"text": " "})).status_code, 400)
        self.assertEqual(self.load.call_count, 1)
        wav = await self.client.post("/speak", json={"text": "Hello"})
        self.assertTrue(wav.content.startswith(b"RIFF"))
        await self.expire()
        pcm = await self.client.post("/speak_stream", json={"text": "Hello"})
        self.assertEqual(pcm.headers["X-Sample-Rate"], "24000")
        self.assertEqual(len(pcm.content), 4)
        self.assertEqual(self.load.call_count, 3)
        await self.expire()

    async def test_activity_cancels_old_timer_and_rearms_after_completion(self):
        previous = self.engine.timer
        async with self.engine.use() as model:
            self.expiry.set()
            await asyncio.sleep(0)
            self.assertTrue(previous.cancelled())
            self.assertIs(self.engine.model, model)
            self.expiry.clear()
        self.assertIsNot(previous, self.engine.timer)
        await self.expire()
        self.free.assert_called_once()

    async def test_stream_disconnect_before_first_chunk_releases_model(self):
        async def receive():
            return {"type": "http.request", "body": b'{"text":"Hello"}'}

        async def send(message):
            self.assertEqual(message["type"], "http.response.start")
            self.assertEqual(message["status"], 200)
            self.assertTrue(self.engine.timer.cancelled())
            raise OSError("client disconnected")

        scope = {"type": "http", "asgi": {"spec_version": "2.4"}, "method": "POST",
                 "path": "/speak_stream", "query_string": b"",
                 "headers": [(b"content-type", b"application/json")]}
        with self.assertRaises(ClientDisconnect):
            await serve.app(scope, receive, send)
        await self.expire()
        self.assertEqual((await self.client.post("/speak", json={"text": "Hi"})).status_code, 200)

    async def test_failed_reload_unlocks_for_retry(self):
        await self.expire()
        self.load.side_effect = [RuntimeError("out of memory"), Voice()]
        failed = await self.client.post("/speak_stream", json={"text": "Hello"})
        self.assertEqual(failed.status_code, 503)
        retried = await self.client.post("/speak", json={"text": "Hello"})
        self.assertEqual(retried.status_code, 200)
