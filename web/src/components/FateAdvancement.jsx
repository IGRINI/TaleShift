import { useState } from "react";

const skills = ["Academics", "Athletics", "Burglary", "Contacts", "Crafts", "Deceive", "Drive", "Empathy", "Fight", "Investigate", "Lore", "Notice", "Physique", "Provoke", "Rapport", "Resources", "Shoot", "Stealth", "Will"];

export default function FateAdvancement({ award, pc, send, t }) {
  const [choice, setChoice] = useState("skip");
  const [before, setBefore] = useState("");
  const [after, setAfter] = useState("");
  const [improve, setImprove] = useState("");
  const [concept, setConcept] = useState("");
  const [stunt, setStunt] = useState({ action:"", skill:"", condition:"", bonus:0, zone_attack:false });
  const [recovery, setRecovery] = useState({});
  const aspects = pc.aspects.filter((a) => ["trouble","relationship","free"].includes(a.kind));
  const options = ["skip","swap_skills"];
  if (aspects.length) options.push("rewrite_aspect");
  if (pc.stunts.length) options.push("rewrite_stunt");
  if (pc.refresh > 1 || pc.stunts.length < 3) options.push("buy_stunt");
  const stuntChoice = choice === "rewrite_stunt" || choice === "buy_stunt";
  const skillsAvailable = [...new Set([...skills, ...Object.keys(pc.skills)])].sort();
  const editableConsequences = Object.entries(pc.consequences || {}).filter(([,c])=> c.shifts >= 4 && !c.recovering);
  const fields = { id: award.id, choice: choice === "swap_skills" ? "swap" : choice };
  const recover = Object.fromEntries(Object.entries(recovery).filter(([, value]) => value.trim()));
  if (choice === "swap_skills") Object.assign(fields, { skill: before, other_skill: after });
  if (choice === "rewrite_aspect") Object.assign(fields, { aspect_id: before, name: after.trim() });
  if (stuntChoice) {
    fields.stunt = { ...stunt, name:after.trim() };
    if (choice === "rewrite_stunt") fields.old_name = before;
  }
  if (award.breakthrough && concept.trim()) fields.concept = concept.trim();
  if (Object.keys(recover).length) fields.begin_recovery = recover;
  const ranks = improve.split(",").map((s) => s.trim()).filter(Boolean);
  if (ranks.length) fields.improve = ranks;
  const swapOk = before !== after && (pc.skills[before] > 0) &&
    (pc.skills[after] > 0 || pc.skills[before] === 1);
  const complete = (choice === "skip" || (after.trim() && (choice === "buy_stunt" || before))) &&
    (choice !== "swap_skills" || swapOk) && ranks.length <= pc.banked_skills &&
    (!stuntChoice || (!(stunt.bonus || stunt.zone_attack) || (stunt.skill && stunt.action && stunt.condition.trim()))) &&
    (!stuntChoice || !stunt.zone_attack || stunt.action === "attack");
  function reset(value) { setChoice(value); setBefore(""); setAfter(""); setStunt({action:"",skill:"",condition:"",bonus:0,zone_attack:false}); }
  const set = (key, value) => setStunt((prev) => ({...prev,[key]:value}));
  return <div className="fate-controls">
    <label>{t("fate.advance")}<select value={choice} onChange={(e) => reset(e.target.value)}>
      {options.map((v) => <option key={v} value={v}>{t("fate." + v)}</option>)}
    </select></label>
    {choice === "rewrite_aspect" && <select aria-label={t("fate.old")} value={before} onChange={(e) => setBefore(e.target.value)}>
      <option value="">{t("fate.aspect")}</option>
      {aspects.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
    </select>}
    {choice === "swap_skills" && <>
      <select aria-label={t("fate.old")} value={before} onChange={(e)=>setBefore(e.target.value)}>
        <option value="">—</option>{Object.keys(pc.skills).filter((s)=>pc.skills[s]>0).map((s)=><option key={s}>{s}</option>)}
      </select>
      <select aria-label={t("fate.new")} value={after} onChange={(e)=>setAfter(e.target.value)}>
        <option value="">—</option>{skillsAvailable.filter((s)=>s!==before && (pc.skills[s]>0 || pc.skills[before]===1)).map((s)=><option key={s}>{s}</option>)}
      </select>
    </>}
    {choice === "rewrite_stunt" && <select aria-label={t("fate.old")} value={before} onChange={(e)=>{
      const old = pc.stunts.find((s)=>s.name===e.target.value);
      setBefore(e.target.value); setAfter(old?.name || ""); if(old) setStunt({...old});
    }}><option value="">—</option>{pc.stunts.map((s)=><option key={s.name}>{s.name}</option>)}</select>}
    {choice !== "skip" && choice !== "swap_skills" && <input aria-label={t("fate.new")} placeholder={t("fate.new")} value={after} onChange={(e) => setAfter(e.target.value)} />}
    {stuntChoice && <>
      <select aria-label={t("fate.action")} value={stunt.action} onChange={(e)=>set("action",e.target.value)}>
        <option value="">—</option>{["overcome","create_advantage","attack","defend"].map((a)=><option value={a} key={a}>{t("fate."+a)}</option>)}</select>
      <select aria-label={t("fate.skillLines")} value={stunt.skill} onChange={(e)=>set("skill",e.target.value)}>
        <option value="">—</option>{skillsAvailable.map((s)=><option key={s}>{s}</option>)}</select>
      <input aria-label={t("fate.condition")} placeholder={t("fate.condition")} value={stunt.condition} onChange={(e)=>set("condition",e.target.value)} />
      <label><input type="checkbox" checked={stunt.bonus === 2} onChange={(e)=>set("bonus",e.target.checked?2:0)} />+2</label>
      <label><input type="checkbox" checked={stunt.zone_attack} onChange={(e)=>set("zone_attack",e.target.checked)} />{t("fate.zone")}</label>
    </>}
    {award.breakthrough && <input aria-label={t("fate.concept")} placeholder={t("fate.concept")} value={concept} onChange={(e)=>setConcept(e.target.value)} />}
    {award.breakthrough && editableConsequences.map(([key,c])=><label key={key}>{t("fate.recovery",{name:c.label})}
      <input value={recovery[key] || ""} onChange={(e)=>setRecovery({...recovery,[key]:e.target.value})} /></label>)}
    {pc.banked_skills > 0 && <input aria-label={t("fate.improve")} placeholder={t("fate.improve")} value={improve} onChange={(e) => setImprove(e.target.value)} />}
    <button disabled={!complete} onClick={() => send("advance", fields, "advance")}>{t("fate.advance")}</button>
  </div>;
}
