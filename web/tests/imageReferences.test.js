import test from "node:test";
import assert from "node:assert/strict";
import { ImageReferenceError, prepareImageReferences } from "../src/imageReferences.js";

function install(t, name, value) {
  const previous = Object.getOwnPropertyDescriptor(globalThis, name);
  t.after(() => previous ? Object.defineProperty(globalThis, name, previous) : delete globalThis[name]);
  Object.defineProperty(globalThis, name, { value, configurable: true });
}

function installReader(t) {
  install(t, "FileReader", class {
    readAsDataURL(blob) {
      this.result = "data:image/png;base64," + blob.payload;
      this.onload();
    }
  });
}

test("references within the total budget pass through untouched and in order", async t => {
  installReader(t);
  install(t, "createImageBitmap", () => assert.fail("Unexpected decode"));
  const files = [{ size: 23 * 1024 * 1024, payload: "first" }, { size: 1024 * 1024, payload: "second" }];
  assert.deepEqual(await prepareImageReferences(files), ["first", "second"]);
});

test("an oversized batch keeps small originals and prepares large references one at a time", async t => {
  installReader(t);
  let open = 0;
  install(t, "createImageBitmap", async file => {
    assert.equal(open++, 0);
    return { width: 4096, height: 2048, name: file.name, close() { open--; } };
  });
  install(t, "document", {
    createElement() {
      let payload;
      return {
        getContext: () => ({ fillRect() {}, drawImage(image) { payload = image.name; } }),
        toBlob(callback, type) {
          assert.ok(this.width * this.height <= 1_100_000);
          assert.ok(Math.abs(this.width / this.height - 2) < 0.01);
          callback({ size: type === "image/png" ? 4 * 1024 * 1024 : 1024 * 1024, payload: type + "/" + payload });
        },
      };
    },
  });
  const files = Array.from({ length: 8 }, (_, i) => ({ name: String(i), size: 20 * 1024 * 1024, type: "image/png" }));
  files[2] = { size: 100, payload: "original" };
  assert.deepEqual(await prepareImageReferences(files),
    files.map((file, i) => i === 2 ? "original" : "image/jpeg/" + file.name));
  assert.equal(open, 0);
});

test("an oversized unreadable reference identifies the source file", async t => {
  install(t, "createImageBitmap", async () => { throw new Error("decode"); });
  await assert.rejects(prepareImageReferences([{ size: 36 * 1024 * 1024, name: "broken.png" }]),
    error => error instanceof ImageReferenceError && error.message === "broken.png");
});
