import CharacterSheet from "./CharacterSheet.jsx";
import { createPortal } from "react-dom";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ZoomableImage } from "./ImagePreview.jsx";
import CharacterReference from "./CharacterReference.jsx";
import Modal from "./Modal.jsx";
import NpcTooltip from "./NpcTooltip.jsx";
import OffscreenNpcs from "./OffscreenNpcs.jsx";
import { offscreenGroups } from "./offscreenNpcs.js";
import RegenerateButton from "./RegenerateButton.jsx";
import { sceneVisualKey } from "../sceneVisualKey.js";

// Player-facing detail modal for the world HUD: shows either the current
// location (scene) or the player's own character sheet. All data comes from
// the public state payload (scene_export / player_character_export).

function txt(v) {
  if (v == null) return "";
  if (typeof v === "string") return v.trim();
  return String(v);
}
function arr(v) {
  return Array.isArray(v) ? v : [];
}
function Section({ title, when = true, tone, children }) {
  if (!when) return null;
  return (
    <section className={"wd-section" + (tone ? " tone-" + tone : "")}>
      <h4>{title}</h4>
      {children}
    </section>
  );
}

function npcName(n, t) {
  return n?.label || n?.name || n?.public_label || n?.id || t("worldDetail.location.character");
}
function npcColor(n) {
  return n?.color || "var(--entity-unknown)";
}
function npcHint(n) {
  return [n?.role, n?.physical_type, n?.current_appearance, ...Object.values(n?.equipment_slots || {}), n?.distinctive_features, n?.condition].filter(Boolean).join(" · ");
}

function LocationArt({ scene, onRegenerate }) {
  const { t } = useTranslation("game");
  const [base, setBase] = useState(false);
  const hasMoment = scene.base_image_url && scene.base_image_url !== scene.image_url;
  const title = txt(scene.title) || t("scenePanel.locationTitle");
  return (
    <>
      {hasMoment && (
        <div className="wd-art-choice">
          <button type="button" className="btn small" aria-pressed={!base} onClick={() => setBase(false)}>
            {t("scenePanel.showMoment")}
          </button>
          <button type="button" className="btn small" aria-pressed={base} onClick={() => setBase(true)}>
            {t("scenePanel.showLocation")}
          </button>
        </div>
      )}
      <ZoomableImage
        className="wd-location-art"
        src={hasMoment && base ? scene.base_image_url : scene.image_url}
        alt={title}
        title={title}
        onRegenerate={hasMoment && !base ? undefined : onRegenerate}
        regenerateLabel={t("scenePanel.regenerateLocation")}
      />
    </>
  );
}

function LocationDetail({ scene, sceneFacts, npcs, statusLabels, onRegenerate }) {
  const { t } = useTranslation("studio");
  const regen = typeof onRegenerate === "function" ? (body) => () => onRegenerate(body) : () => undefined;
  const description = txt(scene?.description);
  const roster = arr(npcs);
  const presentIds = new Set(arr(scene?.present_npcs));
  const present = roster.filter((n) => presentIds.has(n.id));
  const offscreen = offscreenGroups(scene, roster);
  const exits = arr(scene?.exits).filter((e) => e && e.visible !== false);
  const items = arr(scene?.items).filter((it) => it && it.visible !== false);
  const statusText = (s) => {
    const fallback = (statusLabels && statusLabels[s]) || s || t("worldDetail.location.unknown");
    return s ? t(`worldDetail.whereaboutsStatus.${s}`, { defaultValue: fallback }) : fallback;
  };

  const empty = !description && !present.length && !offscreen.length && !exits.length && !items.length && !sceneFacts.length;

  return (
    <div className="wd">
      {txt(scene?.image_url) && (
        <LocationArt
          key={scene.image_url}
          scene={scene}
          onRegenerate={regen({ kind: "location", key: sceneVisualKey(scene) })}
        />
      )}
      {description && <p className="wd-desc">{description}</p>}

      <Section title={t("worldDetail.location.presentCharacters")} when={present.length > 0} tone="green">
        <div className="wd-npcs">
          {present.map((n) => (
            <div className="wd-npc" key={n.id || npcName(n, t)}>
              {txt(n?.portrait_url) ? (
                <ZoomableImage
                  portrait
                  className="wd-npc-portrait"
                  src={n.portrait_url}
                  alt={npcName(n, t)}
                  title={npcName(n, t)}
                  loading="lazy"
                />
              ) : (
                <span className="dot" style={{ "--c": npcColor(n) }} />
              )}
              <NpcTooltip npc={n} label={npcName(n, t)}>
                <b style={{ color: npcColor(n) }}>{npcName(n, t)}</b>
              </NpcTooltip>
              <CharacterReference character={n} />
              {npcHint(n) && <span className="wd-npc-hint">{npcHint(n)}</span>}
              {txt(n?.portrait_url) && (
                <RegenerateButton
                  className="regen-btn--inline"
                  size={12}
                  label={t("game:scenePanel.regeneratePortrait", { name: npcName(n, t) })}
                  onRegenerate={regen({ kind: "portrait", key: String(n.id) })}
                />
              )}
            </div>
          ))}
        </div>
      </Section>

      <Section title={t("worldDetail.location.offscreenCharacters")} when={offscreen.length > 0} tone="amber">
        <OffscreenNpcs groups={offscreen} className="wd-npcs">
          {(n, w) => {
            const place = txt(w.location_name) || txt(w.location_id) || t("worldDetail.location.placeUnknown");
            return (
              <div className="wd-npc" key={n.id || npcName(n, t)}>
                {txt(n?.portrait_url) ? (
                  <ZoomableImage
                    portrait
                    className="wd-npc-portrait"
                    src={n.portrait_url}
                    alt={npcName(n, t)}
                    title={npcName(n, t)}
                    loading="lazy"
                  />
                ) : (
                  <span className="dot" style={{ "--c": npcColor(n) }} />
                )}
                <NpcTooltip
                  npc={n}
                  label={npcName(n, t)}
                  status={statusText(w.status)}
                  place={place}
                >
                  <b style={{ color: npcColor(n) }}>{npcName(n, t)}</b>
                </NpcTooltip>
                <CharacterReference character={n} />
                <span className="wd-npc-hint">{statusText(w.status)} · {place}</span>
                {txt(n?.portrait_url) && (
                  <RegenerateButton
                    className="regen-btn--inline"
                    size={12}
                    label={t("game:scenePanel.regeneratePortrait", { name: npcName(n, t) })}
                    onRegenerate={regen({ kind: "portrait", key: String(n.id) })}
                  />
                )}
              </div>
            );
          }}
        </OffscreenNpcs>
      </Section>

      <Section title={t("worldDetail.location.exits")} when={exits.length > 0} tone="blue">
        <div className="wd-list2">
          {exits.map((e, i) => (
            <div className={"wd-item tone-" + (txt(e.blocked_by) ? "bad" : "blue")} key={e.exit_id || i}>
              <b>{txt(e.name) || t("worldDetail.location.exit")}</b>
              {txt(e.destination) && <span>→ {txt(e.destination)}</span>}
              {txt(e.blocked_by) && (
                <em className="wd-blocked">
                  {t("worldDetail.location.blocked", { reason: txt(e.blocked_by) })}
                </em>
              )}
            </div>
          ))}
        </div>
      </Section>

      <Section title={t("worldDetail.location.items")} when={items.length > 0} tone="green">
        <div className="wd-list2">
          {items.map((it, i) => (
            <div className="wd-item tone-green" key={it.item_id || i}>
              <b>{txt(it.name) || t("worldDetail.location.item")}</b>
              {txt(it.details) && <span>{txt(it.details)}</span>}
            </div>
          ))}
        </div>
      </Section>

      <Section title={t("narrative:facts")} when={sceneFacts.length > 0}>
        <ul className="wd-list wd-facts">
          {sceneFacts.map(f => <li key={f.subject + "/" + f.key}>{f.text}</li>)}
        </ul>
      </Section>

      {empty && <p className="wd-empty">{t("worldDetail.location.empty")}</p>}
    </div>
  );
}

export default function WorldDetailModal({
  kind,
  scene,
  sceneFacts = [],
  narrativeSheet,
  playerCharacter,
  npcs,
  statusLabels,
  onClose,
  onRegenerate,
  basePortraitActions,
  saveCharacterControl,
  onEquipmentTurn,
  closeOnEscape = true,
  footer = null,
}) {
  const { t } = useTranslation("studio");
  // Standalone usages handle Escape here; embedded owners may keep control of
  // their own overlay stack by disabling this listener.
  useEffect(() => {
    if (!closeOnEscape) return undefined;
    const onKey = (e) => {
      if (e.key === "Escape" && !e.defaultPrevented) onClose?.();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [closeOnEscape, onClose]);

  if (kind === "scene") {
    return (
      <Modal
        title={txt(scene?.title) || t("worldDetail.location.title")}
        subtitle={t("worldDetail.location.title")}
        onClose={onClose}
        className="wd-modal"
        footer={footer}
      >
        <LocationDetail scene={scene} sceneFacts={sceneFacts} npcs={npcs} statusLabels={statusLabels} onRegenerate={onRegenerate} />
      </Modal>
    );
  }

  if (kind === "character") {
    return createPortal(
      <Modal
        title={t("game:scenePanel.characterSheet")}
        onClose={onClose}
        className="wd-modal wd-sheet"
        footer={footer}
      >
        <CharacterSheet
          pc={playerCharacter}
          onEquipmentTurn={onEquipmentTurn && (intent => {
            onClose?.();
            onEquipmentTurn(intent);
          })}
          saveCharacterControl={saveCharacterControl}
          narrativeSheet={narrativeSheet}
          onRegenerate={onRegenerate}
          basePortraitActions={basePortraitActions}
        />
      </Modal>,
      document.body
    );
  }

  return null;
}
