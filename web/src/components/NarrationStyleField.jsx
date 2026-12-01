import { useId } from "react";
import { useTranslation } from "react-i18next";

export default function NarrationStyleField({ draft, settingsOptions, onChange }) {
  const { t } = useTranslation("settings");
  const selectId = useId();
  const hintId = `${selectId}-hint`;
  const styles = settingsOptions.narration_styles;
  if (!styles?.length) return null;

  const style = draft.narration_style || "none";
  const presetPrompt = settingsOptions.narration_style_prompts?.[style];

  return (
    <div className="field narration-style-field">
      <div className="narration-style-caption">
        <label htmlFor={selectId}>{t("narrationStyle.label")}</label>
        <small id={hintId}>{t("narrationStyle.hint")}</small>
      </div>
      <div className="narration-style-controls">
        <select
          id={selectId}
          aria-describedby={hintId}
          value={style}
          onChange={(event) => onChange({ narration_style: event.target.value })}
        >
          {styles.map((id) => (
            <option key={id} value={id}>
              {t(`narrationStyle.options.${id}`, { defaultValue: id })}
            </option>
          ))}
        </select>
        {style === "custom" && (
          <label className="narration-style-editor">
            {t("narrationStyle.customPrompt")}
            <textarea
              className="control"
              rows={5}
              value={draft.narration_style_prompt ?? ""}
              onChange={(event) => onChange({ narration_style_prompt: event.target.value })}
            />
          </label>
        )}
        {presetPrompt && (
          <details className="narration-style-preview">
            <summary>{t("narrationStyle.presetPrompt")}</summary>
            <p>{presetPrompt}</p>
          </details>
        )}
      </div>
    </div>
  );
}
