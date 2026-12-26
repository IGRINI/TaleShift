import { isMini, windowAction } from "../mini.js";
import { MiniWindowButtons } from "./MiniRail.jsx";
import { useTranslation } from "react-i18next";
import { resolveUiLanguage } from "../i18n/index.js";
import Icon from "./Icon.jsx";
import SettingsModal from "./SettingsModal.jsx";
import Tooltip, { TipContent } from "./Tooltip.jsx";
import { ConnectorAuthPrompt } from "./ConnectorModelPicker.jsx";
import ConnectorEndpointFields from "./ConnectorEndpointFields.jsx";
import { headerStatus } from "../headerStatus.js";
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

function fmtElapsed(ms, t) {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 0) return "";
  const sec = Math.round(ms / 1000);
  if (sec < 60) return t("common:duration.seconds", { count: sec });
  const min = Math.floor(sec / 60);
  const rest = sec % 60;
  const minutes = t("common:duration.minutes", { count: min });
  return rest ? `${minutes} ${t("common:duration.seconds", { count: rest })}` : minutes;
}

function componentDescription(component) {
  if (!component?.enabled) return "";
  const provider = { openai: "OpenAI", voicestudio: component.model === "OmniVoice" ? "TaleShift" : "VoiceStudio", omnivoice: "TaleShift", codex: "Codex", grok: "Grok" }[component.provider];
  const parts = [provider, component.model, ...(Array.isArray(component.models) ? component.models : []),
    component.device?.toUpperCase(), component.quant, component.comfy_up && "ComfyUI"];
  return [...new Set(parts.filter(Boolean))].join(" · ");
}

function HeaderStatus({ connector, status }) {
  const { t } = useTranslation(["common", "settings", "connectors"]);
  const { level, rows } = headerStatus(connector?.level, status);
  const elapsed = fmtElapsed(status?.elapsed_ms, t);
  const timeout = fmtElapsed(status?.ready_timeout_ms, t);
  const details = [
    ...(connector?.rows || []),
    status?.base_url && { k: t("settings:sidecar.url"), v: status.base_url },
    status?.pid && { k: t("settings:sidecar.pid"), v: status.pid },
    elapsed && { k: t("settings:sidecar.elapsed"), v: timeout ? t("settings:sidecar.elapsedOf", { elapsed, timeout }) : elapsed },
    status?.manager_state && {
      k: t("settings:sidecar.state"),
      v: t("settings:sidecar.states." + status.manager_state, { defaultValue: t("settings:sidecar.states.unknown") }),
    },
  ].filter(Boolean);
  const stateLabel = state => ["failed", "busy", "idle", "unavailable"].includes(state)
    ? t("status." + state) : t("settings:sidecar." + state);
  const problem = status?.error ? localizeServerMessage(status, t, { fallbackText: t("settings:sidecar.unavailableTitle") })
    : status?.state === "failed" ? t("settings:sidecar.failedTitle")
    : status?.state === "unavailable" ? t("settings:sidecar.unavailableTitle")
    : status?.enabled && !status.ready ? t("settings:sidecar.loadingTitle") : "";
  return (
    <Tooltip className="chip header-status" tipClassName="conn-tip-wrap" pinnable content={
      <div className="conn-tip">
        <div className="conn-tip-head">
          <span className={"conn-dot " + (connector?.level || "off")} />
          <b>{connector?.title || t("connectors:auth.unknown")}</b>
        </div>
        {connector?.note && <small className="conn-tip-note">{connector.note}</small>}
        {rows.map(({ key, level, state, component }) => {
          const info = componentDescription(component);
          const worker = ["voicestudio", "omnivoice"].includes(component?.provider) && component.voicestudio_state;
          const error = level === "error" && (worker
            ? t("settings:speech.worker." + worker, { defaultValue: component.error || "" })
            : component?.error);
          return <div key={key} className="service-line">
            <span className={"conn-dot " + level} />
            <span>{t("status." + key)}</span>
            <span className={"conn-status " + level}>{stateLabel(state)}</span>
            {info && <small>{info}</small>}
            {error && error !== problem && <small className="conn-status error">{error}</small>}
          </div>;
        })}
        {problem && <small className="conn-tip-note">{problem}</small>}
        {details.length > 0 && <details>
          <summary>{t("status.details")}</summary>
          {details.map(({ k, v }, i) => <div key={i} className="conn-tip-row"><span>{k}</span><span>{v}</span></div>)}
        </details>}
      </div>
    }>
      <span className={"conn-dot " + level} aria-hidden="true" />
      <span className="header-status-label">{t("status.label")}</span>
    </Tooltip>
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
  pulse = false,
  wide = false,
  sceneOpen,
  onToggleScene,
  settingsOpen,
  setSettingsOpen,
  onMiniSheet,
  modelPicker,
  speechToggle,
  onSaveEndpoint,
  onToggleChats,
  chatsOpen = false,
  showChatToggle = true,
  mainView = "chat",
  onNavGame,
  onNavLibrary,
  onNavBestiary,
  onNavAtlas,
  onNewGame,
  newGameDisabled,
  srv,
  sidecarStatus,
  connectors,
  models,
  connectorModelsLoadingIds = [],
  onEnsureConnectorModels,
  modelBinding,
  settings,
  settingsOptions,
  onSettingsChange,
  connectorAuthBusyIds = [],
  connectorAuthCancellingIds = [],
  connectorAuthPrompts = {},
  onConnectorAuthStart,
  onConnectorAuthCancel,
  onConnectorLogout,
}) {
  const { i18n, t } = useTranslation(["common", "connectors", "settings"]);
  const interfaceLanguage = resolveUiLanguage(i18n.resolvedLanguage || i18n.language);

  const binding = normalizeModelBinding(modelBinding || {
    connector_id: srv.backend,
    model_id: srv.model,
  });
  const activeConnector = connectorById(connectors, binding.connector_id);
  const conn = connectorStatus(activeConnector, t, interfaceLanguage);

  // Nav highlight: the studios (world/story/character) live inside Библиотека.
  const isGame = mainView === "chat";
  const isBestiary = mainView === "bestiary";
  const isAtlas = mainView === "atlas";
  const isLibrary = !isGame && !isBestiary && !isAtlas;
  const sceneAction = t(sceneOpen ? "game:scenePanel.collapseAria" : "game:scenePanel.expandAria");

  return (
    <header onMouseDown={isMini ? event => {
      if (event.button === 0 && event.target === event.currentTarget) windowAction("drag");
    } : undefined}>
      <div className="header-left">
      {wide && isGame ? (
        <button type="button" className="icon-btn mini-scene-toggle" onClick={onToggleScene}
          aria-expanded={sceneOpen} aria-controls="scene-panel" aria-label={sceneAction} title={sceneAction}>
          <Icon name={sceneOpen ? "panel-close" : "panel-open"} size={21} />
        </button>
      ) : onMiniSheet ? (
        <button type="button" className="icon-btn" onClick={onMiniSheet}
          aria-label={t("game:scenePanel.characterSheet")} title={t("game:scenePanel.characterSheet")}>
          <Icon name="panel-left" size={20} />
        </button>
      ) : showChatToggle && onToggleChats && (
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
      {!pulse && <h1>
        <span className="logo-tile" aria-hidden="true">
          <Icon name="d20" size={24} className="logo-mark" />
        </span>
        <span>Tale<b>Shift</b></span>
      </h1>}
      </div>
      <nav className="header-nav" aria-label={t("common:nav.sections")}>
        <button
          type="button"
          className={"header-nav-btn" + (isGame ? " active" : "")}
          title={t("common:nav.game")}
          onClick={onNavGame}
          aria-current={isGame ? "page" : undefined}
        >
          <Icon name={pulse ? "message" : "d20"} size={14} />
          <span>{t("common:nav.game")}</span>
        </button>
        <button type="button" className={"header-nav-btn" + (isAtlas ? " active" : "")}
          title={t("atlas:title")}
          onClick={onNavAtlas} aria-current={isAtlas ? "page" : undefined}>
          <Icon name="map" size={14} /><span>{t("atlas:title")}</span>
        </button>
        {onNewGame && <button type="button" className="header-nav-btn" onClick={onNewGame}
          disabled={newGameDisabled} aria-label={t("game:history.newGameAria")} title={t("game:history.newGameAria")}>
          <Icon name="plus" size={16} /><span>{t("game:history.newGameShort")}</span>
        </button>}
        {!onNewGame && <button
          type="button"
          className={"header-nav-btn" + (isLibrary ? " active" : "")}
          title={t("common:nav.library")}
          onClick={onNavLibrary}
          aria-current={isLibrary ? "page" : undefined}
        >
          <Icon name="book" size={14} />
          <span>{t("common:nav.library")}</span>
        </button>}
        {!onNewGame && <button type="button" className={"header-nav-btn" + (isBestiary ? " active" : "")}
          title={t("bestiary:title")}
          onClick={onNavBestiary} aria-current={isBestiary ? "page" : undefined}>
          <Icon name="paw" size={14} /><span>{t("bestiary:title")}</span>
        </button>}
      </nav>
      <div className="header-right">
      <HeaderStatus connector={conn} status={sidecarStatus} />
      {modelPicker}
      {speechToggle}
      {isMini && <MiniWindowButtons wide={wide} />}
      {!pulse && <div className="header-actions">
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
      </div>}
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
