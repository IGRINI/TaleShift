import { useId } from "react";
import { useTranslation } from "react-i18next";
import { coinTiers } from "../sceneInventory.js";
import Tooltip, { TipContent } from "./Tooltip.jsx";
import "./coin-balance.css";

const metals = {
  bronze: {
    rim: "#74371e", face: "#dc8047", light: "#ffce94",
    stamp: "M12 6.4 17 12l-5 5.6L7 12z",
  },
  silver: {
    rim: "#49566e", face: "#a6b3ca", light: "#ffffff",
    stamp: "M14 6.4a5.6 5.6 0 1 0 3.8 8.3A5.4 5.4 0 0 1 14 6.4Z",
  },
  gold: {
    rim: "#94530d", face: "#ffbb21", light: "#fff49e",
    stamp: "M6 9l3.5 2L12 6.8l2.5 4.2L18 9l-1.6 7H7.6z",
  },
  platinum: {
    rim: "#17657b", face: "#8ce3ed", light: "#f0ffff",
    stamp: "M12 5.3 14 10l4.7 2-4.7 2-2 4.7-2-4.7-4.7-2 4.7-2z",
  },
};

export function Coin({ tier }) {
  const gradient = useId();
  const { rim, face, light, stamp } = metals[tier];
  return (
    <svg className="coin-icon" aria-hidden="true" viewBox="0 0 24 24" width="18" height="18">
      <defs>
        <linearGradient id={gradient} x1="20%" y1="0%" x2="80%" y2="100%">
          <stop stopColor={light} />
          <stop offset=".46" stopColor={face} />
          <stop offset=".85" stopColor={light} />
          <stop offset="1" stopColor={face} />
        </linearGradient>
      </defs>
      <circle cx="12" cy="12.8" r="11" fill={rim} />
      <circle cx="12" cy="11.5" r="10.6" fill={`url(#${gradient})`} stroke={rim} />
      <circle cx="12" cy="11.5" r="8" fill={face} stroke={rim} strokeWidth="1.15" />
      <path d="M5 10a7.3 7.3 0 0 1 10-5" fill="none" stroke={light} strokeWidth="1.4" strokeLinecap="round" />
      <path d={stamp} fill={light} transform="translate(0 .6)" />
      <path d={stamp} fill={rim} transform="translate(0 -.5)" />
    </svg>
  );
}

export default function CoinBalance({ wallet, showAll = false, className = "" }) {
  const { t } = useTranslation("game");
  const tiers = coinTiers.filter(tier => showAll || wallet[tier] > 0);
  if (!tiers.length) tiers.push("bronze");
  const name = tier => t(`scenePanel.coins.${tier}`);
  const rows = tiers.map(tier => [name(tier), String(wallet[tier] ?? 0)]);
  return (
    <Tooltip pinnable className={`coin-balance ${className}`.trim()} tipClassName="ui-tip-wrap" content={
      <TipContent title={t("scenePanel.money")} rows={rows} note={t("scenePanel.exchange")} />
    }>
      {tiers.map(tier => (
        <span key={tier} className="coin-amount" aria-label={`${name(tier)}: ${wallet[tier] ?? 0}`} role="img">
          {wallet[tier] ?? 0}<Coin tier={tier} />
        </span>
      ))}
    </Tooltip>
  );
}
