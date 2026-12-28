import { useId } from "react";
import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";
import "./quest-journal.css";

export default function JournalDialog({ ref, icon, title, children, footer }) {
  const { t } = useTranslation("game");
  const titleId = useId();
  return (
    <dialog ref={ref} className="quest-journal" aria-labelledby={titleId}
      onClick={event => { if (event.target === ref.current) ref.current.close(); }}>
      <div className="quest-page">
        <header>
          <Icon name={icon} size={20} />
          <h2 id={titleId}>{title}</h2>
          <button type="button" className="icon-btn" onClick={() => ref.current.close()}
            aria-label={t("common.closeAria")}><Icon name="x" size={16} /></button>
        </header>
        <div className="quest-list">{children}</div>
        {footer && <footer>{footer}</footer>}
      </div>
    </dialog>
  );
}
