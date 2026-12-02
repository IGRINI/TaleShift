import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";

// A small, quiet "draw it again" control. It reports busy while the request is
// in flight (a picture can take a minute) and never lets a click leak to the
// image or card it sits on.
export default function RegenerateButton({
  onRegenerate,
  label = "",
  title,
  showLabel = false,
  className = "",
  icon = "refresh",
  size = 13,
  disabled = false,
}) {
  const { t } = useTranslation("game");
  const [busy, setBusy] = useState(false);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  if (typeof onRegenerate !== "function") return null;

  const text = busy ? t("regenerate.busy") : label || t("regenerate.default");
  const run = async (event) => {
    event.preventDefault();
    event.stopPropagation();
    if (busy || disabled) return;
    setBusy(true);
    try {
      await onRegenerate();
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  return (
    <button
      type="button"
      className={[showLabel ? "btn small" : "regen-btn", busy ? "is-busy" : "", className].filter(Boolean).join(" ")}
      onClick={run}
      onDoubleClick={(event) => event.stopPropagation()}
      disabled={disabled || busy}
      title={busy ? text : title || text}
      aria-label={text}
      aria-busy={busy || undefined}
    >
      <Icon name={icon} size={size} />
      {showLabel && text}
    </button>
  );
}
