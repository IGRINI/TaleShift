import { useTranslation } from "react-i18next";
import { setSceneTransparency, useSceneTransparency } from "../interfaceSettings.js";

export function SceneBackground({ url }) {
  const transparency = useSceneTransparency();
  return (
    <div className="scene-background" aria-hidden="true">
      <img src={url} alt="" decoding="async" style={{ opacity: (100 - transparency) / 100 }} />
    </div>
  );
}

export function SceneTransparencyControl() {
  const { t } = useTranslation("game");
  const value = useSceneTransparency();
  return (
    <label className="scene-transparency">
      {t("context.sceneTransparency")}
      <span aria-hidden="true">{value}%</span>
      <input type="range" min="0" max="100" value={value} aria-valuetext={`${value}%`}
        onChange={event => setSceneTransparency(event.target.valueAsNumber)} />
    </label>
  );
}
