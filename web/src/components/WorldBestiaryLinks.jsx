import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";

export default function WorldBestiaryLinks({ selected = [], onChange }) {
  const { t } = useTranslation("bestiary");
  const [books, setBooks] = useState([]);
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    const controller = new AbortController();
    setError("");
    api.bestiaries(controller.signal).then(result => {
      if (controller.signal.aborted) return;
      if (!result.ok) throw new Error(result.error);
      setBooks(result.collections);
    }).catch(reason => {
      if (!controller.signal.aborted) setError(reason.message);
    });
    return () => controller.abort();
  }, [attempt]);
  const known = new Set(books.map(book => book.id));
  const choices = [...books, ...selected.filter(id => !known.has(id)).map(id => ({ id, name: id }))];
  return <section className="world-inspector-section world-book-links" role="group" aria-label={t("worldLinks.title")}>
    <span className="world-inspector-label">{t("worldLinks.title")}</span>
    <p>{t("worldLinks.hint")}</p>
    <div className="world-book-options">{choices.map(book => <label key={book.id}>
      <input type="checkbox" checked={selected.includes(book.id)} onChange={event => {
        onChange(event.target.checked ? [...selected, book.id] : selected.filter(id => id !== book.id));
      }} />
      {book.name}
    </label>)}</div>
    {error && <div role="alert">{error} <button type="button" className="btn small" onClick={() => setAttempt(n => n + 1)}>{t("worldLinks.retry")}</button></div>}
  </section>;
}
