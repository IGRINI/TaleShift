import { useState } from "react";
import { useTranslation } from "react-i18next";
import { resolveUiLanguage } from "../i18n/index.js";
import Icon from "./Icon.jsx";
import SettingsModal from "./SettingsModal.jsx";
import Tooltip, { TipContent } from "./Tooltip.jsx";
import { ConnectorAuthPrompt } from "./ConnectorModelPicker.jsx";
import ConnectorEndpointFields from "./ConnectorEndpointFields.jsx";
import HeaderModelPicker from "./HeaderModelPicker.jsx";
import {
  authMethods,
  connectorAuthenticated,
  connectorById,
  connectorIdOf,
  connectorName,
  normalizeModelBinding,
} from "../connectorCatalog.js";
import { localizeServerMessage } from "../serverMessages.js";

function fmtExpiry(raw, t, language) {
  const ms = raw > 0 && raw < 1_000_000_000_000 ? raw * 1000 : raw;
  const left = ms - Date.now();
  const when = new Intl.DateTimeFormat(language, {
    day: "2-digit",
    month: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  }).format(new Date(ms));
  let rel;
  if (left <= 0) rel = t("connectors:auth.expiredRelative");
  else if (left < 60 * 60 * 1000) {
    rel = t("connectors:auth.expiresIn", {
      duration: t("common:duration.minutes", { count: Math.max(1, Math.round(left / 60000)) }),
    });
  } else if (left < 24 * 60 * 60 * 1000) {
    rel = t("connectors:auth.expiresIn", {
      duration: t("common:duration.hours", { count: Math.round(left / 3600000) }),
    });
  } else {
    rel = t("connectors:auth.expiresIn", {
      duration: t("common:duration.days", { count: Math.round(left / 86400000) }),
    });
  }
  return `${when} (${rel})`;
}

function connectorStatus(connector, t, language) {
  if (!connector) return null;
  const name = connectorName(connector);
  const methods = authMethods(connector);
  const auth = connector.auth || {};
  if (methods.length === 0) {
    return {
      level: "ok",
      title: t("connectors:auth.available", { name }),
      rows: [],
      note: connector.endpoint?.base_url || t("connectors:auth.notRequired"),
    };
  }
  const authNote = (fallback) => localizeServerMessage(auth, t, { fallbackText: fallback });
  const hasAuthDetail = Boolean(auth.message || auth.error || auth.code);
  const exp = typeof auth.expires_at === "number" ? auth.expires_at : null;
  const rows = [];
  if (auth.account_id) rows.push({ k: t("connectors:auth.account"), v: String(auth.account_id) });
  if (auth.account_label) rows.push({ k: t("connectors:auth.account"), v: String(auth.account_label) });
  if (auth.email) rows.push({ k: t("connectors:auth.email"), v: String(auth.email) });

  if (connectorAuthenticated(connector)) {
    if (exp != null) {
      rows.push({ k: t("connectors:auth.token"), v: fmtExpiry(exp, t, language) });
    }
    return {
      level: "ok",
      title: t("connectors:auth.connected", { name }),
      rows,
      note: hasAuthDetail ? authNote(t("connectors:auth.connectedNote")) : "",
    };
  }

  const status = String(auth.state || auth.status || "").toLowerCase();
  if (status === "pending" || status === "authorizing") {
    return {
      level: "warn",
      title: t("connectors:auth.connecting", { name }),
      rows,
      note: authNote(t("connectors:auth.browserPrompt")),
    };
  }
  if (status === "expired") {
    return {
      level: "error",
      title: t("connectors:auth.notCompleted", { name }),
      rows,
      note: authNote(t("connectors:auth.expired")),
    };
  }
  if (["denied", "error", "failed", "invalid"].includes(status)) {
    return {
      level: "error",
      title: t("connectors:auth.error", { name }),
      rows,
      note: authNote(t("connectors:auth.failedNote")),
    };
  }
  return {
    level: "off",
    title: t("connectors:auth.disconnected", { name }),
    rows,
    note: authNote(t("connectors:auth.required")),
  };
}

function ConnTooltip({ status }) {
  return (
    <div className="conn-tip">
      <div className="conn-tip-head">
        <span className={"conn-dot " + status.level} />
        <b>{status.title}</b>
      </div>
      {status.rows.length > 0 && (
        <div className="conn-tip-rows">
          {status.rows.map((r, i) => (
            <div className="conn-tip-row" key={i}>
              <span className="conn-tip-row-k">{r.k}</span>
              <span className="conn-tip-row-v">{r.v}</span>
            </div>
          ))}
        </div>
      )}
      {status.note && <small className="conn-tip-note">{status.note}</small>}
    </div>
  );
}

function fmtElapsed(ms, t) {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 0) return "";
  const sec = Math.round(ms / 1000);
  if (sec < 60) return t("common:duration.seconds", { count: sec });
  const min = Math.floor(sec / 60);
  const rest = sec % 60;
  const minutes = t("common:duration.minutes", { count: min });
  return rest ? `${minutes} ${t("common:duration.seconds", { count: rest })}` : minutes;
}

function componentLine(component, fallback, t) {
  if (!component?.enabled) return `${fallback}: ${t("settings:sidecar.off")}`;
  if (component.provider === "voicestudio" && component.voicestudio_state) {
    return t("settings:speech.worker." + component.voicestudio_state);
  }
  const label = component.up ? t("settings:sidecar.ready") : t("settings:sidecar.loading");
  const model = component.model ? ` · ${component.model}` : "";
  const models = Array.isArray(component.models) && component.models.length
    ? ` · ${component.models.join(", ")}`
    : "";
  const quant = component.quant ? ` · ${component.quant}` : "";
  return `${fallback}: ${label}${model}${models}${quant}`;
}

function imageComponentLine(component, t) {
  const name = t("settings:sidecar.image");
  if (!component?.enabled) return `${name}: ${t("settings:sidecar.off")}`;
  const label = component.up
    ? t("settings:sidecar.ready")
    : component.runtime_ready
      ? t("settings:sidecar.warming")
      : t("settings:sidecar.loading");
  const models = Array.isArray(component.models) && component.models.length
    ? ` · ${component.models.join(", ")}`
    : "";
  const comfy = component.comfy_up ? " · ComfyUI" : "";
  return `${name}: ${label}${models}${comfy}`;
}

function sidecarUiStatus(status, t) {
  if (!status || status.enabled === false) return null;
  const c = status.components || {};
  const hasRag = !!(c.embedder?.enabled || c.reranker?.enabled);
  const hasTts = !!c.tts?.enabled;
  const hasImage = !!c.image?.enabled;
  const drawing = Number(status.image_generating) > 0;
  const parts = [];
  if (hasRag) parts.push(c.embedder?.provider === "openai" ? "RAG · OpenAI" : "RAG");
  if (hasTts) {
    const source = { openai: "OpenAI", voicestudio: c.tts.model || "VoiceStudio" }[c.tts.provider];
    parts.push(source ? `TTS · ${source}` : "TTS");
  }
  if (hasImage) parts.push(t("settings:sidecar.image"));
  const name = parts.join("/") || t("settings:sidecar.inference");
  if (drawing && status.state !== "failed") {
    return {
      level: "warn",
      label: `${name} · ${t("settings:sidecar.drawing")}`,
      title: t("settings:sidecar.drawingTitle"),
    };
  }
  if (hasTts && c.tts.provider === "voicestudio" && c.tts.voicestudio_state && c.tts.voicestudio_state !== "ready") {
    const state = c.tts.voicestudio_state;
    const level = state === "idle" ? "ok" : state === "busy" ? "warn" : "error";
    const title = t("settings:speech.worker." + state);
    if (state !== "idle" || status.ready) return { level, label: name, title };
  }
  if (status.ready) {
    return { level: "ok", label: name, title: t("settings:sidecar.readyTitle") };
  }
  if (status.state === "failed") {
    return { level: "error", label: name, title: t("settings:sidecar.failedTitle") };
  }
  if (status.state === "unavailable") {
    return { level: "warn", label: name, title: t("settings:sidecar.unavailableTitle") };
  }
  return { level: "warn", label: name, title: t("settings:sidecar.loadingTitle") };
}

function SidecarTooltip({ status, ui }) {
  const { t } = useTranslation(["common", "settings"]);
  const c = status?.components || {};
  const elapsed = fmtElapsed(status?.elapsed_ms, t);
  const timeout = fmtElapsed(status?.ready_timeout_ms, t);
  const rows = [
    status?.base_url ? { k: t("settings:sidecar.url"), v: status.base_url } : null,
    status?.pid ? { k: t("settings:sidecar.pid"), v: String(status.pid) } : null,
    elapsed
      ? {
          k: t("settings:sidecar.elapsed"),
          v: timeout ? t("settings:sidecar.elapsedOf", { elapsed, timeout }) : elapsed,
        }
      : null,
    status?.manager_state
      ? {
          k: t("settings:sidecar.state"),
          v: t(`settings:sidecar.states.${status.manager_state}`, {
            defaultValue: t("settings:sidecar.states.unknown"),
          }),
        }
      : null,
  ].filter(Boolean);
  const note = status?.error
    ? localizeServerMessage(status, t, { fallbackText: ui.title })
    : [
      componentLine(c.embedder, t("settings:sidecar.embedder"), t),
      componentLine(c.reranker, t("settings:sidecar.reranker"), t),
      componentLine(c.tts, "TTS", t),
      imageComponentLine(c.image, t),
    ].join("\n");

  return (
    <div className="conn-tip sidecar-tip">
      <div className="conn-tip-head">
        <span className={"conn-dot " + ui.level} />
        <b>{ui.title}</b>
      </div>
      {rows.length > 0 && (
        <div className="conn-tip-rows">
          {rows.map((r, i) => (
            <div className="conn-tip-row" key={i}>
              <span className="conn-tip-row-k">{r.k}</span>
              <span className="conn-tip-row-v">{r.v}</span>
            </div>
          ))}
        </div>
      )}
      <small className="conn-tip-note">{note}</small>
    </div>
  );
}

function ConnectorSettingsCard({
  connector,
  onSaveEndpoint,
  busy,
  cancelling,
  authPrompt,
  onAuthStart,
  onAuthCancel,
  onLogout,
}) {
  const { i18n, t } = useTranslation(["common", "connectors"]);
  const methods = authMethods(connector);
  const authenticated = connectorAuthenticated(connector);
  const status = connectorStatus(connector, t, resolveUiLanguage(i18n.resolvedLanguage || i18n.language));
  return (
    <article className="connector-settings-card">
      <div className="connector-settings-head">
        <div>
          <h3>{connectorName(connector)}</h3>
          {connector.description && <p>{connector.description}</p>}
        </div>
        <span className="conn-status-line">
          <span className={`conn-dot ${status?.level || "off"}`} />
          <span className={`conn-status ${status?.level || "off"}`}>
            {status?.title || t("connectors:auth.unknown")}
          </span>
        </span>
      </div>
      {connector.endpoint ? (
        <ConnectorEndpointFields connector={connector} onSave={onSaveEndpoint} />
      ) : !authPrompt && status?.note && <p className="settings-note conn-tab-note">{status.note}</p>}
      <ConnectorAuthPrompt prompt={authPrompt} connectorId={connectorIdOf(connector)} />
      <div className="connector-settings-actions">
        {!authenticated && busy ? (
          <button
            type="button"
            className="btn"
            disabled={cancelling || typeof onAuthCancel !== "function"}
            onClick={() => onAuthCancel?.(connectorIdOf(connector))}
          >
            {cancelling ? t("connectors:auth.cancelling") : t("connectors:auth.cancelConnection")}
          </button>
        ) : !authenticated && methods.map((method) => (
          <button
            key={method.id}
            type="button"
            className="btn primary"
            onClick={() => onAuthStart?.(connectorIdOf(connector), method.id)}
          >
            {methods.length === 1
              ? t("common:actions.connect")
              : t("connectors:auth.connectMethod", { method: method.name })}
          </button>
        ))}
        {authenticated && methods.length > 0 && (
          <button
            type="button"
            className="btn"
            disabled={busy}
            onClick={() => onLogout?.(connectorIdOf(connector))}
          >
            {busy ? t("connectors:auth.disconnecting") : t("common:actions.logout")}
          </button>
        )}
      </div>
    </article>
  );
}

export default function Header({
  modelChangeBusy,
  onRefreshHeaderModels,
  onSaveEndpoint,
  onToggleChats,
  chatsOpen = false,
  showChatToggle = true,
  mainView = "chat",
  onNavGame,
  onNavLibrary,
  onNavImage,
  onNavBestiary,
  onNavAtlas,
  onOpenSearch,
  imageLabEnabled = false,
  srv,
  sidecarStatus,
  connectors,
  models,
  connectorModelsLoadingIds = [],
  onEnsureConnectorModels,
  modelBinding,
  settings,
  settingsOptions,
  onModelChange,
  onSettingsChange,
  connectorAuthBusyIds = [],
  connectorAuthCancellingIds = [],
  connectorAuthPrompts = {},
  onConnectorAuthStart,
  onConnectorAuthCancel,
  onConnectorLogout,
}) {
  const { i18n, t } = useTranslation(["common", "connectors", "settings"]);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const interfaceLanguage = resolveUiLanguage(i18n.resolvedLanguage || i18n.language);

  const binding = normalizeModelBinding(modelBinding || {
    connector_id: srv.backend,
    model_id: srv.model,
  });
  const activeConnector = connectorById(connectors, binding.connector_id);
  const chip = activeConnector ? connectorName(activeConnector) : binding.connector_id || "…";
  const conn = connectorStatus(activeConnector, t, interfaceLanguage);
  const sidecar = sidecarUiStatus(sidecarStatus, t);

  // Nav highlight: the studios (world/story/character) live inside Библиотека.
  const isGame = mainView === "chat";
  const isImage = mainView === "image";
  const isBestiary = mainView === "bestiary";
  const isAtlas = mainView === "atlas";
  const isLibrary = !isGame && !isImage && !isBestiary && !isAtlas;
  const isStudio = mainView.endsWith("-studio");

  return (
    <header>
      <div className="header-left">
      {showChatToggle && onToggleChats && (
        <Tooltip
          className="tooltip-wrap"
          tipClassName="ui-tip-wrap"
          focusable={false}
          disabled={chatsOpen}
          content={
            <TipContent
              title={t(chatsOpen ? "common:sidebar.hide" : "common:sidebar.show")}
              note={t(chatsOpen ? "common:sidebar.hideNote" : "common:sidebar.showNote")}
            />
          }
        >
          <button
            type="button"
            className={
              "btn btn-icon chat-toggle" +
              (chatsOpen ? " is-active" : "") +
              (isGame ? "" : " chat-toggle--offgame")
            }
            onClick={onToggleChats}
            aria-label={t(chatsOpen ? "common:sidebar.collapse" : "common:sidebar.expand")}
            aria-expanded={chatsOpen}
            aria-controls="chat-history-sidebar"
          >
            <Icon name="panel-left" size={16} />
          </button>
        </Tooltip>
      )}
      <h1>
        <span className="logo-tile" aria-hidden="true">
          <Icon name="d20" size={24} className="logo-mark" />
        </span>
        <span>Tale<b>Shift</b></span>
      </h1>
      </div>
      <nav className="header-nav" aria-label={t("common:nav.sections")}>
        <button
          type="button"
          className={"header-nav-btn" + (isGame ? " active" : "")}
          title={t("common:nav.game")}
          onClick={onNavGame}
          aria-current={isGame ? "page" : undefined}
        >
          <Icon name="d20" size={14} />
          <span>{t("common:nav.game")}</span>
        </button>
        <button type="button" className={"header-nav-btn" + (isAtlas ? " active" : "")}
          title={t("atlas:title")}
          onClick={onNavAtlas} aria-current={isAtlas ? "page" : undefined}>
          <Icon name="map" size={14} /><span>{t("atlas:title")}</span>
        </button>
        <button
          type="button"
          className={"header-nav-btn" + (isLibrary ? " active" : "")}
          title={t("common:nav.library")}
          onClick={onNavLibrary}
          aria-current={isLibrary ? "page" : undefined}
        >
          <Icon name="book" size={14} />
          <span>{t("common:nav.library")}</span>
        </button>
        {imageLabEnabled && (
          <button
            type="button"
            className={"header-nav-btn" + (isImage ? " active" : "")}
            title={t("common:nav.imageLab")}
            onClick={onNavImage}
            aria-current={isImage ? "page" : undefined}
          >
            <Icon name="image" size={14} />
            <span>{t("common:nav.imageLab")}</span>
          </button>
        )}
        <button type="button" className={"header-nav-btn" + (isBestiary ? " active" : "")}
          title={t("bestiary:title")}
          onClick={onNavBestiary} aria-current={isBestiary ? "page" : undefined}>
          <Icon name="paw" size={14} /><span>{t("bestiary:title")}</span>
        </button>
      </nav>
      <div className="header-right">
      {onOpenSearch && (
        <button
          type="button"
          className="header-search-trigger"
          onClick={onOpenSearch}
          aria-label={t("common:search.open")}
          aria-keyshortcuts="Control+K Meta+K"
        >
          <Icon name="search" size={15} />
          <span>{t("common:search.label")}</span>
          <kbd>Ctrl K</kbd>
        </button>
      )}
      {conn ? (
        <Tooltip
          content={<ConnTooltip status={conn} />}
          tipClassName="conn-tip-wrap"
          className="chip chip-conn"
        >
          <span className={"conn-dot " + conn.level} aria-hidden="true" />
          <span className="chip-conn-label">{chip}</span>
        </Tooltip>
      ) : (
        <span className="chip">{chip}</span>
      )}
      {sidecar && (
        <Tooltip
          content={<SidecarTooltip status={sidecarStatus} ui={sidecar} />}
          tipClassName="conn-tip-wrap"
          className={"chip chip-sidecar " + sidecar.level}
        >
          <span className={"conn-dot " + sidecar.level} aria-hidden="true" />
          <span className="chip-sidecar-label">{sidecar.label}</span>
        </Tooltip>
      )}
      {!isStudio && (
        <HeaderModelPicker binding={binding} connectors={connectors} models={models} speed={srv.gameSpeed}
          loadingIds={connectorModelsLoadingIds} busy={modelChangeBusy}
          onChange={onModelChange} onRefresh={onRefreshHeaderModels} />
      )}
      <div className="header-actions">
        <Tooltip
          className="tooltip-wrap"
          tipClassName="ui-tip-wrap"
          focusable={false}
          content={
            <TipContent
              title={t("settings:tooltip.title")}
              note={t("settings:tooltip.note")}
            />
          }
        >
          <button
            className="icon-btn"
            onClick={() => setSettingsOpen(true)}
            aria-label={t("settings:title")}
          >
            <Icon name="sliders" size={16} />
          </button>
        </Tooltip>
      </div>
      </div>
      {settingsOpen && (
        <SettingsModal
          settings={settings}
          onSaveEndpoint={onSaveEndpoint}
          settingsOptions={settingsOptions}
          sidecarStatus={sidecarStatus}
          binding={binding}
          models={models}
          connectorModelsLoadingIds={connectorModelsLoadingIds}
          onEnsureConnectorModels={onEnsureConnectorModels}
          connectors={connectors}
          connectorAuthBusyIds={connectorAuthBusyIds}
          connectorAuthCancellingIds={connectorAuthCancellingIds}
          connectorAuthPrompts={connectorAuthPrompts}
          onApply={onSettingsChange}
          onClose={() => setSettingsOpen(false)}
          ConnectorSettingsCard={ConnectorSettingsCard}
          onConnectorAuthStart={onConnectorAuthStart}
          onConnectorAuthCancel={onConnectorAuthCancel}
          onConnectorLogout={onConnectorLogout}
        />
      )}
    </header>
  );
}
