import { useState } from "react";
import { useTranslation } from "react-i18next";
import { api } from "../api.js";
import CoinBalance from "./CoinBalance.jsx";
import Icon from "./Icon.jsx";
import "./goods.css";

function Price({ value }) {
  const wallet = {
    bronze: value % 20,
    silver: Math.floor(value / 20) % 50,
    gold: Math.floor(value / 1000) % 100,
    platinum: Math.floor(value / 100000),
  };
  return <CoinBalance wallet={wallet} />;
}

function materialName(material, ru) {
  return ru ? material.ru : material.code.replaceAll("_", " ");
}

function CheckEffects({ good, ru }) {
  const { t } = useTranslation("game");
  const { narrative, skill_edge, effects } = good.estimate;
  const labels = effects.map(e => <span key={e.code}>{ru ? e.ru : e.effect}</span>);
  if (!narrative) return <>
    {skill_edge !== 0 && <span>{t("goods.edge")} {skill_edge > 0 ? "+" : ""}{skill_edge}</span>}
    {labels}
  </>;
  const { uses, edge, enchantment_edge } = narrative;
  if (!uses.length && !enchantment_edge) return labels;
  return <>
    <strong>{t(good.location === "equipment" ? "goods.check.equipped" : "goods.check.stowed")}</strong>
    {uses.length > 0 && <>
      <span><b>{edge > 0 ? "+" : ""}{edge}</b> · {uses.map(use => t("goods.check.uses." + use)).join(", ")}</span>
      {edge <= 0 && <span>{t("goods.check.repair")}</span>}
    </>}
    {labels}
    <span>{t("goods.check.stack")}</span>
  </>;
}

export function GoodDetails({ good }) {
  const { t, i18n } = useTranslation("game");
  if (!good?.estimate) return null;
  const ru = i18n.language.startsWith("ru");
  const { spec, estimate, source } = good;
  const amount = spec.kind === "raw" ? estimate.unit : "piece";
  return <div className="good-info">
    <strong>{materialName({ code: spec.material, ru: good.material_ru }, ru)} · {spec.quantity} {t("goods." + amount)}</strong>
    {source && <span>{source.part} · {t("goods." + good.quality)}</span>}
    <span>{t("goods." + spec.wear)} · {t("goods." + spec.grade)}</span>
    <div>{t("goods.price")} <Price value={estimate.buy_bronze} /></div>
    <div>{t("goods.sale")} <Price value={estimate.sell_bronze} /></div>
    {estimate.capacity > 0 && <span>{t("goods.magic")} {estimate.load} / {estimate.capacity}</span>}
    <CheckEffects good={good} ru={ru} />
  </div>;
}

export function MaterialCatalog() {
  const { t, i18n } = useTranslation("game");
  const [rows, setRows] = useState(null);
  const [error, setError] = useState(false);
  const [filter, setFilter] = useState("");
  const ru = i18n.language.startsWith("ru");
  async function load(event) {
    if (!event.currentTarget.open || rows) return;
    setError(false);
    try {
      const result = await api.materialCatalog();
      if (!Array.isArray(result.materials)) throw new Error();
      setRows(result.materials);
    } catch { setError(true); }
  }
  const visible = rows?.filter(m => (m.ru + " " + m.code.replaceAll("_", " ")).toLowerCase().includes(filter.trim().toLowerCase()));
  return <details className="material-list" onToggle={load}>
    <summary>{t("goods.catalog")}<Icon name="chevron-down" size={13} /></summary>
    {error ? <p>{t("goods.error")}</p> : rows && <>
      <input type="search" value={filter} onChange={e => setFilter(e.target.value)}
        placeholder={t("goods.search")} aria-label={t("goods.search")} />
      <p>{t("goods.hint")}</p>
      <div className="material-rows">
        {visible.length === 0 && <p>{t("goods.empty")}</p>}
        {visible.map(m => <div key={m.code}>
          <span>{materialName(m, ru)}<small>{m.per} {t("goods." + m.unit)} {m.special && "· " + t("goods.special")}</small></span>
          <Price value={m.bronze} />
        </div>)}
      </div>
    </>}
  </details>;
}
