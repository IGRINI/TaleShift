import { useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { artPending, atlasGeneration, generationIssue, generationPayload } from "../atlasGeneration.js";
import useAtlasSummary from "../useAtlasSummary.js";
import AtlasGenerationFields from "./AtlasGenerationFields.jsx";
import AtlasArtFiles from "./AtlasArtFiles.jsx";
import AtlasArtStatus from "./AtlasArtStatus.jsx";
import ImageThumbnail from "./ImagePreview.jsx";

export function useWorldAtlasSetup(world, imageEnabled) {
  const id = world?.id || "";
  const summary = useAtlasSummary(id);
  const [edit, setEdit] = useState(null);
  const recipe = summary.data || world?.atlas_generation;
  const baseline = atlasGeneration({ ...recipe, seed: "" }, imageEnabled);
  const editing = edit?.id === id;
  const value = editing ? edit.value : baseline;
  const dirty = editing && JSON.stringify(generationPayload(value)) !== edit.baseline;
  function setValue(next) {
    setEdit({ id, value: next, revision: editing ? edit.revision : summary.data?.revision,
      baseline: editing ? edit.baseline : JSON.stringify(generationPayload(baseline)) });
  }
  function reload() { setEdit(null); summary.refresh(); }
  return {
    value, setValue, dirty, summary, reload, issue: generationIssue(value),
    revision: dirty ? edit.revision : summary.data?.revision,
    recipe: !id || dirty ? generationPayload(value) : undefined,
  };
}

export default function WorldAtlasSetup({ world, setup, disabled, imageEnabled, binding, onCreate, onOpen, prompt, onPrompt }) {
  const { t } = useTranslation("atlas");
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [conflict, setConflict] = useState(false);
  const { value, setValue, summary, issue } = setup;
  const data = summary.data;
  const id = world?.id;
  const working = disabled || Boolean(busy) || summary.loading;
  const pending = artPending(data?.art_status);
  const image = data?.art_url;
  async function generate(drawOnly) {
    if (working) return;
    setBusy(drawOnly ? "drawing" : "generating");
    setError("");
    try {
      if (!id) {
        const saved = await onCreate();
        if (saved) setup.reload();
        return;
      }
      const request = { ...binding, base_revision: setup.revision, art_direction: prompt || "" };
      const response = drawOnly
        ? await api.drawAtlas(id, { ...request, seed: data.seed, settings: data.settings })
        : await api.regenerateAtlas(id, { ...request, ...generationPayload(value) });
      if (response.httpStatus === 409) { setConflict(true); return; }
      if (!response.ok) throw new Error(response.error);
      setup.reload();
    } catch (e) { setError(e.message); }
    finally { setBusy(""); }
  }
  return <section className="world-inspector-section world-atlas-setup">
    <h3>{t("title")}</h3>
    <p className="atlas-note">{t("setup.intro")}</p>
    <AtlasGenerationFields value={value} onChange={setValue} currentSeed={data?.seed} imageEnabled={imageEnabled} disabled={working} />
    <label className="world-field"><span>{t("setup.artDirection")}</span>
      <textarea className="control" rows={2} value={prompt} onChange={e => onPrompt(e.target.value)}
        placeholder={t("setup.artPlaceholder")} disabled={working} /></label>
    {image && <ImageThumbnail className="world-visual-thumb" src={image} alt={t("illustration")} caption={t("setup.open")}
      onOpen={id && !working ? onOpen : undefined} />}
    <div className="atlas-setup-actions">
      <button type="button" className="btn" disabled={working || !!issue || conflict}
        onClick={() => generate(false)}>{t(!id ? "setup.createDraft" : data?.revision ? "regenerate" : "setup.generate")}</button>
      {id && <button type="button" className="btn" disabled={working || !imageEnabled || !data?.revision || pending || conflict || setup.dirty}
        onClick={() => generate(true)}>{t("draw")}</button>}
      {id && <button type="button" className="btn" disabled={working} onClick={onOpen}>{t("setup.open")}</button>}
    </div>
    {id && data?.revision && <AtlasArtFiles id={id} revision={data.revision} artDirection={prompt} binding={binding} dirty={setup.dirty}
      disabled={working || conflict} onBusy={setBusy} onError={setError}
      onConflict={() => setConflict(true)} onUploaded={summary.refresh} />}
    {busy && <p className="atlas-note" role="status">{t(busy)}</p>}
    <AtlasArtStatus state={data?.art_status} suppressFailure={busy || error || summary.error || conflict} />
    {conflict && <div role="alert" className="atlas-edit-error">
      <p>{t("manual.updated")}</p>
      <button type="button" className="btn small" onClick={() => { setup.reload(); setConflict(false); }}>{t("manual.reload")}</button>
    </div>}
    {(error || summary.error) && <p role="alert" className="notice notice--error">{error || summary.error}
      {summary.error && <button type="button" className="btn small" onClick={summary.refresh}>{t("retry")}</button>}</p>}
  </section>;
}
