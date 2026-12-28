import { memo, useEffect, useId, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { atlasLayers, biomeColors, clampCamera, extendBrushStroke, hexCenter, hexPath, hitHex, initialCamera, mapBounds, selectionAnchor, zoomCamera } from "../worldMapGeometry.js";
import { mapSiteKind, siteMarkers } from "../worldMapGeography.js";
import { knownLabels, layoutLabels } from "../worldMapLabels.js";
import Icon from "./Icon.jsx";

const marks = {
  city: "M-3.5,2.8V-2.5h1.4v1.4h1.4v-1.4H.7v1.4h1.4v-1.4h1.4v5.3ZM-.7,2.8V1h1.4v1.8",
  port: "M0,-1.7a.85,.85 0 1,0 0,-1.7 .85,.85 0 0,0 0,1.7ZM0,-1.7v5.1M-1.6,-.6h3.2M-3.4,.7q.5,2.4 3.4,2.8Q3,2.9 3.4,.7M-3.6,2V.5l1.5,.4M3.6,2V.5L2.1,.9",
  village: "M-3.5,-.4 0,-3.3 3.5,-.4M-2.6,-.9v3.7h5.2V-.9",
  forest: "M0,-3.7 -3,1.8h6ZM0,1.8v1.8",
  cave: "M-3.8,2.5Q-3,-3 .2,-3t3.6,5.5ZM-1.4,2.5q.5,-3.5 1.5,-3.5t1.4,3.5",
  dungeon: "M-3.4,-3.1h1.6v2h2v2h2V3H4M-3.4,3H.8",
  temple: "M-3.5,-1.3 0,-3.5 3.5,-1.3ZM-2.4,0v2.8M0,0v2.8M2.4,0v2.8M-3.3,3.1h6.6",
  ruin: "M-3.2,3V-2.5l1.5,1.2L0,-3v2.5l1.4,1v-1l1.8,-1V3ZM-1,3v-2h1.5v2",
  shrine: "M0,-3.8 2.6,-.5 0,2.7 -2.6,-.5ZM-2,3.4h4",
  landmark: "M0,-3.2v6.6m0,-6.4 3.4,1.1L0,-.2M-2,3.3h4",
};

function StateBorders({ territories, active, showHoldings }) {
  const { states, holdings, borders, internal } = territories;
  const areas = showHoldings ? holdings : states;
  return <g pointerEvents="none" strokeLinecap="round">
    {areas.map(({ id, path, color }) => <path key={id} d={path} fill={color} fillOpacity={id === active ? ".40" : ".23"} />)}
    {showHoldings && internal && <g fill="none">
      <path d={internal} stroke="#fff2cb" strokeWidth="1.8" opacity=".58" vectorEffect="non-scaling-stroke" />
      <path d={internal} stroke="#392c34" strokeWidth="1.25" strokeDasharray="3 3" vectorEffect="non-scaling-stroke" />
    </g>}
    {borders && <g fill="none">
      <path d={borders} stroke="#362434" strokeWidth="2.6" opacity=".91" vectorEffect="non-scaling-stroke" />
      <path d={borders} stroke="#ffe8be" strokeWidth="1" vectorEffect="non-scaling-stroke" />
    </g>}
  </g>;
}

const Terrain = memo(function Terrain({ atlas, geography, showGeography, territories, active, showHoldings, grid, markers, artUrl, id }) {
  const { t } = useTranslation("atlas");
  const layers = useMemo(() => atlasLayers(atlas.tiles), [atlas.tiles]);
  const colors = useMemo(() => new Map((atlas.biomes || []).map(row => [row.id, row.color])), [atlas.biomes]);
  const factions = useMemo(() => new Map((atlas.factions || []).map(row => [row.id, row.name])), [atlas.factions]);
  const { w, h } = mapBounds(atlas.width, atlas.height);
  const clipArt = artUrl && atlas.tiles.length < atlas.width * atlas.height;
  return <>
    <defs>
      {clipArt && <clipPath id={id + "-explored"}><path d={layers.map(layer => layer.cells).join("")} /></clipPath>}
      <pattern id={id + "-fog"} width="10" height="10" patternUnits="userSpaceOnUse">
        <rect width="10" height="10" fill="#26353b" />
        <path d="M-1,1l2,-2M0,10 10,0m-1,11 2,-2" stroke="#304147" strokeWidth=".55" />
      </pattern>
      {Object.entries(marks).map(([kind, d]) => <g key={kind} id={id + kind}>
        <circle r="5.6" fill={kind === "port" ? "#254d59" : kind === "dungeon" || kind === "cave" ? "#4c4146" : "#37433e"} stroke="#f1dfb8" strokeWidth=".65" />
        <path d={d} stroke="#fff1cd" strokeWidth=".9" fill="none" strokeLinecap="round" strokeLinejoin="round" />
      </g>)}
      <g id={id + "-bridge"}>
        <path d="M-3.1,-1.3h6.2v2.6h-6.2Z" fill="#f3d9aa" />
        <path d="M-3.4,-1.8v.55h6.8v-.55M-3.4,1.8v-.55h6.8v.55" fill="none" stroke="#573c2b" strokeWidth=".85" />
      </g>
    </defs>
    <rect width={w} height={h} fill={`url(#${id}-fog)`} />
    {layers.map(({ biome, terrain, cells }) => <path key={biome} d={cells} fill={colors.get(biome) || biomeColors[terrain]}
      stroke={colors.get(biome) || biomeColors[terrain]} strokeWidth=".35" />)}
    {layers.map(({ biome, marks: d }) => <path key={biome} d={d} fill="none" stroke="#233f41" strokeWidth=".85" opacity=".38" strokeLinecap="round" />)}
    {artUrl && <image href={artUrl} width={w} height={h} preserveAspectRatio="none"
      clipPath={clipArt ? "url(#" + id + "-explored)" : undefined} />}
    {grid && layers.map(({ biome, cells }) => <path key={biome} d={cells} fill="none" stroke="#263c40" strokeWidth=".52" opacity=".43" />)}
    {territories && <StateBorders territories={territories} active={active} showHoldings={showHoldings} />}
    {showGeography && <g pointerEvents="none" strokeLinecap="round" strokeLinejoin="round" opacity={artUrl ? ".85" : "1"}>
      {geography.lakePath && <g>
        <path d={geography.lakePath} fill="white" opacity=".18" />
        <path d={geography.lakeCoast} fill="none" stroke="white" strokeWidth=".9" opacity=".58" />
        <path d={geography.lakeRipples} fill="none" stroke="white" strokeWidth=".8" opacity=".62" />
      </g>}
      {geography.islandCoast && <path d={geography.islandCoast} fill="none" stroke="#f5e8c9" strokeWidth="1.25" opacity=".75" />}
      {geography.roadPath && <g fill="none">
        <path d={geography.roadPath} stroke="#765638" strokeWidth="1.65" />
        <path d={geography.roadPath} stroke="#ebcf96" strokeWidth=".9" />
      </g>}
      {geography.riverStrokes.map(({ d, width }) => <g key={width} fill="none">
        <path d={d} stroke="#253e47" strokeWidth={width + .34} opacity=".34" />
        <path d={d} stroke={geography.waterColor} strokeWidth={width} />
        <path d={d} stroke="white" strokeWidth={width} opacity=".30" />
      </g>)}
      {geography.bridgeMarks.map(({ x, y, angle }, i) => <use key={i} href={"#" + id + "-bridge"}
        transform={`translate(${x} ${y}) rotate(${angle})`} />)}
    </g>}
    {markers.map(({ site, x, y, scale }) => {
      const kind = mapSiteKind(site, geography);
      return <g key={site.place_id} transform={`translate(${x} ${y}) scale(${scale})`}>
        <title>{[site.name, t("kinds." + kind), factions.get(site.faction_id)].filter(Boolean).join(" · ")}</title>
        <use href={"#" + id + kind} />
      </g>;
    })}
  </>;
});

const MapLabels = memo(function MapLabels({ atlas, labels, geography, markers, bounds, scale, camera, viewport }) {
  const measure = useMemo(() => {
    const ctx = document.createElement("canvas").getContext("2d");
    if (!ctx) return (text, font) => [...text].length * Number(font.match(/(\d+)px/)[1]) * .65;
    return (text, font) => { ctx.font = font; return ctx.measureText(text).width; };
  }, []);
  const known = useMemo(() => knownLabels(labels, atlas.sites, geography.tiles), [labels, atlas.sites, geography.tiles]);
  const layout = useMemo(() => layoutLabels(known, markers, bounds, scale, measure), [known, markers, bounds, scale, measure]);
  if (!scale) return null;
  const halfW = viewport.w / (2 * scale), halfH = viewport.h / (2 * scale);
  return <g className="atlas-map-labels" pointerEvents="none" strokeWidth={scale ? 2.8 / scale : 0}>
    {layout.filter(({ box }) => box.left < camera.x + halfW && box.right > camera.x - halfW &&
      box.top < camera.y + halfH && box.bottom > camera.y - halfH).map(({ kind, hex, text, lines, weight, style, fontSize, step, x, y }) =>
      <text key={kind + ":" + hex.x + "," + hex.y} aria-label={text} x={x} y={y} textAnchor="middle" dominantBaseline="central"
        fill={kind === "region" ? "#254c43" : "#302b25"} fontSize={fontSize} fontWeight={weight} fontStyle={style}>
        {lines.map((line, i) => <tspan key={i} x={x} y={y + i * step}>{line}</tspan>)}
      </text>)}
  </g>;
});

function svgPoint(svg, clientX, clientY) {
  const matrix = svg?.getScreenCTM();
  return matrix && new DOMPoint(clientX, clientY).matrixTransform(matrix.inverse());
}

function pinchSpan(pointers, inverse) {
  const [a, b] = pointers.values();
  return {
    center: new DOMPoint((a.x + b.x) / 2, (a.y + b.y) / 2).matrixTransform(inverse),
    distance: Math.max(1, Math.hypot(a.x - b.x, a.y - b.y)),
  };
}

export function QuestBadge() {
  return <>
    <circle r="3.5" fill="#ffbf43" stroke="#48270e" strokeWidth=".65" />
    <path d="M0 -1.9V.35M0 1.85v.05" stroke="#38230c" strokeWidth="1.15" strokeLinecap="round" />
  </>;
}

function QuestHighlight({ hex, quests, index }) {
  const { x, y } = hexCenter(hex.x, hex.y);
  const outline = hexPath(hex.x, hex.y);
  return <g className="atlas-quest-highlight" data-quest-index={index} strokeLinejoin="round">
    <title>{quests.map(quest => quest.title).join("\n")}</title>
    <g transform={`translate(${x} ${y}) scale(.86) translate(${-x} ${-y})`}>
      <path d={outline} fill="#ffbf43" fillOpacity=".18" stroke="#48270e" strokeWidth="3.8" vectorEffect="non-scaling-stroke" />
      <path d={outline} fill="none" stroke="#ffbf43" strokeWidth="2" vectorEffect="non-scaling-stroke" />
    </g>
    <g transform={`translate(${x + 5.5} ${y - 5.5})`}><QuestBadge /></g>
  </g>;
}

export default function WorldMapViewport({ atlas, geography, showGeography, territories, showHoldings, grid, markers, showLabels, labels = atlas.labels, artUrl, selected, onSelect, onActivate, onPaintStroke, paintColor, focus, currentHex, selectionAction, questTargets = [] }) {
  const { t } = useTranslation("atlas");
  const id = useId();
  const svg = useRef(null);
  const drag = useRef(null);
  const [strokePath, setStrokePath] = useState("");
  const symbols = useMemo(() => markers ? siteMarkers(atlas.sites, showGeography ? geography.bridgeMarks : []) : [],
    [markers, atlas.sites, showGeography, geography.bridgeMarks]);
  const bounds = useMemo(() => mapBounds(atlas.width, atlas.height, currentHex), [atlas.width, atlas.height, currentHex?.x, currentHex?.y]);
  const full = useMemo(() => ({ x: bounds.w / 2, y: bounds.h / 2, zoom: 1 }), [bounds]);
  const [camera, setCamera] = useState(() => initialCamera(bounds, focus));
  const [viewport, setViewport] = useState({ w: 0, h: 0 });
  const fitScale = Math.min(viewport.w / bounds.w, viewport.h / bounds.h);
  const { zoom, x, y } = camera;
  const viewW = bounds.w / zoom, viewH = bounds.h / zoom;
  const anchor = selectionAction && selectionAnchor(selected, camera, viewport, fitScale * zoom);

  useEffect(() => {
    const node = svg.current;
    function resize() {
      const { width, height } = node.getBoundingClientRect();
      setViewport(size => size.w === width && size.h === height ? size : { w: width, h: height });
    }
    resize();
    const observer = new ResizeObserver(resize);
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (focus) setCamera(c => clampCamera({ ...hexCenter(focus.x, focus.y), zoom: Math.max(c.zoom, 2) }, bounds));
  }, [focus, bounds]);

  useEffect(() => {
    const node = svg.current;
    function wheel(event) {
      event.preventDefault();
      if (drag.current?.cells || drag.current?.pinch) return;
      const at = svgPoint(node, event.clientX, event.clientY);
      if (!at) return;
      const factor = event.deltaY < 0 ? 1.2 : 1 / 1.2;
      setCamera(c => zoomCamera(c, bounds, factor, at));
    }
    node.addEventListener("wheel", wheel, { passive: false });
    return () => node.removeEventListener("wheel", wheel);
  }, [bounds]);

  function extendStroke(stroke, event) {
    const node = svg.current;
    const bounds = node.getBoundingClientRect();
    if (event.clientX < bounds.left || event.clientX > bounds.right || event.clientY < bounds.top || event.clientY > bounds.bottom) {
      stroke.last = null;
      return;
    }
    const point = svgPoint(node, event.clientX, event.clientY);
    if (!point) return;
    if (extendBrushStroke(stroke.cells, stroke.last, point, atlas.width, atlas.height)) {
      setStrokePath(Array.from(stroke.cells.values(), cell => hexPath(cell.x, cell.y)).join(""));
    }
    stroke.last = point;
  }
  function cancelGesture() {
    drag.current = null;
    setStrokePath("");
  }
  function start(event) {
    if (event.button !== 0 && event.button !== 1) return;
    const d = drag.current;
    const touch = event.pointerType === "touch" && { x: event.clientX, y: event.clientY };
    if (d ? !touch || !d.touch : !event.isPrimary) return;
    const matrix = svg.current.getScreenCTM();
    if (!matrix) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    if (d) {
      const pointers = new Map([[d.id, d.touch], [event.pointerId, touch]]);
      const inverse = matrix.inverse();
      drag.current = { pointers, inverse, pinch: pinchSpan(pointers, inverse), camera, scale: matrix.a };
      setStrokePath("");
      return;
    }
    event.currentTarget.focus({ preventScroll: true });
    const panOnly = event.button === 1 || event.shiftKey;
    if (onPaintStroke && !panOnly) {
      drag.current = { id: event.pointerId, touch, cells: new Map(), last: null };
      extendStroke(drag.current, event);
    } else {
      const marker = event.target.closest("[data-quest-index]");
      const questHex = marker && questTargets[marker.dataset.questIndex].hex;
      drag.current = { id: event.pointerId, touch, px: event.clientX, py: event.clientY, camera, scale: matrix.a, moved: false, panOnly, questHex };
    }
  }
  function move(event) {
    const d = drag.current;
    if (d?.pinch) {
      if (!d.pointers.has(event.pointerId)) return;
      d.pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
      const span = pinchSpan(d.pointers, d.inverse);
      d.latest = zoomCamera(d.camera, bounds, span.distance / d.pinch.distance, d.pinch.center, span.center);
      setCamera(d.latest);
      return;
    }
    if (!d || event.pointerId !== d.id) return;
    if (d.touch) d.touch = { x: event.clientX, y: event.clientY };
    if (d.cells) {
      extendStroke(d, event);
      return;
    }
    const dx = event.clientX - d.px, dy = event.clientY - d.py;
    d.moved ||= Math.hypot(dx, dy) > 4;
    if (d.moved) setCamera(clampCamera({ ...d.camera, x: d.camera.x - dx / d.scale, y: d.camera.y - dy / d.scale }, bounds));
  }
  function end(event) {
    const d = drag.current;
    if (d?.pinch) {
      if (!d.pointers.delete(event.pointerId)) return;
      const [[id, touch]] = d.pointers;
      const latest = d.latest || d.camera;
      drag.current = { id, touch, px: touch.x, py: touch.y, camera: latest, scale: d.scale * latest.zoom / d.camera.zoom, moved: true, panOnly: true };
      return;
    }
    if (!d || event.pointerId !== d.id) return;
    if (event.type !== "pointerup") return cancelGesture();
    if (d.cells) {
      extendStroke(d, event);
      if (d.cells.size) onPaintStroke?.(Array.from(d.cells.values()));
      cancelGesture();
      return;
    }
    cancelGesture();
    if (d.moved || d.panOnly) return;
    const at = svgPoint(svg.current, event.clientX, event.clientY);
    if (at) (onActivate || onSelect)(d.questHex || hitHex(at.x, at.y, atlas.width, atlas.height));
  }
  function stepZoom(factor) {
    setCamera(c => clampCamera({ ...c, zoom: c.zoom * factor }, bounds));
  }
  function navigate(event) {
    if (drag.current) {
      if (event.key === "Escape") cancelGesture();
      return;
    }
    const delta = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key];
    if (delta) {
      const cell = selected || hitHex(x, y, atlas.width, atlas.height) || { x: 0, y: 0 };
      const next = {
        x: Math.max(0, Math.min(atlas.width - 1, cell.x + delta[0])),
        y: Math.max(0, Math.min(atlas.height - 1, cell.y + delta[1])),
      };
      onSelect(next);
      setCamera(c => clampCamera({ ...c, ...hexCenter(next.x, next.y) }, bounds));
    } else if (event.key === "Enter" && onActivate && selected) onActivate(selected);
    else if (event.key === "+" || event.key === "=") stepZoom(1.35);
    else if (event.key === "-") stepZoom(1 / 1.35);
    else if (event.key === "Home") setCamera(full);
    else return;
    event.preventDefault();
  }
  return <div className="atlas-viewport">
    <svg ref={svg} tabIndex={0} role="group" aria-label={t(onActivate ? "manual.mapControls" : "mapControls")}
      viewBox={`${x - viewW / 2} ${y - viewH / 2} ${viewW} ${viewH}`}
      onPointerDown={start} onPointerMove={move} onPointerUp={end}
      onPointerCancel={end} onLostPointerCapture={end} onKeyDown={navigate}>
      <Terrain atlas={atlas} geography={geography} showGeography={showGeography} territories={territories} showHoldings={showHoldings}
        active={(showHoldings ? territories?.estateAt(selected) : territories?.at(selected))?.id}
        grid={grid} markers={symbols} artUrl={artUrl} id={id} />
      {showLabels && <MapLabels atlas={atlas} labels={labels} geography={geography} markers={symbols}
        bounds={bounds} scale={fitScale * zoom} camera={camera} viewport={viewport} />}
      {strokePath && <path d={strokePath} fill={paintColor} fillOpacity=".85" stroke="white" strokeWidth=".45" pointerEvents="none" />}
      {selected && <path d={hexPath(selected.x, selected.y)} fill="none" stroke="#ffe8aa" strokeWidth="2" vectorEffect="non-scaling-stroke" />}
      {currentHex && <path d={hexPath(currentHex.x, currentHex.y)} fill="none" stroke="#a8e8fd" strokeWidth="2.2" strokeDasharray="4 1.5" vectorEffect="non-scaling-stroke">
        <title>{t("currentHex")}</title>
      </path>}
      {questTargets.map(({ hex, quests }, index) =>
        <QuestHighlight key={hex.x + "," + hex.y} hex={hex} quests={quests} index={index} />)}
    </svg>
    {anchor && <div className="atlas-selection-action" style={{
      left: `clamp(0px, ${anchor.left}px - 100px, 100% - 200px)`,
      top: anchor.top, transform: anchor.above ? "translateY(-100%)" : undefined,
    }}>{selectionAction}</div>}
    {!atlas.tiles.length && <span className="atlas-fog-note">{t("uncharted")}</span>}
    <div className="atlas-zoom" role="group" aria-label={t("zoom")}>
      <button className="icon-btn" type="button" aria-label={t("zoomOut")} disabled={zoom <= 1} onClick={() => stepZoom(1 / 1.35)}><Icon name="minus" /></button>
      <button className="btn small" type="button" title={t("fit")} aria-label={t("fit")} onClick={() => setCamera(full)}>{Math.round(zoom * 100)}%</button>
      <button className="icon-btn" type="button" aria-label={t("zoomIn")} disabled={zoom >= 10} onClick={() => stepZoom(1.35)}><Icon name="plus" /></button>
    </div>
  </div>;
}
