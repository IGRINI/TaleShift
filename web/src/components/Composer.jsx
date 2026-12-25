import Icon from "./Icon.jsx";
import { isMini } from "../mini.js";
import PlayerTextInput from "./PlayerTextInput.jsx";
import { trackComposerViewport } from "../composerViewport.js";
import RewindDialog from "./RewindDialog.jsx";
import { requestsRewind } from "../rewind.js";
import { chapterBudget } from "../chapterBudget.js";
import { CompactProgress } from "./Chapters.jsx";
import { useRef, useState, useEffect, useCallback, useContext } from "react";
import Tooltip, { TipContent } from "./Tooltip.jsx";
import { fmtK } from "../util.js";
import { transcribeAudio } from "../api.js";
import { VisibilityContext } from "../devSettings.js";
import { setAudioSessionType } from "../ttsStore.js";
import { useTranslation } from "react-i18next";
import { localizeServerMessage } from "../serverMessages.js";

function lanHttpsUrl() {
  const url = new URL(window.location.href);
  const port = url.port || "80";
  url.protocol = "https:";
  url.port = port;
  return url.href;
}

// Pick a MediaRecorder MIME the browser actually supports, preferring Opus.
function pickRecorderMime() {
  if (typeof MediaRecorder === "undefined") return "";
  const candidates = [
    "audio/webm;codecs=opus",
    "audio/webm",
    "audio/ogg;codecs=opus",
    "audio/mp4",
  ];
  for (const mime of candidates) {
    if (MediaRecorder.isTypeSupported?.(mime)) return mime;
  }
  return "";
}

// True on touch devices (phones/tablets) whose primary pointer is coarse and
// where the on-screen keyboard's Enter is a plain newline — there is no
// Shift+Enter, so Enter must NOT submit. Desktops (fine pointer) keep
// Enter-to-send / Shift+Enter-for-newline.
function useSoftKeyboard() {
  const [soft, setSoft] = useState(
    () => typeof window !== "undefined" && window.matchMedia("(pointer: coarse)").matches
  );
  useEffect(() => {
    if (typeof window === "undefined") return;
    const mq = window.matchMedia("(pointer: coarse)");
    const on = (e) => setSoft(e.matches);
    mq.addEventListener?.("change", on);
    return () => mq.removeEventListener?.("change", on);
  }, []);
  return soft;
}

function usageTitle(run, t) {
  return [
    t("usage.run.title"),
    t("usage.run.turns", { count: run.turns || 0 }),
    t("usage.run.calls", { count: run.calls || 0 }),
    t("usage.run.input", { count: run.in || 0 }),
    t("usage.run.output", { count: run.out || 0 }),
    t("usage.run.cached", { count: run.cached || 0 }),
    t("usage.run.gm", { tokens: run.gm_tokens || 0, calls: run.gm_calls || 0 }),
    t("usage.run.characters", { tokens: run.npc_tokens || 0, calls: run.npc_calls || 0 }),
    t("usage.run.peak", { count: run.peak_context || 0 }),
    t("usage.run.time", { seconds: run.secs || 0 }),
  ].join("\n");
}

function RunUsage({ run }) {
  const { t } = useTranslation("game");
  const data = run || {};
  return (
    <Tooltip as="aside" className="run-usage" content={usageTitle(data, t)}>
      <div className="run-usage-label">{t("usage.run.shortTitle")}</div>
      <div className="run-usage-main">
        <b>{fmtK(data.tokens || 0)}</b>
        <span>{t("usage.tokens")}</span>
      </div>
      <div className="run-usage-grid">
        <span>{t("usage.cache")}</span>
        <b>{fmtK(data.cached || 0)}</b>
        <span>{t("usage.characters")}</span>
        <b>{fmtK(data.npc_tokens || 0)}</b>
      </div>
    </Tooltip>
  );
}

function percent(used, limit) {
  const u = Number(used || 0);
  const l = Number(limit || 0);
  if (!l || l <= 0) return 0;
  return Math.max(0, Math.min(100, Math.round((u / l) * 100)));
}

export function ContextRing({ context, modelWindow, placement = "left" }) {
  const { t, i18n } = useTranslation("game");
  const { active, limit, check, compact } = chapterBudget(context, modelWindow);
  if (!limit) return null;

  const used = percent(active, limit);
  const tone = active >= compact ? "danger" : active >= check ? "warn" : "normal";
  const title = t("usage.context.ringTitle", { percent: used });
  const locale = i18n.resolvedLanguage || i18n.language;
  const tokens = t("usage.context.ringTokens", {
    used: active.toLocaleString(locale),
    limit: limit.toLocaleString(locale),
  });
  return (
    <Tooltip
      className="context-ring"
      placement={placement}
      pinnable
      content={<div className="ui-tip-head"><b>{title}</b><span>{tokens}</span></div>}
    >
      <svg width="16" height="16" viewBox="0 0 16 16" fill="none" strokeWidth="2"
        role="img" aria-label={title} data-tone={tone}>
        <circle cx="8" cy="8" r="6.75" stroke="var(--border-2)" />
        {used > 0 && (
          <circle cx="8" cy="8" r="6.75" stroke="currentColor" strokeLinecap="round"
            transform="rotate(-90 8 8)" pathLength="100" strokeDasharray={`${used} 100`} />
        )}
      </svg>
    </Tooltip>
  );
}

function Meter({ value }) {
  return (
    <div className="context-detail-meter" aria-hidden="true">
      <span style={{ width: `${Math.max(0, Math.min(100, value || 0))}%` }} />
    </div>
  );
}

function DetailRow({ label, value, pct }) {
  return (
    <div className="context-detail-row">
      <span>{label}</span>
      <b>{value}</b>
      {pct != null ? <em>{pct}%</em> : null}
    </div>
  );
}

function ContextDetails({ context, modelWindow }) {
  const { t } = useTranslation("game");
  const data = context || {};
  const gm = data.gm || {};
  const npcs = (data.npcs && data.npcs.length ? data.npcs : data.npc?.name ? [data.npc] : []);
  const { active, limit: gmLimit, untilCheck } = chapterBudget(context, modelWindow);
  const gmContextPct = percent(active, gmLimit);
  const gmCompactPct = percent(gm.history, gmLimit);

  return (
    <div className="context-tip-panel">
      <div className="context-tip-head">
        <b>{t("usage.context.modelContext")}</b>
        <span>
          {t("usage.context.compact", { value: gmLimit ? fmtK(gmLimit) : "?" })}
          {modelWindow ? ` · ${t("usage.context.window", { value: fmtK(modelWindow) })}` : ""}
        </span>
      </div>

      <div className="context-detail-card">
        <div className="context-detail-title">
          <b style={{ color: "var(--gm)" }}>{t("usage.gm")}</b>
          <span>{fmtK(active)} / {gmLimit ? fmtK(gmLimit) : "?"}</span>
        </div>
        <Meter value={gmContextPct} />
        <DetailRow label={t("usage.active")} value={`${fmtK(active)} / ${gmLimit ? fmtK(gmLimit) : "?"}`} pct={gmContextPct} />
        <DetailRow label={t("usage.history")} value={`${fmtK(gm.history || 0)} / ${fmtK(gmLimit)}`} pct={gmCompactPct} />
        <DetailRow label={t("usage.untilChapterCheck")} value={t("usage.tokenCountShort", { count: fmtK(untilCheck) })} />
        <DetailRow label={t("usage.summary")} value={t("usage.tokenCountShort", { count: fmtK(gm.summary || 0) })} />
      </div>

      <div className="context-detail-section">
        <span>{t("usage.characterSessions")}</span>
        <b>{npcs.filter((npc) => npc.has_session).length}/{npcs.length}</b>
      </div>

      {npcs.length ? (
        npcs.map((npc) => {
          const contextPct = percent(npc.active, npc.limit);
          const compactPct = percent(npc.history, npc.limit);
          const npcLimit = npc.limit || 0;
          return (
            <div className={"context-detail-card npc" + (npc.has_session ? "" : " inactive")} key={npc.id || npc.name}>
              <div className="context-detail-title">
                <b style={{ color: npc.color || "var(--entity-unknown)" }}>{npc.name || npc.id || t("scene.characterFallback")}</b>
                <span>{npc.has_session ? t("usage.hasHistory") : t("usage.notCalled")}</span>
              </div>
              <Meter value={contextPct} />
              <DetailRow label={t("usage.active")} value={`${fmtK(npc.active || 0)} / ${npcLimit ? fmtK(npcLimit) : "?"}`} pct={contextPct} />
              <Meter value={compactPct} />
              <DetailRow label={t("usage.history")} value={`${fmtK(npc.history || 0)} / ${fmtK(npc.limit || 0)}`} pct={compactPct} />
              <DetailRow label={t("usage.untilCompact")} value={t("usage.tokenCountShort", { count: fmtK(npc.remaining || 0) })} />
              {npc.summary ? <DetailRow label={t("usage.summary")} value={t("usage.tokenCountShort", { count: fmtK(npc.summary) })} /> : null}
            </div>
          );
        })
      ) : (
        <div className="context-detail-empty">{t("usage.noCharacterSessions")}</div>
      )}

      <div className="context-detail-foot">{t("usage.worldScene", { count: fmtK(data.world || 0) })}</div>
    </div>
  );
}

function ContextUsage({ context, modelWindow }) {
  const { t } = useTranslation("game");
  const data = context || {};
  const gm = data.gm || {};
  const { active: gmActive, limit, untilCheck } = chapterBudget(context, modelWindow);
  const contextPct = percent(gmActive, limit);
  const compactPct = percent(gm.history, limit);
  return (
    <Tooltip
      as="aside"
      className="context-usage"
      tipClassName="context-tip"
      content={<ContextDetails context={data} modelWindow={modelWindow} />}
    >
      <div className="context-usage-label">{t("usage.context.gmContext")}</div>
      <div className="context-usage-main">
        <b>{fmtK(gmActive)}</b>
        <span>{t("usage.tokens")}</span>
        {limit ? <em>{contextPct}%</em> : null}
      </div>
      <div className="context-meter" aria-hidden="true">
        <span style={{ width: `${contextPct}%` }} />
      </div>
      <div className="context-usage-grid">
        <span>{t("usage.historyTitle")}</span>
        <b>{fmtK(gm.history || 0)} / {fmtK(limit)} · {compactPct}%</b>
        <span>{t("usage.untilChapterCheck")}</span>
        <b>{fmtK(untilCheck)}</b>
      </div>
    </Tooltip>
  );
}

function QuickReplies({ playerOptions, busy, onPick }) {
  const { t } = useTranslation("game");
  const options = Array.isArray(playerOptions?.options) ? playerOptions.options : [];
  const question = playerOptions?.question || t("quickReplies.defaultQuestion");
  const [collapsed, setCollapsed] = useState(false);
  // Re-expand automatically whenever a fresh batch of suggestions arrives.
  const sig = options.map((o) => o.label).join("|") + "::" + question;
  useEffect(() => {
    setCollapsed(false);
  }, [sig]);
  if (!options.length) return null;
  return (
    <section
      className={"quick-replies" + (collapsed ? " collapsed" : "")}
      aria-label={t("quickReplies.aria")}
    >
      <div className="quick-replies-head">
        <span className="quick-replies-q">{question}</span>
        <Tooltip
          className="tooltip-wrap"
          tipClassName="ui-tip-wrap"
          focusable={false}
          content={
            <TipContent
              title={collapsed ? t("quickReplies.show") : t("quickReplies.hide")}
              note={collapsed ? t("quickReplies.showNote") : t("quickReplies.hideNote")}
            />
          }
        >
          <button
            type="button"
            className="quick-replies-toggle"
            onClick={() => setCollapsed((c) => !c)}
            aria-expanded={!collapsed}
            aria-label={collapsed ? t("quickReplies.expandAria") : t("quickReplies.collapseAria")}
          >
            <Icon name={collapsed ? "chevron-up" : "chevron-down"} size={14} />
          </button>
        </Tooltip>
      </div>
      {collapsed ? null : (
        <div className="quick-replies-list">
          {options.map((option, index) => (
            <Tooltip
              key={`${option.label}:${index}`}
              className="tooltip-block"
              tipClassName="ui-tip-wrap"
              focusable={false}
              content={
                <TipContent
                  title={option.label}
                  subtitle={t("quickReplies.subtitle")}
                  rows={[[t("quickReplies.sends"), option.message]]}
                />
              }
            >
              <button
                type="button"
                className="quick-reply"
                disabled={busy}
                onClick={() => onPick(option.message)}
              >
                <b aria-hidden="true">{index + 1}</b>
                <span>{option.label}</span>
                <small>{option.message}</small>
              </button>
            </Tooltip>
          ))}
        </div>
      )}
    </section>
  );
}

export default function Composer({
  drafts,
  onSend,
  onInterruptReading,
  chatId,
  messages,
  onBranchFrom,
  onStop,
  busy,
  generating = false,
  status,
  compaction,
  playerOptions,
  runUsage,
  contextUsage,
  modelWindow,
  speechToTextEnabled = false,
  localStt = null,
  speechMuted = false,
  onToggleSpeech,
}) {
  const { t } = useTranslation("game");
  const [value, setValue] = useState(() => drafts?.get(chatId) || "");
  useEffect(() => {
    if (!drafts || !chatId) return;
    if (value) drafts.set(chatId, value);
    else drafts.delete(chatId);
  }, [value, chatId, drafts]);
  const [rewind, setRewind] = useState(null);
  useEffect(() => setRewind(null), [chatId]);
  const ref = useRef(null);
  const softKeyboard = useSoftKeyboard();
  const vis = useContext(VisibilityContext);

  useEffect(() => trackComposerViewport(ref.current), []);

  // Auto-grow: reset to content height; CSS max-height caps it and switches to
  // an inner scroll once the limit is reached.
  const resize = useCallback(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = el.scrollHeight + "px";
  }, []);

  useEffect(() => {
    resize();
  }, [value, resize]);

  useEffect(() => {
    const input = ref.current;
    let width = input.clientWidth;
    const observer = new ResizeObserver(() => {
      if (width === input.clientWidth) return;
      width = input.clientWidth;
      resize();
    });
    observer.observe(input);
    return () => observer.disconnect();
  }, [resize]);

  const [recording, setRecording] = useState(false);
  const [transcribing, setTranscribing] = useState(false);
  const [voiceError, setVoiceError] = useState("");
  const [showHttps, setShowHttps] = useState(false);
  const audioFile = useRef(null);
  const request = useRef(null);
  const recRef = useRef(null); // MediaRecorder
  const streamRef = useRef(null); // MediaStream
  const blobRef = useRef(null); // last recording, kept so a failed transcription can be retried
  const attemptRef = useRef(0); // bumped to invalidate stale / cancelled transcriptions
  const micApi =
    typeof navigator !== "undefined" &&
    !!navigator.mediaDevices?.getUserMedia &&
    typeof MediaRecorder !== "undefined";
  const needsHttps = !micApi && typeof window !== "undefined" &&
    window.isSecureContext === false && window.location.protocol === "http:";
  const canUpload = !!localStt && !micApi;
  const useFile = canUpload && !needsHttps;
  const micSupported = speechToTextEnabled && (micApi || needsHttps || canUpload);
  const inputLabel = t(useFile ? "voice.audioFile" : "voice.input");
  const inputNote = needsHttps ? t("voice.httpsRequired")
    : useFile ? t("voice.fileNote")
    : localStt ? t("voice.localNote", { model: localStt.model || "Whisper" }) : t("voice.inputNote");

  const stopStream = useCallback(() => {
    streamRef.current?.getTracks().forEach((track) => track.stop());
    streamRef.current = null;
    // Hand the iOS audio session back to playback so TTS returns to the
    // loudspeaker instead of staying on the earpiece after recording.
    setAudioSessionType("playback");
  }, []);

  useEffect(
    () => () => {
      attemptRef.current++;
      request.current?.abort();
      try {
        if (recRef.current && recRef.current.state !== "inactive") recRef.current.stop();
      } catch {
        /* ignore */
      }
      stopStream();
    },
    [stopStream]
  );

  const insertTranscript = useCallback(
    (text) => {
      const clean = String(text || "").trim();
      if (!clean) return;
      setValue((prev) => (prev.trim() ? prev.replace(/\s*$/, "") + " " + clean : clean));
      requestAnimationFrame(() => {
        resize();
        ref.current?.focus();
      });
    },
    [resize]
  );

  const sendVoice = useCallback(
    async (blob) => {
      if (!blob || !blob.size) return;
      blobRef.current = blob;
      const token = ++attemptRef.current;
      const controller = new AbortController();
      request.current = controller;
      setShowHttps(false);
      setVoiceError("");
      setTranscribing(true);
      try {
        const text = await transcribeAudio(blob, controller.signal);
        if (token !== attemptRef.current) return; // cancelled or superseded
        setTranscribing(false);
        if (text.trim()) {
          blobRef.current = null;
          insertTranscript(text);
        } else {
          blobRef.current = null;
          setVoiceError(t("voice.emptyResult"));
        }
      } catch (err) {
        if (token !== attemptRef.current) return;
        setTranscribing(false);
        setVoiceError(localizeServerMessage(err, t, {
          fallbackText: t("voice.recognitionError"),
        }));
      }
    },
    [insertTranscript, t]
  );

  const startRecording = useCallback(async () => {
    if (recording || transcribing) return;
    setVoiceError("");
    if (needsHttps) {
      setShowHttps(true);
      return;
    }
    if (useFile) {
      audioFile.current?.click();
      return;
    }
    if (!micApi) {
      setVoiceError(t("voice.unsupported"));
      return;
    }
    try {
      // Tell iOS this is a record session up front; stopStream() restores playback.
      setAudioSessionType("play-and-record");
      const attempt = ++attemptRef.current;
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      if (attempt !== attemptRef.current) {
        stream.getTracks().forEach(track => track.stop());
        return;
      }
      streamRef.current = stream;
      const mime = pickRecorderMime();
      const rec = new MediaRecorder(stream, mime ? { mimeType: mime } : undefined);
      const chunks = [];
      rec.ondataavailable = (e) => {
        if (e.data && e.data.size) chunks.push(e.data);
      };
      rec.onstop = () => {
        if (attempt !== attemptRef.current) return;
        recRef.current = null;
        const blob = new Blob(chunks, { type: rec.mimeType || mime || "audio/webm" });
        stopStream();
        setRecording(false);
        if (blob.size) sendVoice(blob);
        else setVoiceError(t("voice.emptyResult"));
      };
      recRef.current = rec;
      rec.start();
      setRecording(true);
    } catch {
      stopStream();
      setRecording(false);
      setVoiceError(t("voice.noAccess"));
    }
  }, [recording, transcribing, sendVoice, stopStream, micApi, needsHttps, useFile, t]);

  const stopRecording = useCallback(() => {
    const rec = recRef.current;
    if (rec && rec.state !== "inactive") {
      try {
        rec.stop();
      } catch {
        stopStream();
        setRecording(false);
      }
    }
  }, [stopStream]);

  const toggleRecord = useCallback(() => {
    if (recording) stopRecording();
    else startRecording();
  }, [recording, startRecording, stopRecording]);

  const retryVoice = useCallback(() => {
    if (blobRef.current) sendVoice(blobRef.current);
  }, [sendVoice]);

  const cancelVoice = useCallback(() => {
    attemptRef.current++; // drop any in-flight transcription result
    try {
      if (recRef.current && recRef.current.state !== "inactive") recRef.current.stop();
    } catch {
      /* ignore */
    }
    recRef.current = null;
    request.current?.abort();
    blobRef.current = null;
    stopStream();
    setRecording(false);
    setTranscribing(false);
    setVoiceError("");
    setShowHttps(false);
  }, [stopStream]);

  const sendBlocked = busy && !onInterruptReading;
  const submit = (message = value, asMessage = false) => {
    const t = message.trim();
    if (!t || sendBlocked) return;
    if (!asMessage && onBranchFrom && requestsRewind(t)) {
      onInterruptReading?.();
      setRewind({ chatId, text: t });
      return;
    }
    setRewind(null);
    if (onInterruptReading) onInterruptReading(t);
    else onSend(t);
    setValue("");
    requestAnimationFrame(() => {
      resize();
      ref.current?.focus();
    });
  };

  const onKeyDown = (e) => {
    // On phones/tablets Enter is a plain newline (no Shift+Enter) — never submit;
    // sending is done via the send button. Desktop keeps Enter-to-send.
    if (
      e.key === "Enter" &&
      !e.shiftKey &&
      !e.nativeEvent.isComposing &&
      !softKeyboard
    ) {
      e.preventDefault();
      submit();
    }
  };

  const voiceState = showHttps && needsHttps
    ? "https"
    : recording
    ? "recording"
    : transcribing
    ? "transcribing"
    : voiceError
    ? "error"
    : "idle";
  const showVoice = voiceState !== "idle";
  const voiceLabel = recording
    ? t("voice.recording")
    : transcribing
    ? t("voice.transcribing")
    : voiceError;

  return (
    <footer>
      {rewind && rewind.chatId === chatId && (
        <RewindDialog
          messages={messages}
          request={rewind.text}
          busy={busy}
          onCancel={() => setRewind(null)}
          onSend={() => submit(rewind.text, true)}
          onBranch={async (turn, text) => {
            await onBranchFrom(turn, text);
            setRewind(null);
            setValue(current => current.trim() === rewind.text ? "" : current);
          }}
        />
      )}
      <div className={"footer-main" + (vis.tokenCards ? "" : " no-usage")}>
        {vis.tokenCards ? <ContextUsage context={contextUsage} modelWindow={modelWindow} /> : null}
        <div className="composer-zone">
          <QuickReplies playerOptions={playerOptions} busy={sendBlocked} onPick={message => submit(String(message || ""))} />
          {showVoice ? (
            <div className={"voice-pending voice-" + voiceState} role="status">
              <span className="voice-ico" aria-hidden="true">
                {recording ? "●" : transcribing ? <Icon name="clock" size={14} /> : <Icon name="alert" size={14} />}
              </span>
              {voiceState === "https" ? (
                <div className="voice-https-options">
                  <span>{t("voice.httpsRequired")}</span>
                  <a className="voice-retry" href={lanHttpsUrl()}
                    target="_blank" rel="noopener noreferrer">{t("voice.openHttps")}</a>
                  {canUpload && (
                    <button type="button" className="voice-file" onClick={() => audioFile.current?.click()}>
                      {t("voice.audioFile")}
                    </button>
                  )}
                </div>
              ) : <span className="voice-text">{voiceLabel}</span>}
              {voiceState === "error" && blobRef.current ? (
                <button type="button" className="voice-retry" onClick={retryVoice}>
                  {t("actions.retry")}
                </button>
              ) : null}
              <Tooltip
                className="tooltip-wrap"
                tipClassName="ui-tip-wrap"
                focusable={false}
                content={
                  <TipContent
                    title={recording ? t("voice.cancelRecording") : t("voice.cancelVoice")}
                    note={recording ? t("voice.cancelRecordingNote") : t("voice.cancelVoiceNote")}
                  />
                }
              >
                <button
                  type="button"
                  className="voice-cancel"
                  onClick={cancelVoice}
                  aria-label={recording ? t("voice.cancelRecording") : t("voice.cancelVoice")}
                >
                  <Icon name="x" size={13} />
                </button>
              </Tooltip>
            </div>
          ) : null}
          <div className="composer">
            {onToggleSpeech && (
              <button type="button" className="mic-btn speech-toggle" aria-pressed={!speechMuted}
                title={t(speechMuted ? "tts.enable" : "tts.disable")}
                aria-label={t(speechMuted ? "tts.enable" : "tts.disable")} onClick={onToggleSpeech}>
                <Icon name={speechMuted ? "muted" : "volume"} size={20} />
              </button>
            )}
            <div className="inp-wrap">
              {isMini && (
                <button type="button" className="icon-btn mini-plus" popoverTarget="mini-tools"
                  title={t("common:mini.tools")} aria-label={t("common:mini.tools")}>
                  <Icon name="plus" size={20} />
                </button>
              )}
              <PlayerTextInput
                id="inp"
                inputRef={ref}
                rows={1}
                value={value}
                placeholder={t(isMini ? "common:mini.placeholder" : "composer.placeholder")}
                autoComplete="off"
                onValueChange={setValue}
                onKeyDown={onKeyDown}
              />
              <div className="composer-actions">
                {canUpload && <input ref={audioFile} type="file" accept="audio/*" capture="user" hidden
                  onChange={event => {
                    const file = event.target.files?.[0];
                    event.target.value = "";
                    if (file) sendVoice(file);
                  }} />}
                {micSupported ? (
                  <Tooltip
                    className="tooltip-wrap"
                    tipClassName="ui-tip-wrap"
                    focusable={false}
                    content={
                      <TipContent
                        title={recording ? t("voice.stopRecording") : inputLabel}
                        note={recording ? t("voice.stopRecordingNote") : inputNote}
                      />
                    }
                  >
                    <button
                      type="button"
                      className="mic-btn"
                      data-recording={recording ? "true" : "false"}
                      onClick={toggleRecord}
                      disabled={transcribing}
                      aria-label={recording ? t("voice.stopRecording") : inputLabel}
                    >
                      {recording ? <Icon name="square" size={14} /> : <Icon name="mic" size={16} />}
                    </button>
                  </Tooltip>
                ) : null}
                <Tooltip
                  className="tooltip-wrap"
                  tipClassName="ui-tip-wrap"
                  focusable={false}
                    content={
                      <TipContent
                        title={generating ? t("composer.stop") : t("composer.send")}
                        subtitle={generating ? t("composer.stopSubtitle") : t("composer.sendSubtitle")}
                        note={
                          generating
                            ? t("composer.stopNote")
                            : softKeyboard
                            ? t("composer.mobileSendNote")
                            : t("composer.keyboardSendNote")
                        }
                      />
                    }
                  >
                    <button
                      type="button"
                      id="send"
                      className="send-btn"
                      data-mode={generating ? "stop" : "send"}
                      onClick={generating ? onStop : () => submit()}
                      disabled={generating ? typeof onStop !== "function" : sendBlocked || !value.trim()}
                      aria-label={generating ? t("composer.stopAria") : t("composer.send")}
                    >
                      <span className="send-ico" aria-hidden="true">
                        <Icon name={generating ? "square" : "arrow-up"} size={generating ? 13 : 17} strokeWidth={2} />
                      </span>
                    </button>
                </Tooltip>
              </div>
            </div>
          </div>
          <div id="status">
            <div>{compaction ? <CompactProgress value={compaction} /> :
              status ? <><span className="pulse" />{status}</> : null}</div>
            {!isMini && <ContextRing context={contextUsage} modelWindow={modelWindow} />}
          </div>
        </div>
        {vis.tokenCards ? <RunUsage run={runUsage} /> : null}
      </div>
    </footer>
  );
}
