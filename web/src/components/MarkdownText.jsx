import { memo, useContext, useId, useMemo } from "react";
import ReactMarkdown from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import { useTranslation } from "react-i18next";
import i18n from "../i18n/index.js";
import { DEFAULT_LANGUAGE } from "../i18n/catalog.js";
import Tooltip from "./Tooltip.jsx";
import ImageThumbnail, { ZoomableImage } from "./ImagePreview.jsx";
import { EntityRegistryContext, canonicalKind, resolveEntity } from "../entityContext.js";
import { localizeEntityMetaRow, localizeEntitySubtitle } from "../entityTooltipLocale.js";

const SCHEME_RE = /^[a-z][a-z0-9+.-]*:/i;
const SAFE_ABSOLUTE_RE = /^(https?:|mailto:)/i;
const SAFE_IMAGE_ABSOLUTE_RE = /^https?:/i;
const ENTITY_KIND_LABEL_KEYS = {
  npc: "markdown.entityKinds.npc",
  loc: "markdown.entityKinds.loc",
  item: "markdown.entityKinds.item",
  note: "markdown.entityKinds.note",
};

const ENTITY_RE = /(?<!\\)\[\[([a-z][a-z0-9_-]*):([^\]|\n]+?)(?:\\?\|([^\]\n]+))?\]\]/gi;

function entityColor(kind, entity) {
  // Color is data-driven: a per-entity color from the card wins; otherwise a
  // centralized theme token per kind. No name-based color table.
  if (entity?.color) return entity.color;
  if (kind === "loc") return "var(--entity-loc)";
  if (kind === "item") return "var(--entity-item)";
  if (kind === "note") return "var(--entity-note)";
  return "var(--entity-unknown)";
}

function EntityTooltip({ entity, kind, id, label }) {
  const { t } = useTranslation("game");
  const typeLabelKey = ENTITY_KIND_LABEL_KEYS[kind];
  const typeLabel = typeLabelKey ? t(typeLabelKey) : kind || t("markdown.entityFallback");
  const title = entity?.title || entity?.name || label || id;
  const subtitle = localizeEntitySubtitle(t, entity, typeLabel);
  const description = entity?.description || entity?.text || "";
  const meta = Array.isArray(entity?.meta) ? entity.meta.map((row) => localizeEntityMetaRow(t, row)) : [];
  const portraitUrl = entity?.portrait_url || "";
  return (
    <div className="entity-tip">
      <div className={"entity-tip-top" + (portraitUrl ? " has-portrait" : "")}>
        {portraitUrl && (
          <ZoomableImage
            portrait
            className="entity-tip-portrait"
            src={portraitUrl}
            alt={title}
            title={title}
            loading="lazy"
          />
        )}
        <div className="entity-tip-head">
          <span>{typeLabel}</span>
          <b style={{ color: entityColor(kind, entity) }}>{title}</b>
          {subtitle && <em>{subtitle}</em>}
        </div>
      </div>
      {description && <div className="entity-tip-desc">{description}</div>}
      {meta.length > 0 && (
        <div className="entity-tip-meta">
          {meta.map((row, idx) => (
            <div key={idx}>
              <span>{row.label}</span>
              <b>{row.value}</b>
            </div>
          ))}
        </div>
      )}
      {!entity && <div className="entity-tip-desc muted">{t("markdown.noEntityData")}</div>}
    </div>
  );
}

function EntityRef({ kind, entityId, children }) {
  const registry = useContext(EntityRegistryContext);
  const entity = resolveEntity(registry, kind, entityId);
  const label = children || entity?.label || entity?.name || entityId;
  return (
    <Tooltip
      className={["entity-ref", `entity-ref-${kind}`, entity ? "" : "missing"].filter(Boolean).join(" ")}
      tipClassName="entity-tip-wrap"
      pinnable
      content={<EntityTooltip entity={entity} kind={kind} id={entityId} label={label} />}
    >
      <span style={{ "--entity-color": entityColor(kind, entity) }}>
        {/[~*_`]/.test(label) ? (
          <ReactMarkdown remarkPlugins={inlinePlugins} allowedElements={labelElements} unwrapDisallowed>
            {label}
          </ReactMarkdown>
        ) : label}
      </span>
    </Tooltip>
  );
}

const WORD_CHAR_RE = /[\p{L}\p{N}_]/u;

function interfaceLocale() {
  return i18n.resolvedLanguage || i18n.language || DEFAULT_LANGUAGE;
}

function isWordChar(ch) {
  return Boolean(ch && WORD_CHAR_RE.test(ch));
}

function hasTextBoundary(src, start, end) {
  return !isWordChar(src[start - 1]) && !isWordChar(src[end]);
}

function addUniqueName(rows, value) {
  const clean = String(value || "").trim();
  if (clean) rows.push(clean);
}

function addRussianNameForms(rows, name) {
  const clean = String(name || "").trim();
  if (!/[а-яё]/i.test(clean) || clean.length < 3) return;
  const lower = clean.toLocaleLowerCase("ru-RU");
  if (/[ая]$/iu.test(lower)) {
    const stem = clean.slice(0, -1);
    addUniqueName(rows, `${stem}ы`);
    addUniqueName(rows, `${stem}е`);
    addUniqueName(rows, `${stem}у`);
    addUniqueName(rows, `${stem}ой`);
    return;
  }
  if (/ий$/iu.test(lower)) {
    const stem = clean.slice(0, -2);
    addUniqueName(rows, `${stem}ия`);
    addUniqueName(rows, `${stem}ию`);
    addUniqueName(rows, `${stem}ием`);
    return;
  }
  if (/й$/iu.test(lower)) {
    const stem = clean.slice(0, -1);
    addUniqueName(rows, `${stem}я`);
    addUniqueName(rows, `${stem}ю`);
    addUniqueName(rows, `${stem}ем`);
    return;
  }
  if (/ь$/iu.test(lower)) {
    const stem = clean.slice(0, -1);
    addUniqueName(rows, `${stem}я`);
    addUniqueName(rows, `${stem}ю`);
    addUniqueName(rows, `${stem}ем`);
    addUniqueName(rows, `${stem}и`);
    return;
  }
  addUniqueName(rows, `${clean}а`);
  addUniqueName(rows, `${clean}у`);
  addUniqueName(rows, `${clean}ом`);
  addUniqueName(rows, `${clean}е`);
}

function entityAliases(entity, local) {
  const names = [];
  const known = entity.known_name ?? (entity.public_label ? "" : entity.name);
  const visible = known || entity.label || entity.name || entity.title || "";
  const name = visible.split(/[,;(]|\s+[—–-]\s+/u, 1)[0].trim();
  const parts = name.split(/\s+/);
  if (parts.length === 2 && parts.every(part => /^\p{Lu}[\p{L}'’-]+$/u.test(part))) {
    names.push(name, ...parts);
  } else if (known || local) {
    addUniqueName(names, name);
  }
  if (local) {
    const aliases = Array.isArray(entity.aliases) ? entity.aliases : [];
    for (const label of [entity.label, entity.title, entity.name, entity.public_label, ...aliases]) {
      addUniqueName(names, label);
    }
  }
  for (const name of [...names]) addRussianNameForms(names, name);
  return names;
}

function autoEntityCandidates(registry) {
  const scene = registry?.scene;
  const present = new Set(scene?.present_npcs || []);
  const matches = new Map();
  for (const entity of Object.values(registry?.byKey || {})) {
    const kind = canonicalKind(entity?.kind || entity?.type);
    if (kind !== "npc") continue;
    const where = scene?.npc_whereabouts?.[entity.id];
    const local = present.has(entity.id) || (
      scene?.location_id && where?.location_id === scene.location_id && where.status === "known"
    );
    for (const label of entityAliases(entity, local)) {
      if (label.length < 3) continue;
      const needle = label.toLocaleLowerCase(interfaceLocale());
      if (!matches.has(needle)) matches.set(needle, { entity, kind, label, needle });
      else if (matches.get(needle)?.entity !== entity) matches.set(needle, null);
    }
  }
  return [...matches.values()].filter(Boolean).sort((a, b) => b.label.length - a.label.length);
}

function findNextEntityMatch(line, start, candidates) {
  const haystack = line.toLocaleLowerCase(interfaceLocale());
  let best = null;
  for (const candidate of candidates) {
    let from = start;
    while (from < line.length) {
      const index = haystack.indexOf(candidate.needle, from);
      if (index === -1) break;
      const end = index + candidate.label.length;
      if (hasTextBoundary(line, index, end)) {
        if (!best || index < best.index || (index === best.index && candidate.label.length > best.candidate.label.length)) {
          best = { index, end, candidate };
        }
        break;
      }
      from = index + 1;
    }
  }
  return best;
}

function entityNode(kind, entityId, label) {
  return {
    type: "text",
    value: label,
    data: { hName: "game-entity", hProperties: { kind, entityId } },
  };
}

function appendProse(nodes, value, candidates) {
  let pos = 0;
  while (pos < value.length && candidates.length) {
    const match = findNextEntityMatch(value, pos, candidates);
    if (!match) break;
    if (match.index > pos) nodes.push({ type: "text", value: value.slice(pos, match.index) });
    const { kind, entity } = match.candidate;
    nodes.push(entityNode(kind, entity.id, value.slice(match.index, match.end)));
    pos = match.end;
  }
  if (pos < value.length) nodes.push({ type: "text", value: value.slice(pos) });
}

function prepareEntities(source, candidates) {
  const refs = [];
  let marker = "\uE000";
  while (source.includes(marker)) marker += marker;
  const pattern = new RegExp(marker + "(\\d+)" + marker, "g");
  const markdown = source.replace(ENTITY_RE, (literal, kind, id, label) => {
    const index = refs.length;
    refs.push({ literal, kind: canonicalKind(kind), id: id.trim(), label: (label || id).trim() });
    return marker + index + marker;
  });

  function expand(node, inLink = false) {
    if (node.type === "text" && !inLink) {
      const nodes = [];
      let pos = 0;
      for (const match of node.value.matchAll(pattern)) {
        const ref = refs[match[1]];
        if (!ref) continue;
        appendProse(nodes, node.value.slice(pos, match.index), candidates);
        nodes.push(entityNode(ref.kind, ref.id, ref.label));
        pos = match.index + match[0].length;
      }
      appendProse(nodes, node.value.slice(pos), candidates);
      return nodes;
    }
    if (refs.length) {
      for (const key of ["value", "url", "title", "alt", "lang", "meta"]) {
        if (typeof node[key] !== "string") continue;
        node[key] = node[key].replace(pattern, (token, index) => {
          const ref = refs[index];
          return ref ? (inLink || key === "alt" ? ref.label : ref.literal) : token;
        });
      }
    }
    if (node.children) {
      const link = inLink || node.type === "link" || node.type === "linkReference";
      node.children = node.children.flatMap(child => expand(child, link));
    }
    return node;
  }

  const plugin = () => tree => expand(tree);
  return { markdown, plugins: refs.length || candidates.length ? [plugin] : [] };
}

function inlineOnly() {
  this.data("micromarkExtensions").push({
    disable: { null: [
      "blockQuote", "codeFenced", "codeIndented", "definition", "headingAtx", "htmlFlow",
      "list", "setextUnderline", "table", "thematicBreak", "gfmFootnoteDefinition",
    ] },
  });
}

const blockPlugins = [remarkGfm, remarkBreaks];
const inlinePlugins = [...blockPlugins, inlineOnly];
const labelElements = ["strong", "em", "del", "code"];

function safeUrl(value, key) {
  const href = value.trim();
  const allowed = key === "src" ? SAFE_IMAGE_ABSOLUTE_RE : SAFE_ABSOLUTE_RE;
  if (/^[\\/]{2}/.test(href) || (SCHEME_RE.test(href) && !allowed.test(href))) return "";
  return href;
}

function MarkdownLink({ node, href, children, ...props }) {
  if (!href) return children;
  if (href.startsWith("#")) return <a href={href} {...props}>{children}</a>;
  return <a href={href} target="_blank" rel="noreferrer" {...props}>{children}</a>;
}

function MarkdownImage({ src, alt, title, node }) {
  if (!src) return alt || null;
  if (node.properties.linked) return <img src={src} alt={alt} title={title} loading="lazy" />;
  return <ImageThumbnail src={src} alt={alt} caption={title || alt} />;
}

function MarkdownTable({ children }) {
  return <div className="md-table"><table>{children}</table></div>;
}

function adaptHtml({ prefix }) {
  function visit(node, inLink = false) {
    if (node.type === "raw" && /^<br\s*\/?>$/i.test(node.value)) {
      return { type: "element", tagName: "br", properties: {}, children: [] };
    }
    if (node.tagName === "img" && inLink) node.properties.linked = true;
    if (node.properties?.id === "footnote-label") node.properties.id = prefix + "label";
    if (node.properties?.dataFootnoteRef) node.properties.ariaDescribedBy = [prefix + "label"];
    if (node.children) node.children = node.children.map(child => visit(child, inLink || node.tagName === "a"));
    return node;
  }
  return tree => visit(tree);
}

const components = {
  "game-entity": EntityRef,
  a: MarkdownLink,
  img: MarkdownImage,
  table: MarkdownTable,
};
const inlineComponents = { ...components, p: ({ children }) => children };

const MarkdownBody = memo(function MarkdownBody({ children, inline = false }) {
  const { t, i18n } = useTranslation("game");
  const registry = useContext(EntityRegistryContext);
  const candidates = useMemo(() => autoEntityCandidates(registry), [registry, i18n.resolvedLanguage]);
  const prefix = "md-" + useId() + "-";
  const text = String(children ?? "");
  if (!text.trim()) return t("markdown.empty");
  const { markdown, plugins: entityPlugins } = prepareEntities(text, candidates);
  const plugins = inline ? inlinePlugins : blockPlugins;
  return (
    <ReactMarkdown
      remarkPlugins={[...plugins, ...entityPlugins]}
      remarkRehypeOptions={{
        clobberPrefix: prefix,
        footnoteLabel: t("markdown.footnotes"),
        footnoteBackLabel: t("markdown.backToReference"),
      }}
      rehypePlugins={[[adaptHtml, { prefix }]]}
      components={inline ? inlineComponents : components}
      urlTransform={safeUrl}
    >
      {markdown}
    </ReactMarkdown>
  );
});

export function MarkdownInline({ children }) {
  return <MarkdownBody inline>{children}</MarkdownBody>;
}

export default function MarkdownText({ children, className = "" }) {
  return (
    <div className={["md", className].filter(Boolean).join(" ")}>
      <MarkdownBody>{children}</MarkdownBody>
    </div>
  );
}
