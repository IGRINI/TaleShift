import { useTranslation } from "react-i18next";

export default function AtlasArtStatus({ state }) {
  const { t } = useTranslation("atlas");
  if (!state?.status || state.status === "none") return null;
  const failed = state.status === "failed";
  return <p className={failed ? "notice notice--error" : "atlas-note"} role={failed ? "alert" : "status"}>
    {t("setup.artState." + state.status)}{failed && state.error ? " " + state.error : ""}
  </p>;
}
