import { useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import { artPending, atlasGeneration, generationIssue, generationPayload } from "../atlasGeneration.js";
import useAtlasSummary from "../useAtlasSummary.js";
import AtlasGenerationFields, { AtlasScale } from "./AtlasGenerationFields.jsx";
import AtlasArtFiles from "./AtlasArtFiles.jsx";
import AtlasArtStatus from "./AtlasArtStatus.jsx";
import ImageThumbnail from "./ImagePreview.jsx";

export function useWorldAtlasSetup(world, imageEnabled) {
  const id = world?.id || "";
  const summary = useAtlasSummary(id);
  const [edit, setEdit] = useState(null);
  const recipe = summary.data || world?.atlas_generation;
  const baseline = atlasGeneration({ ...recipe, seed: "" }, imageEnabled);
  const editing = !id && edit?.id === id;
  const value = editing ? edit.value : baseline;
  const dirty = editing && JSON.stringify(generationPayload(value)) !== edit.baseline;
  function setValue(next) {
    setEdit({ id, value: next,
      baseline: editing ? edit.baseline : JSON.stringify(generationPayload(baseline)) });
  }
  function reload() { setEdit(null); summary.refresh(); }
  return {
    value, setValue, dirty, summary, reload, issue: id ? null : generationIssue(value),
    revision: summary.data?.revision,
    recipe: !id ? generationPayload(value) : undefined,
  };
}

export default function WorldAtlasSetup({ world, setup, disabled, imageEnabled, binding, onOpen, prompt, onPrompt }) {
  const { t } = useTranslation("atlas");
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [conflict, setConflict] = useState(false);
  const { value, setValue, summary } = setup;
  const data = summary.data;
  const id = world?.id;
  const working = disabled || Boolean(busy) || summary.loading;
  const pending = artPending(data?.art_status);
  const image = data?.art_url;
  async function draw() {
    if (working || !id || !data?.revision) return;
    setBusy("drawing");
    setError("");
    try {
      const response = await api.drawAtlas(id, {
        ...binding, base_revision: data.revision, art_direction: prompt || "", seed: data.seed, settings: data.settings,
      });
      if (response.httpStatus === 409) { setConflict(true); return; }
      if (!response.ok) throw new Error(response.error);
      setup.reload();
    } catch (e) { setError(e.message); }
    finally { setBusy(""); }
  }
  return <section className="world-inspector-section world-atlas-setup">
    <h3>{t("title")}</h3>
    <p className="atlas-note">{t(id ? "setup.established" : "setup.intro")}</p>
    {id ? data && <AtlasScale settings={data.settings} />
      : <AtlasGenerationFields value={value} onChange={setValue} imageEnabled={imageEnabled} disabled={working} />}
    <label className="world-field"><span>{t("setup.artDirection")}</span>
      <textarea className="control" rows={2} value={prompt} onChange={e => onPrompt(e.target.value)}
        placeholder={t("setup.artPlaceholder")} disabled={working} /></label>
    {image && <ImageThumbnail className="world-visual-thumb" src={image} alt={t("illustration")} caption={t("setup.open")}
      onOpen={id && !working ? onOpen : undefined} />}
    <div className="atlas-setup-actions">
      {id && <button type="button" className="btn" disabled={working || !imageEnabled || !data?.revision || pending || conflict}
        onClick={draw}>{t("draw")}</button>}
      {id && <button type="button" className="btn" disabled={working} onClick={onOpen}>{t("setup.open")}</button>}
    </div>
    {id && data?.revision && <AtlasArtFiles id={id} revision={data.revision} artDirection={prompt} binding={binding}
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
