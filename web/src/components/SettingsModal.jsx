import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useDevSettings, setDeveloperMode, setFlag, FLAG_META } from "../devSettings.js";
import { DEFAULT_MINI_TRANSPARENCY, setMiniTransparency, useMiniTransparency } from "../interfaceSettings.js";
import { isNativeMini, windowAction } from "../mini.js";
import { availableLanguages, DEFAULT_LANGUAGE, resolveUiLanguage, setUiLanguage } from "../i18n/index.js";
import { connectorAuthenticated, connectorById, connectorIdOf, modelIdOf, modelLabel, modelsForConnector } from "../connectorCatalog.js";
import { changedSettings, effortPatch, roleChoices, roleModel } from "../settingsDraft.js";
import { contextThresholds } from "../chapterBudget.js";
import Icon from "./Icon.jsx";
import NarratorPicker from "./NarratorPicker.jsx";
import ImageStyleField from "./ImageStyleField.jsx";
import OpenAIKeyFields, { useOpenAIKey } from "./OpenAIKeyFields.jsx";
import ImageModelFields from "./ImageModelFields.jsx";
import ImagePromptFields from "./ImagePromptFields.jsx";
import LootSettings from "./LootSettings.jsx";
import NarrationStyleField from "./NarrationStyleField.jsx";
import TokenCounter from "./TokenCounter.jsx";
import "./settings.css";

function Field({ label, hint, children, toggle = false }) {
  return (
    <label className={toggle ? "field check-field toggle-field" : "field"}>
      <span className="toggle-label">
        {label}
        {hint && <small>{hint}</small>}
      </span>
      {children}
    </label>
  );
}

function Toggle({ checked, onChange, disabled, ...props }) {
  return (
    <Field {...props} toggle>
      <input type="checkbox" checked={!!checked} disabled={disabled}
        onChange={event => onChange(event.target.checked)} />
    </Field>
  );
}

function Choice({ value, options, onChange, labelFor, disabled, ...props }) {
  const { t } = useTranslation("settings");
  return (
    <Field {...props}>
      <select value={value} disabled={disabled} onChange={event => onChange(event.target.value)}>
        {options.map(id => (
          <option value={id} key={id}>{labelFor ? labelFor(id) : t("values." + id, { defaultValue: id })}</option>
        ))}
      </select>
    </Field>
  );
}

function Rating({ kind, draft, settingsOptions, set }) {
  const { t } = useTranslation("settings");
  const key = kind === "gm" ? "gm_content_rating" : "image_content_rating";
  return (
    <Choice label={t("contentRating." + kind)} hint={t("contentRating." + kind + "Hint")}
      value={draft[key] || "safe"} options={settingsOptions.content_ratings || ["safe", "adult"]}
      labelFor={value => t("contentRating." + value)} onChange={value => set({ [key]: value })} />
  );
}

function RomanceSettings({ draft, set, connectors, models, onEnsureConnectorModels }) {
  const { t } = useTranslation("settings");
  const connector = connectorById(connectors, "xai");
  const connected = connector && connectorAuthenticated(connector);
  const choices = modelsForConnector(models, "xai");
  const selected = draft.romance_model || "grok-4.7";
  const enabled = draft.gm_content_rating === "adult";
  useEffect(() => {
    if (connected) onEnsureConnectorModels?.("xai");
  }, [connected, onEnsureConnectorModels]);
  return (
    <>
      <Toggle label={t("mode21Plus.cheat")} hint={t("mode21Plus.cheatHint")}
        checked={draft.lustful_cheat} onChange={lustful_cheat => set({ lustful_cheat })} />
      <Field label={t("mode21Plus.model")} hint={t("mode21Plus.modelHint", {
        gm: draft.gm_reasoning_effort || "default", prompt: draft.image_prompt_reasoning_effort || "default",
      })}>
        <select value={selected} disabled={!connected || !choices.length}
          onChange={event => set({ romance_model: event.target.value })}>
          {!choices.some(model => modelIdOf(model) === selected) && <option value={selected}>{selected}</option>}
          {choices.map(model => <option key={modelIdOf(model)} value={modelIdOf(model)}>{modelLabel(model)}</option>)}
        </select>
      </Field>
      {!connected && <p className="settings-note">{t("mode21Plus.login")}</p>}
      {!enabled && <p className="settings-note">{t("mode21Plus.rating")}</p>}
      <p className="settings-note">{draft.image_enabled === false ? t("mode21Plus.imagesOff")
        : t("mode21Plus.images", { port: draft.image_comfy_port })}</p>
    </>
  );
}

function GameSettings({ draft, settingsOptions, set, picker }) {
  const { t } = useTranslation("settings");
  const raw = String(draft.response_language || DEFAULT_LANGUAGE);
  const known = availableLanguages.find(language => language.code.toLowerCase() === raw.toLowerCase());
  const languages = known ? availableLanguages : [...availableLanguages, { code: raw, name: raw }];

  return (
    <>
      <section className="settings-section">
        <h3>{t("game.narration")}</h3>
        <Field label={t("language.response")} hint={t("language.responseHint")}>
          <select value={known?.code || raw} onChange={event => set({ response_language: event.target.value })}>
            {languages.map(({ code, name }) => <option value={code} key={code}>{name}</option>)}
          </select>
        </Field>
        <NarrationStyleField draft={draft} settingsOptions={settingsOptions} onChange={set} />
        <Choice label={t("general.verbosity")} value={draft.text_verbosity || "default"}
          options={settingsOptions.text_verbosities || ["default"]} onChange={text_verbosity => set({ text_verbosity })} />
        <Rating kind="gm" draft={draft} settingsOptions={settingsOptions} set={set} />
        <Toggle label={t("mode21Plus.label")} hint={t("mode21Plus.hint")} checked={draft.mode_21_plus}
          onChange={mode_21_plus => set({ mode_21_plus })} />
        {draft.mode_21_plus && <RomanceSettings draft={draft} set={set} {...picker} />}
      </section>
      <section className="settings-section">
        <h3>{t("game.actions")}</h3>
        <Toggle label={t("creativeMode.label")} hint={t("creativeMode.hint")} checked={draft.creative_mode}
          onChange={creative_mode => set({ creative_mode })} />
        <Toggle label={t("general.suggestOptions")} checked={draft.gm_suggest_options}
          onChange={gm_suggest_options => set({ gm_suggest_options })} />
        <Toggle label={t("general.streamGm")} checked={draft.stream_gm_content !== false}
          onChange={stream_gm_content => set({ stream_gm_content })} />
      </section>
    </>
  );
}

function RoleVoiceSettings({ draft, set, studio, saved, ready, testing, setTesting }) {
  const { t } = useTranslation("settings");
  const local = ["127.0.0.1", "localhost", "[::1]"].includes(globalThis.location?.hostname);
  const state = studio?.voicestudio_state;
  const path = draft.voicestudio_runtime || "";
  const model = draft.tts_provider === "omnivoice" ? "omnivoice" : "voxcpm2";
  const selected = studio?.voicestudio_models?.find(m => m.id === model);
  return (
    <>
      {selected?.available === false && (
        <p className="settings-note" role="alert">{model === "omnivoice" ? t("speech.nativeInstall")
          : t("speech.studioInstall", { model: selected.name })}</p>
      )}
      {model === "voxcpm2" && (
        <label className="field speech-prompt">
          <span className="toggle-label">{t("speech.studioPath")}
            <small>{t(local ? "speech.studioHint" : "speech.studioLocal")}</small>
          </span>
          <input type="text" spellCheck={false} readOnly={!local} disabled={testing}
            placeholder={studio?.voicestudio_project || t("speech.studioAuto")}
            title={path || studio?.voicestudio_project || ""} value={path}
            onChange={event => set({ voicestudio_runtime: event.target.value })} />
        </label>
      )}
      <NarratorPicker draft={draft} set={set} model={model} state={state} localStt={studio?.local_transcription}
        ready={ready} saved={saved} testing={testing} setTesting={setTesting} />
    </>
  );
}

function MiniTransparencyControl() {
  const { t } = useTranslation("settings");
  const id = useId();
  const value = useMiniTransparency();
  const reset = t("appearance.resetTransparency", { value: DEFAULT_MINI_TRANSPARENCY });
  return (
    <div className="mini-transparency">
      <label htmlFor={id}>{t("appearance.miniTransparency")}</label>
      <output htmlFor={id}>{value}%</output>
      <input id={id} type="range" min="0" max="100" step="1" value={value} aria-valuetext={`${value}%`}
        onChange={event => setMiniTransparency(event.target.valueAsNumber)} />
      <button type="button" className="icon-btn" title={reset} aria-label={reset}
        disabled={value === DEFAULT_MINI_TRANSPARENCY} onClick={() => setMiniTransparency(DEFAULT_MINI_TRANSPARENCY)}>
        <Icon name="refresh" size={15} />
      </button>
    </div>
  );
}

function InterfaceSettings({ draft, set, ttsKey, studio, studioSaved, studioReady, testing, setTesting }) {
  const { i18n, t } = useTranslation("settings");
  const language = resolveUiLanguage(i18n.resolvedLanguage || i18n.language);
  const legacyOmni = draft.tts_provider === "voicestudio" && draft.voicestudio_model !== "voxcpm2";
  const provider = !draft.tts_enabled ? "off" : legacyOmni ? "omnivoice" : draft.tts_provider || "local";
  return (
    <>
      <section className="settings-section">
        <h3>{t("appearance.section")}</h3>
        <p className="settings-note">{t(isNativeMini ? "appearance.miniDescription" : "appearance.description")}</p>
        {isNativeMini && <MiniTransparencyControl />}
        <Field label={t("language.interface")}>
          <select value={language} onChange={event => void setUiLanguage(event.target.value)}>
            {availableLanguages.map(({ code, name }) => <option value={code} key={code}>{name}</option>)}
          </select>
        </Field>
      </section>
      <section className="settings-section">
        <h3>{t("general.sound")}</h3>
        <Choice label={t("general.tts")} value={provider} disabled={testing}
          options={["off", "omnivoice", "voicestudio", "local", "openai"]} labelFor={id => t(`speech.${id}`)}
          onChange={provider => set(provider === "off"
            ? { tts_enabled: false }
            : { tts_enabled: true, tts_provider: provider,
              ...(["omnivoice", "voicestudio"].includes(provider)
                ? { voicestudio_model: provider === "omnivoice" ? "omnivoice" : "voxcpm2" } : {}) })} />
        {["omnivoice", "voicestudio", "openai"].includes(provider) && (
          <Toggle label={t("general.ttsSyncText")} hint={t("general.ttsSyncTextHint")}
            checked={draft.tts_sync_text} onChange={tts_sync_text => set({ tts_sync_text })} />
        )}
        {provider === "openai" && (
          <>
            <p className="settings-note">{t("speech.billing")}</p>
            <OpenAIKeyFields credentials={ttsKey} removeLabel={t("speech.remove")} />
          </>
        )}
        {["voicestudio", "omnivoice"].includes(provider) && (
          <RoleVoiceSettings key={provider} draft={{ ...draft, tts_provider: provider }} set={set} studio={studio} saved={studioSaved} ready={studioReady}
            testing={testing} setTesting={setTesting} />
        )}
        {provider === "openai" && (
          <label className="field speech-prompt">
            <span className="toggle-label">{t("speech.narrator")}
              <small>{t("speech.casting")}</small>
            </span>
            <textarea rows={4} maxLength={2000} value={draft.tts_gm_prompt || ""}
              onChange={event => set({ tts_gm_prompt: event.target.value })} />
          </label>
        )}
        {provider === "local" && (
          <Toggle label={t("general.ttsAutoplay")} checked={draft.tts_autoplay}
            onChange={tts_autoplay => set({ tts_autoplay })} />
        )}
      </section>
    </>
  );
}

function DeveloperSettings({ draft, set, onOpenCounter }) {
  const { t } = useTranslation("settings");
  const dev = useDevSettings();
  return (
    <>
      <section className="settings-section">
        <h3>{t("debug.visibilitySection")}</h3>
        <p className="settings-note">{t("debug.visibilityDescription")}</p>
        <Toggle label={t("developer.label")} hint={t("developer.description")}
          checked={dev.developerMode} onChange={setDeveloperMode} />
        {dev.developerMode && FLAG_META.map(({ key }) => (
          <Toggle key={key} label={t(`debug.flags.${key}.label`)} hint={t(`debug.flags.${key}.hint`)}
            checked={dev.flags[key] !== false} onChange={value => setFlag(key, value)} />
        ))}
      </section>
      {dev.developerMode && (
        <>
          <section className="settings-section">
            <h3>{t("debug.logsSection")}</h3>
            <Toggle label={t("general.imageDebug")} hint={t("general.imageDebugHint")} checked={draft.image_debug}
              onChange={image_debug => set({ image_debug })} />
            <Toggle label={t("general.romanceDebug")} hint={t("general.romanceDebugHint")} checked={draft.romance_debug}
              onChange={romance_debug => set({ romance_debug })} />
          </section>
          <section className="settings-section">
            <h3>{t("debug.toolsSection")}</h3>
            <p>{t("debug.toolsDescription")}</p>
            <button type="button" className="btn" onClick={onOpenCounter}>{t("debug.tokenCounter")}</button>
          </section>
        </>
      )}
    </>
  );
}

function RoleRow({ role, draft, settingsOptions, currentModel, set }) {
  const { t } = useTranslation("settings");
  const summaryKey = role + "_reasoning_summary";
  const { efforts, summaries, effort, summary } = roleChoices(currentModel, settingsOptions,
    draft[role + "_reasoning_effort"] || "none", draft[summaryKey] || "none");
  const title = t("roles." + role + ".title");
  const render = value => <option key={value} value={value}>{t("values." + value, { defaultValue: value })}</option>;
  return (
    <div className="settings-role-row">
      <div><b>{title}</b><small>{t("roles." + role + ".note")}</small></div>
      <label>
        <span>{t("reasoning.effort")}</span>
        <select aria-label={title + " · " + t("reasoning.effort")} value={effort} disabled={efforts.length === 1}
          onChange={event => set(effortPatch(role, event.target.value))}>
          {efforts.map(render)}
        </select>
      </label>
      <label>
        <span>{t("reasoning.summary")}</span>
        <select aria-label={title + " · " + t("reasoning.summary")} value={summary} disabled={summaries.length === 1}
          onChange={event => set({ [summaryKey]: event.target.value })}>
          {summaries.map(render)}
        </select>
      </label>
    </div>
  );
}

function ContextSettings({ draft, set, settingsOptions, binding, models }) {
  const { t, i18n } = useTranslation("settings");
  const presets = settingsOptions.gm_context_tokens;
  if (!presets?.length) return null;
  const model = roleModel("gm", binding, models, settingsOptions);
  const selected = draft.gm_context_tokens;
  const { limit, check, compact } = contextThresholds(selected, model?.context_window || model?.max_context_window);
  const format = new Intl.NumberFormat(i18n.resolvedLanguage || i18n.language).format;
  const hint = t(limit < selected ? "context.capped" : "context.hint", {
    limit: format(limit), check: format(check), compact: format(compact),
  });
  return (
    <section className="settings-section">
      <h3>{t("context.title")}</h3>
      <Field label={t("context.label")} hint={hint}>
        <select value={selected} onChange={event => set({ gm_context_tokens: Number(event.target.value) })}>
          {!presets.includes(selected) && <option hidden disabled value={selected}>{format(selected)}</option>}
          {presets.map(tokens => (
            <option key={tokens} value={tokens}>
              {tokens === 1_000_000 ? t("context.million") : t("context.thousands", { value: tokens / 1000 })}
            </option>
          ))}
        </select>
      </Field>
    </section>
  );
}

function ModelSettings({ draft, set, settingsOptions, binding, models, ragKey }) {
  const { t } = useTranslation("settings");
  return (
    <>
      <ContextSettings draft={draft} set={set} settingsOptions={settingsOptions} binding={binding} models={models} />
      <section className="settings-section">
        <h3>{t("reasoning.section")}</h3>
        <div className="settings-role-grid">
          <div className="settings-role-head" aria-hidden="true">
            <span>{t("reasoning.role")}</span><span>{t("reasoning.effort")}</span><span>{t("reasoning.summary")}</span>
          </div>
          {["gm", "npc", "compact"].map(role => (
            <RoleRow key={role} role={role} draft={draft} set={set} settingsOptions={settingsOptions}
              currentModel={roleModel(role, binding, models, settingsOptions)} />
          ))}
        </div>
      </section>
      <LootSettings draft={draft} set={set} binding={binding} models={models} />
      <section className="settings-section">
        <h3>{t("rag.title")}</h3>
        <label className="field">
          <span className="toggle-label">{t("rag.provider")}<small>{t("rag.hint")}</small></span>
          <select value={draft.rag_provider || "off"} onChange={event => set({ rag_provider: event.target.value })}>
            <option value="off">{t("rag.off")}</option>
            {settingsOptions.rag_local_available && <option value="local">{t("rag.local")}</option>}
            <option value="openai">OpenAI API</option>
          </select>
        </label>
        {draft.rag_provider === "openai" && <OpenAIKeyFields credentials={ragKey}
          model={draft.rag_openai_model} models={settingsOptions.rag_openai_models}
          modelLabel={t("rag.model")} billing={t("rag.billing")} removeLabel={t("rag.remove")}
          onChange={rag_openai_model => set({ rag_openai_model })} />}
      </section>
      <section className="settings-section">
        <h3>{t("general.limits")}</h3>
        <Choice label={t("general.tools")} value={draft.tool_choice || "auto"} options={settingsOptions.tool_choices || ["auto"]}
          onChange={tool_choice => set({ tool_choice })} />
        <Toggle label={t("general.parallelTools")} checked={draft.parallel_tool_calls}
          onChange={parallel_tool_calls => set({ parallel_tool_calls })} />
        <Field label={t("general.toolHopLimit")} hint={t("general.toolHopSubtitle")}>
          <input type="number" min="0" max={settingsOptions.max_tool_hops_max || undefined} step="1"
            value={draft.max_tool_hops || 0} onChange={event => set({ max_tool_hops: Number(event.target.value) })} />
        </Field>
        <Field label={t("general.outputLimit")} hint={t("general.outputLimitHint")}>
          <input type="number" min="0" max={settingsOptions.max_output_tokens_max || undefined}
            value={draft.max_output_tokens || 0} onChange={event => set({ max_output_tokens: Number(event.target.value) })} />
        </Field>
      </section>
    </>
  );
}

function ImageSettings({ draft, set, settingsOptions, imageKey, sidecarStatus, binding, picker, connectorCard, onPortEdit }) {
  const { t } = useTranslation("settings");
  const provider = draft.image_provider || "local";
  const enabled = draft.image_enabled !== false;
  const codex = connectorById(picker.connectors, "codex");
  return (
    <>
      <section className="settings-section">
        <h3>{t("general.imageSource")}</h3>
        <Toggle label={t("general.images")} checked={enabled} onChange={image_enabled => set({ image_enabled })} />
        {enabled && (
          <>
            <Choice label={t("general.imageProvider")} hint={provider !== "local" ? t("general.imageProviderHint") : null}
              value={provider} options={settingsOptions.image_providers || ["local", "grok", "grok_quality", "codex", "openai"]}
              labelFor={value => t("general.imageProviders." + value)} onChange={image_provider => set({ image_provider })} />
            {provider === "openai" && (
              <OpenAIKeyFields credentials={imageKey} model={draft.image_openai_model} models={settingsOptions.openai_image_models}
                onChange={image_openai_model => set({ image_openai_model })} />
            )}
            {provider === "codex" && (
              !codex ? <p role="status">{t("connectors:picker.connectorUnavailable")}</p>
                : connectorAuthenticated(codex)
                  ? <p className="settings-note">{t("general.codexImageHint")}</p>
                  : connectorCard(codex)
            )}
          </>
        )}
      </section>
      {enabled && (
        <>
          <section className="settings-section">
            <h3>{t("general.imageAppearance")}</h3>
            <Rating kind="images" draft={draft} settingsOptions={settingsOptions} set={set} />
            <Field label={t("general.imageRedrawMinTurns")} hint={t("general.imageRedrawMinTurnsHint")}>
              <input type="number" min="0" max="50" value={draft.image_redraw_min_turns ?? 2}
                onChange={event => set({ image_redraw_min_turns: Math.max(0, Math.min(50, parseInt(event.target.value, 10) || 0)) })} />
            </Field>
            <ImageStyleField value={draft.image_style} onChange={image_style => set({ image_style })} />
          </section>
          <details className="settings-disclosure">
            <summary>{t("imagePrompt.title")}<Icon name="chevron-down" size={15} /></summary>
            <ImagePromptFields draft={draft} set={set} binding={binding} {...picker} />
          </details>
          {provider === "local" && (
            <details className="settings-disclosure">
              <summary>{t("general.comfySettings")}<Icon name="chevron-down" size={15} /></summary>
              <section className="settings-section">
                <ImageModelFields draft={draft} set={set} maxSteps={sidecarStatus?.components?.image?.max_steps}
                  onPortEdit={onPortEdit} />
                <Field label={t("general.imageResolution")} hint={t("general.imageResolutionHint")}>
                  <select value={String(draft.image_resolution ?? 0)}
                    onChange={event => set({ image_resolution: Number(event.target.value) })}>
                    <option value="0">{t("general.imageResolutionAuto")}</option>
                    {[512, 1024, 2048].map(size => <option key={size} value={size}>{size}</option>)}
                  </select>
                </Field>
                <Field label={t("general.imageSelfChecks")} hint={t("general.imageSelfChecksHint")}>
                  <input type="number" min="0" max="5" value={draft.image_self_checks ?? 1}
                    onChange={event => set({ image_self_checks: Math.max(0, Math.min(5, parseInt(event.target.value, 10) || 0)) })} />
                </Field>
              </section>
            </details>
          )}
        </>
      )}
    </>
  );
}

export default function SettingsModal({
  settings, onSaveEndpoint, settingsOptions, sidecarStatus, binding, models,
  connectorModelsLoadingIds, onEnsureConnectorModels, connectors, connectorAuthBusyIds,
  connectorAuthCancellingIds, connectorAuthPrompts, onApply, onClose, ConnectorSettingsCard,
  onConnectorAuthStart, onConnectorAuthCancel, onConnectorLogout,
}) {
  const { t } = useTranslation("settings");
  const dialog = useRef(null);
  const panel = useRef(null);
  const counterButton = useRef(null);
  const prefix = useId();
  const [edits, setEdits] = useState({});
  const [tab, setTab] = useState("game");
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [error, setError] = useState("");
  const [counter, setCounter] = useState(false);
  const [portEdited, setPortEdited] = useState(false);
  const draft = { ...settings, ...edits };
  const patch = changedSettings(settings, edits);
  const openai = draft.image_provider === "openai" && draft.image_enabled !== false;
  const imageKey = useOpenAIKey(openai, "images");
  const ragOpenAI = draft.rag_provider === "openai";
  const ragKey = useOpenAIKey(ragOpenAI, "rag");
  const openaiTts = draft.tts_enabled && draft.tts_provider === "openai";
  const ttsKey = useOpenAIKey(openaiTts, "tts");
  const changed = portEdited || Object.keys(patch).length > 0
    || (openaiTts && (ttsKey.remove || !!ttsKey.key.trim()))
    || (openai && (imageKey.remove || !!imageKey.key.trim()))
    || (ragOpenAI && (ragKey.remove || !!ragKey.key.trim()));
  const busy = saving || imageKey.busy || ragKey.busy || ttsKey.busy;
  const incompletePrompt = !!draft.image_prompt_binding && !draft.image_prompt_binding.model_id;
  const tabs = [
    { id: "game", icon: "d20", label: t("tabs.game") },
    { id: "view", icon: "volume", label: t("tabs.interface") },
    { id: "images", icon: "image", label: t("tabs.images") },
    { id: "model", icon: "sparkles", label: t("tabs.model") },
    ...(connectors?.length ? [{ id: "connection", icon: "swap", label: t("connectors:settings.tab") }] : []),
    { id: "debug", icon: "sliders", label: t("tabs.debug") },
  ];
  const active = tabs.find(item => item.id === tab) || tabs[0];
  const picker = {
    connectors, models, connectorModelsLoadingIds, onEnsureConnectorModels,
    authBusyConnectorIds: connectorAuthBusyIds,
    authCancellingConnectorIds: connectorAuthCancellingIds,
    authPrompts: connectorAuthPrompts,
    onAuthStart: onConnectorAuthStart,
    onAuthCancel: onConnectorAuthCancel,
  };

  function connectorCard(connector) {
    const id = connectorIdOf(connector);
    return (
      <ConnectorSettingsCard key={id} connector={connector} onSaveEndpoint={onSaveEndpoint}
        busy={connectorAuthBusyIds.includes(id)} cancelling={connectorAuthCancellingIds.includes(id)}
        authPrompt={connectorAuthPrompts[id]} onAuthStart={onConnectorAuthStart}
        onAuthCancel={onConnectorAuthCancel} onLogout={onConnectorLogout} />
    );
  }

  useLayoutEffect(() => {
    const host = dialog.current;
    host.showModal();
    return () => host.close();
  }, []);

  useLayoutEffect(() => {
    if (busy) dialog.current.querySelector(".settings-tab-btn.active")?.focus({ preventScroll: true });
  }, [busy]);

  useEffect(() => {
    if (!counter) return;
    const host = dialog.current;
    host.querySelector(".dbg-modal-head button")?.focus({ preventScroll: true });
    const trigger = counterButton.current;
    return () => trigger?.focus({ preventScroll: true });
  }, [counter]);

  useEffect(() => {
    panel.current.scrollTop = 0;
    dialog.current.querySelector(".settings-tab-btn.active")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active.id]);

  function navigate(event) {
    const index = tabs.indexOf(active);
    const keys = {
      ArrowRight: index + 1, ArrowDown: index + 1, ArrowLeft: index - 1, ArrowUp: index - 1,
      Home: 0, End: tabs.length - 1,
    };
    if (!Object.hasOwn(keys, event.key)) return;
    event.preventDefault();
    const next = (keys[event.key] + tabs.length) % tabs.length;
    if (!canSwitch()) return;
    event.currentTarget.children[next].focus();
    setTab(tabs[next].id);
  }

  function canSwitch() {
    if (busy || testing) return false;
    if (active.id === "connection") return true;
    const invalid = panel.current.querySelector("input:invalid:not([form])");
    if (!invalid) return true;
    invalid.closest("details")?.setAttribute("open", "");
    invalid.reportValidity();
    return false;
  }

  function close() {
    if (counter) setCounter(false);
    else if (!busy) onClose();
  }

  function set(values) {
    setError("");
    setEdits(previous => {
      const next = { ...previous, ...values };
      if ("voicestudio_model" in values || "tts_provider" in values || values.tts_enabled === false) {
        if (previous.voicestudio_voice) delete next.tts_gm_prompt;
        delete next.voicestudio_voice;
      }
      if ("tts_gm_prompt" in values && !values.voicestudio_voice) delete next.voicestudio_voice;
      if (values.image_enabled === false && next.image_prompt_binding && !next.image_prompt_binding.model_id) {
        delete next.image_prompt_binding;
        delete next.image_prompt_reasoning_effort;
      }
      return next;
    });
  }

  async function submit(event) {
    event.preventDefault();
    if (busy || testing || !changed || incompletePrompt) return;
    if (!event.currentTarget.reportValidity()) return;
    setSaving(true);
    setError("");
    try {
      if (openai && !(await imageKey.save(patch.image_provider === "openai" || patch.image_enabled === true))) {
        setTab("images");
        panel.current.scrollTop = 0;
        return;
      }
      if (ragOpenAI && !(await ragKey.save(patch.rag_provider === "openai" || !!patch.rag_openai_model))) {
        setTab("model");
        return;
      }
      if (ragOpenAI && ragKey.remove) patch.rag_provider = "off";
      if (openaiTts && !(await ttsKey.save(true))) {
        setTab("view");
        return;
      }
      if (openaiTts && ttsKey.remove) patch.tts_enabled = false;
      if (Object.keys(patch).length) await onApply(patch);
      onClose();
    } catch (reason) {
      setError(reason.message || t("saveFailed"));
    } finally {
      setSaving(false);
    }
  }

  return (
    <dialog ref={dialog} className="settings-host modal-backdrop" aria-label={t("title")}
      onCancel={event => { event.preventDefault(); close(); }}
      onMouseDown={event => { if (event.target === event.currentTarget) close(); }}
      onKeyDown={event => {
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          close();
        }
      }}>
      <form className="settings-modal" onSubmit={submit} inert={counter} aria-busy={busy} noValidate>
        <div className="settings-side">
          <div className="settings-side-head">{t("title")}</div>
          {isNativeMini && (
            <button type="button" className="settings-mini-server" disabled={busy || testing || changed}
              title={changed ? t("miniServer.unsaved") : t("miniServer.change")}
              onClick={() => windowAction("server").catch(() => setError(t("miniServer.update")))}>
              <Icon name="server" size={18} />
              <span>{t("miniServer.title")}<bdi dir="ltr">{window.location.origin}</bdi></span>
              <Icon name="chevron-right" size={16} />
            </button>
          )}
          <nav className="settings-tabs" role="tablist" aria-label={t("sectionsAria")} onKeyDown={navigate}>
            {tabs.map(({ id, icon, label }) => (
              <button key={id} type="button" role="tab" id={prefix + id} tabIndex={active.id === id ? 0 : -1}
                aria-selected={active.id === id} aria-controls={prefix + "-panel"}
                className={"settings-tab-btn" + (active.id === id ? " active" : "")} onClick={() => canSwitch() && setTab(id)}>
                <Icon name={icon} size={16} /><span>{label}</span>
              </button>
            ))}
          </nav>
        </div>
        <div className="settings-main">
          <div className="settings-main-head">
            <h2>{active.label}</h2>
            <button type="button" className="icon-btn" onClick={close} disabled={busy} aria-label={t("closeAria")}>
              <Icon name="x" size={15} />
            </button>
          </div>
          <div ref={panel} className="settings-main-body" role="tabpanel" aria-labelledby={prefix + active.id}
            id={prefix + "-panel"} inert={busy}>
            {active.id === "game" && <GameSettings draft={draft} set={set} settingsOptions={settingsOptions} picker={picker} />}
            {active.id === "view" && <InterfaceSettings draft={draft} set={set} ttsKey={ttsKey}
              studio={sidecarStatus?.components?.tts} testing={testing} setTesting={setTesting}
              studioReady={!["tts_enabled", "tts_provider", "voicestudio_runtime", "voicestudio_model"].some(k => k in patch)}
              studioSaved={!["tts_gm_prompt", "voicestudio_voice"].some(k => k in patch)} />}
            {active.id === "images" && (
              <ImageSettings draft={draft} set={set} settingsOptions={settingsOptions} imageKey={imageKey} onPortEdit={setPortEdited}
                sidecarStatus={sidecarStatus} binding={binding} picker={picker} connectorCard={connectorCard} />
            )}
            {active.id === "model" && <ModelSettings draft={draft} set={set} settingsOptions={settingsOptions} ragKey={ragKey}
              binding={binding} models={models} />}
            {!!connectors?.length && (
              <div hidden={active.id !== "connection"}>
                <section className="settings-section">
                  <p className="settings-note">{t("connectors:settings.description")}</p>
                  <div className="connector-settings-list">{connectors.map(connectorCard)}</div>
                </section>
              </div>
            )}
            {active.id === "debug" && <DeveloperSettings draft={draft} set={set} onOpenCounter={event => {
              counterButton.current = event.currentTarget;
              setCounter(true);
            }} />}
          </div>
          <div className="modal-actions">
            {(error || incompletePrompt) && <small className="settings-note" role="alert">{error || t("imagePrompt.pickModel")}</small>}
            <button type="button" className="btn" onClick={close} disabled={busy}>
              {t(changed ? "common:actions.cancel" : "common:actions.close")}
            </button>
            <button type="submit" className="btn primary" disabled={!changed || busy || testing || incompletePrompt}>
              {t(busy ? "saving" : "common:actions.save")}
            </button>
          </div>
        </div>
      </form>
      {counter && (
        <TokenCounter models={modelsForConnector(models, binding.connector_id)}
          currentModel={binding.model_id} onClose={close} />
      )}
    </dialog>
  );
}
