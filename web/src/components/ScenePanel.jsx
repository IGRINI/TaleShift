import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { sceneVisualKey } from "../sceneVisualKey.js";
import { sceneInventory } from "../sceneInventory.js";
import CoinBalance from "./CoinBalance.jsx";
import { GoodDetails, MaterialCatalog } from "./Goods.jsx";
import { movementLabel } from "../movement.js";
import Icon from "./Icon.jsx";
import { ZoomableImage } from "./ImagePreview.jsx";
import NpcTooltip from "./NpcTooltip.jsx";
import RegenerateButton from "./RegenerateButton.jsx";
import Tooltip, { TipContent } from "./Tooltip.jsx";
import WorldDetailModal from "./WorldDetailModal.jsx";
import "./scene-panel.css";
import "./portrait-tablet.css";

function txt(value) {
  return typeof value === "string" ? value.trim() : "";
}

function arr(value) {
  return Array.isArray(value) ? value : [];
}

function Portrait({ src, name, hero, creature, regenerate }) {
  const { t } = useTranslation("game");
  const [failed, setFailed] = useState("");
  const className = hero ? "scene-hero-portrait" : "scene-npc-portrait";
  return (
    <div className={hero ? "scene-hero-host" : "scene-avatar"} onErrorCapture={() => setFailed(src)}>
      {src && failed !== src ? (
        <ZoomableImage portrait={!creature} src={src} className={className} title={name} alt={name} loading={hero ? "eager" : "lazy"} />
      ) : (
        <span className="scene-initial" aria-hidden="true">
          {creature ? <Icon name="paw" size={18} /> : Array.from(name)[0]}
        </span>
      )}
      {src && regenerate && (
        <RegenerateButton
          className="regen-btn--corner"
          size={hero ? 13 : 11}
          label={t("scenePanel.regeneratePortrait", { name })}
          onRegenerate={regenerate}
        />
      )}
    </div>
  );
}

function Wallet({ wallet, money }) {
  const { t } = useTranslation("game");
  const title = t("scenePanel.money");
  if (wallet) return <CoinBalance className="scene-wallet" wallet={wallet} showAll />;
  return (
    <Tooltip pinnable className="scene-wallet" tipClassName="ui-tip-wrap" content={
      <TipContent title={title} subtitle={money.join(" · ") || t("scenePanel.noAmount")} />
    }>
      <Icon name="coins" size={15} />
      <span className="visually-hidden-input">{title}</span>
      <span className="scene-balance">{money.join(" · ") || "—"}</span>
      {money.length > 1 && <Icon name="chevron-down" size={12} />}
    </Tooltip>
  );
}

export function Inventory({ inventory, wallet, goods, inventoryRef }) {
  const { t } = useTranslation("game");
  const { items, money } = sceneInventory(inventory, wallet);
  const known = new Map((goods || []).map(good => [good.name, good]));
  return (
    <details ref={inventoryRef} className="scene-inventory" open>
      <summary>
        <Icon name="bag" size={15} />
        {t("studio:worldDetail.character.inventory")}
        <span>{items.length}</span>
        <Icon name="chevron-down" size={14} />
      </summary>
      <Wallet wallet={wallet} money={money} />
      <MaterialCatalog />
      {items.length ? (
        <ul>
          {items.map(({ name, description }, index) => {
            const good = known.get(name);
            return (
              <li key={name + index}>
                {description || good ? (
                  <details>
                    <summary>
                      {name}{good?.ammunition && ` × ${good.spec.quantity}`}
                      <Icon name="chevron-down" size={13} />
                    </summary>
                    {description && <p>{description}</p>}
                    <GoodDetails good={good} />
                  </details>
                ) : name}
              </li>
            );
          })}
        </ul>
      ) : <p>{t("scenePanel.noItems")}</p>}
    </details>
  );
}

function MovementPicker({ movement, disabled }) {
  const { t } = useTranslation("atlas");
  return <label className="scene-movement">
    <Icon name="walk" size={16} />
    <select value={movement.selected.id} disabled={disabled} aria-label={t("travel.method")}
      title={movementLabel(t, movement.selected)} onChange={event => movement.select(event.target.value)}>
      {movement.options.map(mode => <option key={mode.id} value={mode.id}>{movementLabel(t, mode)}</option>)}
    </select>
    <Icon name="chevron-down" size={14} />
  </label>;
}

function HeroCard({ movement, movementDisabled, character, name, hpText, onOpen, saveCharacterControl, onRegenerate }) {
  const { t } = useTranslation("game");
  const hp = character?.hp;
  const role = [
    txt(character?.class_role),
    character?.level != null && t("studio:worldDetail.character.levelShort", { level: character.level }),
  ].filter(Boolean).join(" · ");
  const condition = txt(character?.condition);

  return (
    <section className="scene-group scene-hero">
      <div className="scene-cover">
        <Portrait hero src={txt(character?.portrait_url)} name={name}
          regenerate={onRegenerate && (() => onRegenerate({ kind: "portrait", key: "player" }))} />
        <div className="scene-identity">
          <button type="button" className="scene-link" onClick={onOpen} title={name}>{name}</button>
          <div className="scene-meta">
            {role && <span title={role}>{role}</span>}
            {hpText ? (
              <b><Icon name="shield" size={13} />{hpText} {t("scenePanel.hp")}</b>
            ) : condition && (
              <b title={condition}><Icon name="alert" size={13} /><span>{condition}</span></b>
            )}
          </div>
        </div>
      </div>
      {Number.isFinite(hp?.current) && hp.max > 0 && (
        <progress className="scene-health" max={hp.max} value={hp.current} aria-label={t("scenePanel.hp")} />
      )}
      <div className="scene-hero-actions">
        <button type="button" className="scene-hero-btn" onClick={onOpen} aria-haspopup="dialog">
          {t("scenePanel.characterSheet")} <Icon name="chevron-right" size={14} />
        </button>
        {saveCharacterControl}
      </div>
      {movement && <MovementPicker movement={movement} disabled={movementDisabled} />}
    </section>
  );
}

function Nearby({ present, creatures, onRegenerate }) {
  const { t } = useTranslation("game");
  if (!(present.length || creatures.length)) return <p className="scene-empty">{t("scenePanel.nobodyNearby")}</p>;

  return (
    <section className="scene-group scene-nearby">
      <h3 className="scene-group-kicker">{t("scenePanel.nearby")}</h3>
      <div className="scene-npcs">
        {present.map(npc => {
          const name = txt(npc.label) || txt(npc.name) || txt(npc.public_label) || txt(npc.id) || t("scene.characterFallback");
          return (
            <div className="scene-npc" key={npc.id || name}>
              <Portrait src={txt(npc.portrait_url)} name={name}
                regenerate={onRegenerate && (() => onRegenerate({ kind: "portrait", key: String(npc.id) }))} />
              <NpcTooltip npc={npc} label={name} className="scene-name">{name}</NpcTooltip>
            </div>
          );
        })}
        {creatures.map(creature => (
          <div className="scene-npc" key={creature.id}>
            <Portrait creature src={txt(creature.image)} name={creature.name} />
            <Tooltip pinnable className="scene-name" tipClassName="ui-tip-wrap" content={
              <TipContent title={creature.name} subtitle={t("narrative:creatures")}
                rows={[
                  [t("bestiary:size"), creature.size && t("bestiary:sizes." + creature.size)],
                  [t("scene.fields.condition"), creature.condition],
                ]}
                note={[creature.description, creature.image_pending && t("bestiary:portraitPending")].filter(Boolean).join(" ")}
              />
            }>
              {creature.name}
            </Tooltip>
          </div>
        ))}
      </div>
    </section>
  );
}

export default function ScenePanel({
  miniContext,
  time,
  mapAvailable,
  onOpenMap,
  scene,
  narrativeSheet,
  narrativeFacts = [],
  movement, movementDisabled,
  playerCharacter,
  npcs = [],
  statusLabels = {},
  saveCharacterControl,
  onRegenerate,
  onIllustrateMoment,
  momentDisabled = false,
  onEquipmentTurn,
  basePortraitActions,
  children,
}) {
  const { t } = useTranslation("game");
  const [detail, setDetail] = useState(null);
  const [expanded, setExpanded] = useState(false);
  const inventoryRef = useRef(null);

  function showInventory() {
    setExpanded(true);
    requestAnimationFrame(() => {
      const inventory = inventoryRef.current;
      if (!inventory) return;
      inventory.open = true;
      inventory.querySelector("summary").focus({ preventScroll: true });
      inventory.scrollIntoView({ block: "start" });
    });
  }

  const dateLabel = txt(time?.current_date_label) || (time?.day_number ? t("scenePanel.day", { count: time.day_number }) : "");
  const timeOfDay = txt(time?.time_of_day);
  const date = [txt(time?.calendar_name), dateLabel, timeOfDay].filter(Boolean).join(" · ");
  const sceneTitle = txt(scene?.title);
  const pcName = txt(playerCharacter?.name);
  const sceneFacts = narrativeFacts.filter(f => f.subject !== "player");
  const presentIds = new Set(arr(scene?.present_npcs).map(String));
  const present = arr(npcs).filter(n => n && presentIds.has(String(n.id)));
  const creatures = arr(scene?.creatures);
  const sceneClickable = !!(sceneTitle || txt(scene?.description) || scene?.image_url || sceneFacts.length ||
    present.length || scene?.items?.length || scene?.exits?.length);
  const hp = playerCharacter?.hp;
  const hpText = [hp?.current, hp?.max].filter(x => x != null && String(x).trim()).join(" / ");
  if (!date && !sceneClickable && !pcName && !creatures.length && !saveCharacterControl && !children && !miniContext) return null;

  return (
    <>
      <aside className={"scene-panel" + (expanded ? " is-open" : "")} aria-label={t("scenePanel.stateAria")}>
        <button type="button" className="scene-panel-summary" onClick={() => setExpanded(v => !v)}
          aria-expanded={expanded} aria-label={expanded ? t("scenePanel.collapseAria") : t("scenePanel.expandAria")}>
          <Icon name={expanded ? "arrow-left" : "pin"} size={13} />
          <span className="scene-summary-main">{expanded ? t("scenePanel.back") : sceneTitle || t("scene.title")}</span>
          {!expanded && timeOfDay && <span className="scene-summary-meta">{miniContext && <Icon name="moon" size={14} />}{timeOfDay}</span>}
          {!miniContext && pcName && <span className="scene-summary-meta">{pcName}{hpText && " · " + hpText}</span>}
          <Icon name={expanded ? "chevron-up" : "chevron-down"} size={14} className="scene-summary-caret" />
        </button>
        <div className="scene-content">
          {miniContext}
          {(pcName || saveCharacterControl) && (
            <HeroCard movement={movement} movementDisabled={movementDisabled} character={playerCharacter} name={pcName || t("scene.characterFallback")} hpText={hpText}
              onOpen={() => setDetail("character")} onRegenerate={onRegenerate} saveCharacterControl={saveCharacterControl} />
          )}
          {(sceneClickable || date) && (
            <section className="scene-group scene-location">
              <Tooltip className="tooltip-block" tipClassName="ui-tip-wrap" focusable={false} disabled={!sceneClickable}
                content={<TipContent title={t("scenePanel.locationTitle")} subtitle={sceneTitle || t("scenePanel.currentScene")}
                  note={t("scenePanel.locationNote")} />}>
                <button type="button" className="scene-link" disabled={!sceneClickable}
                  aria-haspopup="dialog" onClick={() => setDetail("scene")}>
                  <Icon name="pin" size={16} />
                  <span>
                    <span className="visually-hidden-input">{t("scenePanel.location")}</span>
                    {sceneTitle || t("scenePanel.currentScene")}
                    {date && <small className="scene-time">{date}</small>}
                  </span>
                  {sceneClickable && <Icon name="chevron-right" size={14} />}
                </button>
              </Tooltip>
              {txt(scene?.image_url) && onIllustrateMoment && (
                <RegenerateButton className="scene-moment-btn" icon="image" size={16}
                  label={t("scenePanel.illustrateMoment")} title={t("scenePanel.illustrateMomentHint")}
                  disabled={momentDisabled} onRegenerate={() => onIllustrateMoment(sceneVisualKey(scene), scene.scene_id || "")} />
              )}
            </section>
          )}
          <Nearby present={present} creatures={creatures} onRegenerate={onRegenerate} />
          {(children || playerCharacter) && (
            <div className="scene-log">
              {children}
              <button type="button" className="tablet-action" disabled={!mapAvailable} onClick={onOpenMap}>
                <Icon name="map" size={21} />{t("locationMap.title")}
              </button>
              <button type="button" className="tablet-action" disabled={!playerCharacter} onClick={() => setDetail("character")}>
                <Icon name="user" size={21} />{t("scenePanel.characterSheet")}
              </button>
              <button type="button" className="tablet-action" disabled={!playerCharacter} onClick={showInventory}>
                <Icon name="bag" size={21} />{t("studio:worldDetail.character.inventory")}
              </button>
              {playerCharacter && <Inventory inventoryRef={inventoryRef} inventory={playerCharacter.inventory ?? narrativeSheet?.inventory} goods={playerCharacter.goods} wallet={playerCharacter.wallet ?? narrativeSheet?.wallet} />}
            </div>
          )}
        </div>
      </aside>

      {detail && (
        <WorldDetailModal
          kind={detail}
          onEquipmentTurn={onEquipmentTurn && (intent => {
            setExpanded(false);
            onEquipmentTurn(intent);
          })}
          scene={scene}
          sceneFacts={sceneFacts}
          narrativeSheet={narrativeSheet}
          playerCharacter={playerCharacter}
          npcs={npcs}
          statusLabels={statusLabels}
          onRegenerate={onRegenerate}
          basePortraitActions={basePortraitActions}
          saveCharacterControl={saveCharacterControl}
          onClose={() => setDetail(null)}
        />
      )}
    </>
  );
}
