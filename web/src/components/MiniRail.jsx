import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { windowAction } from "../mini.js";
import Icon from "./Icon.jsx";
import Modal from "./Modal.jsx";
import { Inventory } from "./ScenePanel.jsx";
import WorldDetailModal from "./WorldDetailModal.jsx";

function Control({ label, icon, onClick, disabled, children }) {
  return (
    <button type="button" className="icon-btn" title={label} aria-label={label}
      disabled={disabled} onClick={onClick}>
      {children || <Icon name={icon} size={19} />}
    </button>
  );
}

export function MiniWindowButtons() {
  const { t } = useTranslation("common");
  const [wide, setWide] = useState(() => window.matchMedia("(min-width: 620px)").matches);
  useEffect(() => {
    const query = window.matchMedia("(min-width: 620px)");
    const resize = () => setWide(query.matches);
    query.addEventListener("change", resize);
    return () => query.removeEventListener("change", resize);
  }, []);
  if (!window.__TAURI__) return null;
  return <div className="mini-window">
    <Control label={t("mini.hide")} icon="minus" onClick={() => windowAction("hide")} />
    <Control label={t(wide ? "mini.restore" : "mini.expand")} icon={wide ? "shrink" : "expand"}
      onClick={() => windowAction("resize")} />
  </div>;
}

export default function MiniRail({
  panel, setPanel, onChats, onSettings, children, indicators, playerCharacter, narrativeSheet, scene, ...detail
}) {
  const { t } = useTranslation("game");
  const hero = playerCharacter || narrativeSheet;
  const hp = hero?.hp;
  const [failed, setFailed] = useState("");
  const portrait = hero?.portrait_url;
  const inventory = t("studio:worldDetail.character.inventory");
  useEffect(() => {
    if (panel !== "bag") return;
    const close = event => {
      if (event.key === "Escape" && !event.defaultPrevented) setPanel(null);
    };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [panel, setPanel]);

  return <>
    <aside className="mini-rail" aria-label={t("scenePanel.stateAria")}>
      <Control label={hero?.name || t("scenePanel.characterSheet")} disabled={!hero} icon="user"
        onClick={() => setPanel("character")}>
        {portrait && portrait !== failed
          ? <img src={portrait} alt="" onError={() => setFailed(portrait)} />
          : Array.from(hero?.name || "")[0]}
      </Control>
      {Number.isFinite(hp?.current) && hp.max > 0 && (
        <div className="mini-health" title={hp.current + " / " + hp.max}>
          <progress className="scene-health" aria-label={t("scenePanel.hp")} value={hp.current} max={hp.max} />
          {hp.current}
        </div>
      )}
      <hr />
      <Control icon="bag" label={inventory} onClick={() => setPanel("bag")} disabled={!hero} />
      {children}
      <Control icon="users" label={t("scenePanel.nearby")} onClick={() => setPanel("scene")} disabled={!scene} />
      <div className="mini-spacer" onMouseDown={event => {
        if (event.button === 0) windowAction("drag");
      }} />
      {indicators}
      <Control icon="clock" label={t("history.gamesAria")} onClick={onChats} />
      <Control icon="sliders" label={t("settings:title")} onClick={onSettings} />
    </aside>
    {panel === "bag" ? (
      <Modal title={inventory} className="mini-bag" onClose={() => setPanel(null)}>
        <Inventory inventory={hero?.inventory ?? narrativeSheet?.inventory}
          goods={hero?.goods} wallet={hero?.wallet ?? narrativeSheet?.wallet} />
      </Modal>
    ) : panel && (
      <WorldDetailModal kind={panel} playerCharacter={playerCharacter} narrativeSheet={narrativeSheet}
        scene={scene} {...detail} onClose={() => setPanel(null)} />
    )}
  </>;
}
