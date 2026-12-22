import { useTranslation } from "react-i18next";

export const sizes = ["tiny", "small", "medium", "large", "huge", "gargantuan"];

export default function CreatureSizeField({ value, onChange, filter = false }) {
  const { t } = useTranslation("bestiary");
  return <label>{t("size")}
    <select name="size" value={value} onChange={e => onChange(e.target.value)}
      aria-describedby={filter ? undefined : "creature-size-hint"}>
      {filter && <option value="">{t("anySize")}</option>}
      {sizes.map(size => <option key={size} value={size}>{t("sizes." + size)}</option>)}
    </select>
    {!filter && <small id="creature-size-hint">{t("sizeHint")}</small>}
  </label>;
}
