import { useState } from "react";
import Tooltip, { TipContent } from "./Tooltip.jsx";
import WorldDetailModal from "./WorldDetailModal.jsx";
import Icon from "./Icon.jsx";
import { ZoomableImage } from "./ImagePreview.jsx";
import NpcTooltip from "./NpcTooltip.jsx";
import RegenerateButton from "./RegenerateButton.jsx";
import { sceneVisualKey } from "../sceneVisualKey.js";
import { useTranslation } from "react-i18next";

// The right-side scene panel (UI_REDESIGN_TZ §Игра). It replaces the old inline
// WorldHud and regroups the live game state into three sections — СЦЕНА (title +
// date/time + location), РЯДОМ (present NPCs), ГЕРОЙ (name + hp + «Лист
// персонажа» + «Сохранить в библиотеку»). The save-hero flow (moved here from the
// «мир» card) and the scene/character detail modals are reused verbatim.

function txt(value) {
  return typeof value === "string" ? value.trim() : "";
}

function arr(value) {
  return Array.isArray(value) ? value : [];
}

function npcName(n, fallback) {
  return txt(n?.label) || txt(n?.name) || txt(n?.public_label) || txt(n?.id) || fallback;
}

function npcColor(n) {
  return txt(n?.color) || "var(--entity-unknown)";
}

export default function ScenePanel({
  time,
  scene,
  narrativeSheet,
  narrativeFacts = [],
  playerCharacter,
  npcs = [],
  statusLabels = {},
  charRef = null,
  characters = [],
  canSaveCharacter = false,
  onSaveCharacter,
  onRegenerate,
  onIllustrateMoment,
  momentDisabled = false,
  basePortraitActions,
  children,
}) {
  const { t } = useTranslation("game");
  // `regen({kind, key})` is a click handler that draws that picture again, or
  // nothing when the host app offers no regeneration.
  const regen = typeof onRegenerate === "function" ? (body) => () => onRegenerate(body) : () => undefined;
  const sceneKey = sceneVisualKey(scene);
  // `detail` = which read-only modal is open: "scene" | "character".
  const [detail, setDetail] = useState(null);
  // Save-hero control state: null (idle), true (choice row open), "busy" (in flight).
  const [saveState, setSaveState] = useState(null);
  // Узкие экраны: панель свёрнута в одну строку-саммари; тап раскрывает.
  // На десктопе саммари скрыта CSS'ом и состояние ни на что не влияет.
  const [expanded, setExpanded] = useState(false);

  const dateLabel =
    txt(time?.current_date_label)
    || (time?.day_number ? t("scenePanel.day", { count: time.day_number }) : "");
  const timeOfDay = txt(time?.time_of_day);
  const calendar = txt(time?.calendar_name);
  const sceneTitle = txt(scene?.title);
  const pcName = txt(playerCharacter?.name);
  const sceneFacts = narrativeFacts.filter(f => f.subject !== "player");

  const sceneClickable = !!(sceneTitle || txt(scene?.description) || sceneFacts.length);
  const pcClickable = !!playerCharacter && !!pcName;

  // Present NPCs: the roster entries whose id is in scene.present_npcs.
  const presentIds = new Set(arr(scene?.present_npcs).map((id) => String(id)));
  const present = arr(npcs).filter((n) => n && presentIds.has(String(n.id)));

  const hp = playerCharacter?.hp && typeof playerCharacter.hp === "object" ? playerCharacter.hp : null;
  const hpText = hp
    ? [hp.current, hp.max].filter((x) => x != null && String(x).trim() !== "").join(" / ")
    : "";

  // §К1.5: "update the source" is offered only when char_ref resolves to a
  // character still present in the loaded library; otherwise only "save as new".
  const sourceId = charRef && charRef.id != null ? String(charRef.id) : "";
  const source =
    sourceId && Array.isArray(characters)
      ? characters.find((c) => c != null && String(c.id) === sourceId) || null
      : null;
  const sourceTitle = txt(source?.title) || txt(source?.preview) || pcName
    || t("scenePanel.sourceFallback");
  const saveBusy = saveState === "busy";

  const runSave = async (characterId) => {
    if (saveBusy || !onSaveCharacter) return;
    setSaveState("busy");
    try {
      await onSaveCharacter(characterId);
    } finally {
      // The transcript notice reports the result; collapse the control either way.
      setSaveState(null);
    }
  };

  const nothingToShow = !dateLabel && !timeOfDay && !sceneClickable && !pcName && present.length === 0 && !scene?.creatures?.length;
  if (nothingToShow && !canSaveCharacter && !children) return null;

  return (
    <>
      <aside className={"scene-panel" + (expanded ? " is-open" : "")} aria-label={t("scenePanel.stateAria")}>
        <button
          type="button"
          className="scene-panel-summary"
          onClick={() => setExpanded((v) => !v)}
          aria-expanded={expanded}
          aria-label={expanded ? t("scenePanel.collapseAria") : t("scenePanel.expandAria")}
        >
          <Icon name="pin" size={13} />
          <span className="scene-summary-main">{sceneTitle || t("scene.title")}</span>
          {timeOfDay && <span className="scene-summary-meta">{timeOfDay}</span>}
          {pcName && (
            <span className="scene-summary-meta">
              {pcName}
              {hpText ? ` · ${hpText}` : ""}
            </span>
          )}
          <Icon name={expanded ? "chevron-up" : "chevron-down"} size={14} className="scene-summary-caret" />
        </button>
        <section className="scene-group">
          {txt(scene?.image_url) && (
            <>
              <ZoomableImage
                className="scene-location-art"
                src={scene.image_url}
                alt={sceneTitle || t("scenePanel.locationTitle")}
                title={sceneTitle || t("scenePanel.locationTitle")}
                onRegenerate={scene.base_image_url ? undefined : regen({ kind: "location", key: sceneKey })}
                regenerateLabel={t("scenePanel.regenerateLocation")}
                hostClassName="scene-art-host"
              />
              {onIllustrateMoment && (
                <RegenerateButton
                  className="scene-moment-btn"
                  icon="image"
                  showLabel
                  label={t("scenePanel.illustrateMoment")}
                  title={t("scenePanel.illustrateMomentHint")}
                  disabled={momentDisabled}
                  onRegenerate={() => onIllustrateMoment(sceneKey, scene.scene_id || "")}
                />
              )}
            </>
          )}
          <div className="scene-location">
            <Icon name="pin" size={16} />
            <span className="visually-hidden-input">{t("scenePanel.location")}</span>
            {sceneClickable ? (
              <Tooltip
                className="tooltip-block"
                tipClassName="ui-tip-wrap"
                focusable={false}
                content={
                  <TipContent
                    title={t("scenePanel.locationTitle")}
                    subtitle={sceneTitle || t("scenePanel.currentScene")}
                    note={t("scenePanel.locationNote")}
                  />
                }
              >
                <button type="button" className="scene-link" onClick={() => setDetail("scene")}>
                  {sceneTitle || t("scenePanel.currentScene")}
                </button>
              </Tooltip>
            ) : (
              <b>{sceneTitle || "—"}</b>
            )}
          </div>
          {(calendar || dateLabel || timeOfDay) && (
            <div className="scene-time">{[calendar, dateLabel, timeOfDay].filter(Boolean).join(" · ")}</div>
          )}
        </section>

        {(present.length > 0 || !scene?.creatures?.length) && <section className="scene-group scene-nearby">
          {present.length > 0 && <div className="scene-group-kicker">{t("scenePanel.nearby")}</div>}
          {present.length > 0 ? (
            <div className="scene-npcs">
              {present.map((n) => (
                <div className="scene-npc" key={n.id || npcName(n, t("scene.characterFallback"))}>
                  {txt(n?.portrait_url) ? (
                    <ZoomableImage
                      className="scene-npc-portrait"
                      src={n.portrait_url}
                      alt={npcName(n, t("scene.characterFallback"))}
                      title={npcName(n, t("scene.characterFallback"))}
                      loading="lazy"
                    />
                  ) : (
                    <span className="dot" style={{ "--c": npcColor(n) }} />
                  )}
                  <NpcTooltip npc={n} label={npcName(n, t("scene.characterFallback"))}>
                    <b style={{ color: npcColor(n) }}>{npcName(n, t("scene.characterFallback"))}</b>
                  </NpcTooltip>
                  {txt(n?.portrait_url) && (
                    <RegenerateButton
                      className="regen-btn--inline"
                      size={12}
                      label={t("scenePanel.regeneratePortrait", {
                        name: npcName(n, t("scene.characterFallback")),
                      })}
                      onRegenerate={regen({ kind: "portrait", key: String(n.id) })}
                    />
                  )}
                </div>
              ))}
            </div>
          ) : (
            <p className="scene-empty">{t("scenePanel.nobodyNearby")}</p>
          )}
        </section>}

        {scene?.creatures?.length > 0 && <section className="scene-group">
          <div className="scene-group-kicker">{t("narrative:creatures")}</div>
          {scene.creatures.map(c => <details key={c.id}><summary>{c.name}</summary>
            {c.image && <ZoomableImage className="scene-creature-portrait" src={c.image} alt={c.name} title={c.name} />}
            {c.image_pending && <small>{t("bestiary:portraitPending")}</small>}
            {c.size && <p>{t("bestiary:size")} · {t("bestiary:sizes." + c.size)}</p>}
            <p>{c.description}</p>{c.condition && <p>{c.condition}</p>}
          </details>)}
        </section>}

        {(pcName || canSaveCharacter) && (
          <section className="scene-group">
            {txt(playerCharacter?.portrait_url) && (
              <ZoomableImage
                className="scene-hero-portrait"
                src={playerCharacter.portrait_url}
                alt={pcName || t("scene.characterFallback")}
                title={pcName || t("scene.characterFallback")}
                onRegenerate={regen({ kind: "portrait", key: "player" })}
                regenerateLabel={t("scenePanel.regeneratePortrait", {
                  name: pcName || t("scene.characterFallback"),
                })}
                hostClassName="scene-hero-host"
              />
            )}
            <div className="scene-hero">
              {!txt(playerCharacter?.portrait_url) && (
                <span className="scene-initial" aria-hidden="true">
                  {pcName ? Array.from(pcName)[0] : <Icon name="user" size={16} />}
                </span>
              )}
              <div className="scene-identity">
                {pcClickable && (
                  <button type="button" className="scene-link" onClick={() => setDetail("character")}>{pcName}</button>
                )}
                <div className="scene-group-kicker">{t("scenePanel.hero")}</div>
              </div>
              {hpText && <b>{hpText} {t("scenePanel.hp")}</b>}
            </div>
            {Number.isFinite(hp?.current) && hp.max > 0 && (
              <progress className="scene-health" max={hp.max} value={hp.current} aria-label={t("scenePanel.hp")} />
            )}
            <div className="scene-hero-actions">
              {pcClickable && (
                <button
                  type="button"
                  className="btn small scene-hero-btn"
                  onClick={() => setDetail("character")}
                >
                  {t("scenePanel.characterSheet")} <Icon name="chevron-right" size={14} />
                </button>
              )}
              {canSaveCharacter &&
                (saveState === true ? (
                  <div className="scene-save-choice">
                    <button
                      type="button"
                      className="btn small scene-hero-btn"
                      onClick={() => runSave(sourceId)}
                      disabled={saveBusy}
                      title={t("scenePanel.overwriteTitle", { title: sourceTitle })}
                    >
                      {t("scenePanel.updateSource", { title: sourceTitle })}
                    </button>
                    <button
                      type="button"
                      className="btn small scene-hero-btn"
                      onClick={() => runSave("")}
                      disabled={saveBusy}
                    >
                      {t("scenePanel.saveAsNew")}
                    </button>
                    <button
                      type="button"
                      className="btn small scene-save-cancel"
                      onClick={() => setSaveState(null)}
                      disabled={saveBusy}
                    >
                      {t("actions.cancel")}
                    </button>
                  </div>
                ) : source ? (
                  <button
                    type="button"
                    className="btn small scene-hero-btn"
                    onClick={() => setSaveState(true)}
                    disabled={saveBusy}
                  >
                    {saveBusy ? t("scenePanel.saving") : t("scenePanel.saveToLibrary")} <Icon name="download" size={14} />
                  </button>
                ) : (
                  <button
                    type="button"
                    className="btn small scene-hero-btn"
                    onClick={() => runSave("")}
                    disabled={saveBusy}
                  >
                    {saveBusy ? t("scenePanel.saving") : t("scenePanel.saveToLibrary")} <Icon name="download" size={14} />
                  </button>
                ))}
            </div>
          </section>
        )}
        {children}
      </aside>

      {detail && (
        <WorldDetailModal
          kind={detail}
          scene={scene}
          sceneFacts={sceneFacts}
          narrativeSheet={narrativeSheet}
          playerCharacter={playerCharacter}
          npcs={npcs}
          statusLabels={statusLabels}
          onRegenerate={onRegenerate}
          basePortraitActions={basePortraitActions}
          onClose={() => setDetail(null)}
        />
      )}
    </>
  );
}
