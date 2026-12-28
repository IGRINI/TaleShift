import Icon from "./Icon.jsx";

const fields = {
  azure: "#225490", scarlet: "#992938", gold: "#e5b54e", white: "#fff3d9",
  green: "#146654", black: "#142132", purple: "#643579", silver: "#c5d1dc",
};

const charges = {
  Axe: "M16 8h4v23h-4zM7 8Q18 14 29 8Q27 14 30 20L20 17H16L6 20Q9 14 7 8Z",
  Tower: "M9 10h4v4h3v-4h4v4h3v-4h4v7l-3 2 2 11h-6v-5q-2-4-4 0v5h-6l2-11-3-2z",
  Key: "M16 21a7 7 0 1 1 4 0v4h5v3h-5v3h-4zm2-10a3.5 3.5 0 1 0 .1 0z",
  Wheel: "M18 9a10 10 0 1 1-.1 0Zm0 3a7 7 0 1 0 .1 0Z",
  "Wheat ear": "M18 7q-5 5 0 9 5-4 0-9ZM10 12q-1 6 7 7-1-6-7-7Zm16 0q1 6-7 7 1-6 7-7ZM10 19q0 6 7 7-1-6-7-7Zm16 0q0 6-7 7 1-6 7-7ZM17 26h2v5h-2Z",
  Falcon: "M6 9l9 6 2-5h5l1 3-3 1 1 2 9-7-2 8-6 4-2 5 3 4H13l3-4-2-5-6-4Z",
  Crane: "M9 11l9 1q7 1 3 8l6 3-6 3H11l1-5-5-6 11 5q6-7-9-9ZM16 26h2v5h-2z",
  Oak: "M15 24Q4 26 9 17q-2-6 5-5 4-9 9 0 7 0 4 6 4 8-7 6l3 6H13Z",
  Stag: "M13 18 7 16l2 5 5 1 1 6 3 3 3-3 1-6 5-1 2-5-6 2-2-2h-6Z",
  Anchor: "M18 8a4 4 0 1 0 .1 0ZM16 16h4v3h5v3h-5v5l5-3-1-2 5 1-2 5-1-2-8 5-8-5-1 2-2-5 5-1-1 2 5 3v-5h-5v-3h5Z",
  Bridge: "M7 13h5v4h12v-4h5v13h-5c0-7-12-7-12 0H7Z",
  Rose: "M18 12C13 4 7 12 11 16 1 17 7 25 13 23 10 32 19 32 20 25 27 33 31 22 25 20 34 14 25 8 22 14Q20 9 18 12Z",
  Owl: "M8 9l7 4h6l7-4-2 9q0 10-8 13-8-3-8-13ZM14 15a2.5 2.5 0 1 0 .1 0ZM22 15a2.5 2.5 0 1 0 .1 0ZM16 22l2 3 2-3Z",
  "Open book": "M7 12q5-2 10 2v14q-4-3-10-2ZM29 12q-5-2-10 2v14q4-3 10-2Z",
  Quill: "M9 30l4-9Q13 8 28 8l-3 8-5 3h4q-3 6-10 6l-3 6Z",
  Lamp: "M18 8q-8 9 0 10 7-1 0-10ZM8 20h20l-5 6H13ZM15 26h6l2 4H13Z",
  "Rolled scroll": "M10 10h18v5h-4v12l-3 3H9v-5h3V15H8v-3ZM15 16h6v-2h-6ZM15 20h6v-2h-6Z",
  Compass: "M16 9h4v6l7 14-4-1-5-10-5 10-4 1 7-14ZM9 20q9 5 18 0v2q-9 5-18 0Z",
};

function Trim({ variant, ink }) {
  const motifs = [
    "M5 10l2 2m-2 0 2-2m22 0 2 2m-2 0 2-2M16 33h4m-2-2v4",
    "M7 6v2h4V6h5v2h4V6h5v2h4V6",
    "M5 7h26M5 9h26",
    "M6 18q0 9 8 13M6 23l4 2m-1 3 3 0M30 18q0 9-8 13m8-8-4 2m1 3h-3",
    "M9 7a1.5 1.5 0 1 0 .01 0M18 6a1.5 1.5 0 1 0 .01 0M27 7a1.5 1.5 0 1 0 .01 0",
    "M14 5q4 5 8 0q-4 8-8 0Z",
    "M13 32q2-2 5 0t5 0m-8 2q2-1 4 0",
    "M6 20V8l-2 3m2-3 2 3m22 9V8l-2 3m2-3 2 3",
  ];
  return <path d={motifs[variant]} stroke={ink} strokeWidth="1.25" fill="none" />;
}

export default function HouseArms({ blazon }) {
  if (!blazon || !Object.hasOwn(charges, blazon.emblem) || !Object.hasOwn(fields, blazon.field)) {
    return <Icon name="shield" size={19} />;
  }
  const { field, emblem, trim } = blazon;
  const ink = ["silver", "gold", "white"].includes(field) ? "#35233a" : "#ffdf96";
  return <svg width="35" height="40" viewBox="0 0 36 42" aria-hidden="true" strokeLinejoin="round" strokeLinecap="round">
    <path d="M1 3 Q18 -1 35 3V18Q35 33 18 41Q1 33 1 18Z" fill={fields[field]} stroke="#dbb978" strokeWidth="1.5" />
    <path d="M3 5Q18 1 33 5v13q0 13-15 21Q3 31 3 18Z" stroke={ink} strokeWidth=".75" opacity=".8" fill="none" />
    <Trim variant={trim} ink={ink} />
    <path d={charges[emblem]} fill={ink} fillRule="evenodd" />
    {emblem === "Stag" && <path d="M16 18 11 12V8m0 5-4-3m13 8 5-6V8m0 5 4-3" stroke={ink} strokeWidth="2" fill="none" />}
    {emblem === "Wheel" && <path d="M18 11v16M10 19h16M12 13l12 12M12 25l12-12" stroke={ink} strokeWidth="1.7" />}
    {emblem === "Rose" && <circle cx="18" cy="19" r="3" fill={fields[field]} />}
  </svg>;
}
