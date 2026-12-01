import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";

export default function StoryCreatures({ worldId, scene, roster = [], onChange, disabled }) {
  const { t } = useTranslation("narrative");
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [templates, setTemplates] = useState([]);
  const [selected, setSelected] = useState("");
  const [error,setError] = useState("");
  const rows = scene?.creatures || [];
  useEffect(() => {
    if (!open || !worldId) return;
    const abort = new AbortController();
    const timer=setTimeout(async () => {
      try {
        const data = await api.bestiary({world_id:worldId,q:query,limit:100},abort.signal);
        if (abort.signal.aborted) return;
        if (!data.ok) throw new Error(data.error);
        setTemplates(data.creatures); setSelected(data.creatures[0]?.id || ""); setError("");
      } catch(e) { if (!abort.signal.aborted) {setTemplates([]);setSelected("");setError(e.message);} }
    },120);
    return () => {clearTimeout(timer);abort.abort();};
  },[open,worldId,query]);
  function add() {
    const used=new Set([...rows,...roster].map(c => c.id));
    let idx=1;
    while (used.has(selected+"_"+idx)) idx++;
    onChange([...rows,{id:selected+"_"+idx,template_id:selected}]);
  }
  return <details onToggle={e => setOpen(e.currentTarget.open)}>
    <summary>{t("creatures")} ({rows.length})</summary>
    <fieldset disabled={disabled}>
      {rows.map((c,index) => <div key={c.id} className="bestiary-actions">
        <label>{c.template_id}<input value={c.name || ""} placeholder={c.id} onChange={e =>
          onChange(rows.map((r,i) => i===index ? {...r,name:e.target.value || undefined} : r))}/></label>
        <button type="button" className="btn" onClick={()=>onChange(rows.filter((_,i)=>i!==index))}>{t("remove")}</button>
      </div>)}
      <label className="world-field">{t("bestiary:q")}<input value={query} onChange={e=>setQuery(e.target.value)}/></label>
      <label className="world-field">{t("chooseSpecies")}<select value={selected} onChange={e=>setSelected(e.target.value)}>
        {templates.map(c=><option key={c.id} value={c.id}>{c.name}{c.size && " · " + t("bestiary:sizes." + c.size)}</option>)}
      </select></label>
      <button type="button" className="btn" disabled={!selected} onClick={add}>{t("placeCreature")}</button>
      {error && <p role="alert">{error}</p>}
    </fieldset>
  </details>;
}
