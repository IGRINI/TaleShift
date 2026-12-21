import { useState } from "react";
import { useTranslation } from "react-i18next";

export default function ConnectorEndpointFields({ connector, onSave }) {
  const { t } = useTranslation("connectors");
  const { endpoint } = connector;
  const [baseUrl, setBaseUrl] = useState(endpoint.base_url);
  const [apiKey, setApiKey] = useState("");
  const [useSavedKey, setUseSavedKey] = useState(true);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState(null);
  const url = baseUrl.trim().replace(/\/+$/, "");
  const hasSavedKey = endpoint.has_api_key && url === endpoint.base_url;
  const keepKey = hasSavedKey && useSavedKey;
  const pending = url !== endpoint.base_url || !!apiKey.trim() || (hasSavedKey && !useSavedKey);

  const save = async () => {
    if (!url || busy) return;
    setBusy(true);
    setResult(null);
    try {
      const saved = await onSave(connector.id, {
        base_url: url,
        ...(keepKey ? {} : { api_key: apiKey.trim() }),
      });
      setBaseUrl(saved.endpoint.base_url);
      setApiKey("");
      setUseSavedKey(true);
      setResult({ model: saved.default_model_id });
    } catch (error) {
      setResult({ error: [401, 403].includes(error.payload?.httpStatus) ? "keyRejected" : "failed" });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="connector-endpoint-fields" onKeyDown={(event) => {
      if (event.key === "Enter" && ["url", "password"].includes(event.target.type)) {
        event.preventDefault();
        void save();
      }
    }}>
      <label className="field">
        <span>{t("endpoint.url")}</span>
        <input className="control" type="url" form="" value={baseUrl} placeholder="http://127.0.0.1:47831/api"
          disabled={busy} spellCheck={false} onChange={(event) => {
            setBaseUrl(event.target.value);
            setResult(null);
          }} />
      </label>
      {hasSavedKey && (
        <label className="field check-field">
          <span>{t("endpoint.useSavedKey")}</span>
          <input type="checkbox" checked={useSavedKey} disabled={busy} onChange={(event) => {
            setUseSavedKey(event.target.checked);
            setApiKey("");
            setResult(null);
          }} />
        </label>
      )}
      {!keepKey && (
        <label className="field">
          <span>{t("endpoint.apiKey")}</span>
          <input className="control" type="password" value={apiKey} autoComplete="new-password" disabled={busy}
            onChange={(event) => { setApiKey(event.target.value); setResult(null); }} />
        </label>
      )}
      {pending && <p className="settings-note" role="status">{t("settings:endpointPending")}</p>}
      <div className="connector-settings-actions">
        <button type="button" className="btn primary" disabled={!url || busy} onClick={save}>
          {t(busy ? "endpoint.checking" : "endpoint.save")}
        </button>
      </div>
      {result?.error && <p className="settings-note" role="alert">{t(`endpoint.${result.error}`)}</p>}
      {result?.model && <p className="settings-note" role="status">{t("endpoint.connected", { model: result.model })}</p>}
    </div>
  );
}
