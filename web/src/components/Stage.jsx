import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { actorStyle, normalizeStage, shadowStyle } from "../stageLayout.js";
import { useImageViewerPortal } from "./ImagePreview.jsx";
import RegenerateButton from "./RegenerateButton.jsx";

// The location picture with its characters standing on it as cut-out sprites.
export function StageScene({ model, className = "" }) {
  return (
    <div className={["stage", className].filter(Boolean).join(" ")}>
      <img className="stage-bg" src={model.background} alt="" decoding="async" draggable={false} />
      {model.actors.map((actor) => (
        <span className="stage-shadow" key={`${actor.id}:shadow`} style={shadowStyle(actor)} />
      ))}
      {model.actors.map((actor) => (
        <img
          className="stage-actor"
          key={actor.id}
          src={actor.url}
          alt={actor.name}
          decoding="async"
          draggable={false}
          style={actorStyle(actor)}
        />
      ))}
    </div>
  );
}

// Stage with its quiet controls: draw the background again, draw one sprite
// again (the chips also show which outfit each character wears), rearrange.
export default function Stage({
  stage,
  title = "",
  onRegenerateBackground,
  onRegenerateActor,
  onRearrange,
}) {
  const { t } = useTranslation("game");
  const model = useMemo(() => normalizeStage(stage), [stage]);
  const label = title || t("stage.title");
  const { openViewer, viewer } = useImageViewerPortal(
    model?.background || "",
    label,
    label,
    model ? <StageScene model={model} className="stage--viewer" /> : null
  );
  if (!model) return null;

  return (
    <div className="stage-block">
      <span className="regen-host">
        <button
          type="button"
          className="zoomable-image stage-frame"
          onClick={openViewer}
          aria-label={label}
          title={model.note || label}
        >
          <StageScene model={model} />
        </button>
        <RegenerateButton
          className="regen-btn--corner"
          label={t("stage.regenerateBackground")}
          onRegenerate={onRegenerateBackground}
        />
      </span>
      {(onRegenerateActor || onRearrange) && (
        <div className="stage-tools">
          {model.actors.map((actor) => (
            <span className="stage-chip" key={actor.id}>
              <span className="stage-chip-name">{actor.name}</span>
              <span className="stage-chip-outfit">
                {actor.spriteLabel || (actor.spriteId && actor.spriteId !== "base" ? actor.spriteId : t("stage.baseOutfit"))}
              </span>
              <RegenerateButton
                className="regen-btn--chip"
                size={11}
                label={t("stage.regenerateSprite", { name: actor.name })}
                onRegenerate={onRegenerateActor ? () => onRegenerateActor(actor) : undefined}
              />
            </span>
          ))}
          <RegenerateButton
            className="regen-btn--chip stage-rearrange"
            icon="swap"
            size={12}
            label={t("stage.rearrange")}
            onRegenerate={onRearrange}
          />
        </div>
      )}
      {viewer}
    </div>
  );
}
