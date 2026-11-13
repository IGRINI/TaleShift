import { useId } from "react";
import { useTranslation } from "react-i18next";
import { IMAGE_STYLE_MAX_LENGTH, IMAGE_STYLE_PRESETS, presetForStyle } from "../imageStyles.js";

// The art style of every picture: a free text input with example styles to start
// from. An empty field leaves the look to the image model.
export default function ImageStyleField({ value, onChange, disabled = false }) {
  const { t } = useTranslation("settings");
  const inputId = useId();
  const current = typeof value === "string" ? value : "";
  const active = presetForStyle(current);

  return (
    <div className="field image-style-field">
      <label htmlFor={inputId} className="image-style-label">
        {t("general.imageStyle")}
      </label>
      <div className="image-style-body">
        <input
          id={inputId}
          type="text"
          value={current}
          maxLength={IMAGE_STYLE_MAX_LENGTH}
          placeholder={t("general.imageStylePlaceholder")}
          onChange={(event) => onChange(event.target.value)}
          disabled={disabled}
          spellCheck={false}
          autoComplete="off"
        />
        <div className="style-chips" role="group" aria-label={t("general.imageStyleExamples")}>
          {IMAGE_STYLE_PRESETS.map((preset) => (
            <button
              key={preset.id}
              type="button"
              className={"style-chip" + (active?.id === preset.id ? " is-active" : "")}
              onClick={() => onChange(preset.text)}
              disabled={disabled}
              title={preset.text}
              aria-pressed={active?.id === preset.id}
            >
              {t(`general.imageStylePresets.${preset.id}`)}
            </button>
          ))}
        </div>
        <small className="image-style-hint">{t("general.imageStyleHint")}</small>
      </div>
    </div>
  );
}
