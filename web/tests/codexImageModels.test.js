import test from "node:test";
import assert from "node:assert/strict";
import { codexImageModels, normalizeModels } from "../src/connectorCatalog.js";

test("image model options follow only the current Codex OAuth catalog", () => {
  const models = normalizeModels([], {
    codex: [
      { id: "gpt-image-2" },
      { id: "catalog-b" },
      { id: "disabled", selectable: false },
      { id: "configured", configured_fallback: true },
      { id: "catalog-a" },
    ],
    xai: [{ id: "other" }],
  });
  const ids = rows => codexImageModels(rows, "gpt-image-2").map(row => row.id);
  assert.deepEqual(ids(models), ["catalog-b", "catalog-a"]);
  assert.deepEqual(ids([{ id: "untagged" }]), []);
  assert.deepEqual(ids(normalizeModels([], [{ id: "new" }], "codex")), ["new"]);
});
