import { useTranslation } from "react-i18next";
import { localizeServerMessage } from "../serverMessages.js";
import { useImageViewerPortal } from "./ImagePreview.jsx";

export function AtlasReferenceLink({ id, revision }) {
  const { t } = useTranslation("atlas");
  const src = `/worlds/${encodeURIComponent(id)}/atlas/reference.png?revision=${encodeURIComponent(revision)}`;
  const title = t("artReference");
  const { openViewer, viewer } = useImageViewerPortal(src, title, title);
  return <>
    <a className="atlas-reference-link" href={src} target="_blank" rel="noreferrer" onClick={event => {
      if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      openViewer();
    }}>{title}</a>
    {viewer}
  </>;
}

export default function AtlasArtStatus({ state, suppressFailure }) {
  const { t } = useTranslation("atlas");
  if (!state?.status || state.status === "none") return null;
  const failed = state.status === "failed";
  if (failed && suppressFailure) return null;
  const detail = failed && (state.code ? localizeServerMessage(state, t) : state.error);
  return <p className={failed ? "notice notice--error" : "atlas-note"} role={failed ? "alert" : "status"}>
    {t("setup.artState." + state.status)}{detail ? " " + detail : ""}
  </p>;
}
