import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { characterPortraitUrl, worldCoverUrl } from "../libraryCatalog.js";
import { portraitPreview } from "../portraitPreview.js";
import {
  characterMeta, characterTitle, storyDescription, storyTitle, worldPreview, worldTitle,
} from "./WizCard.jsx";
import Icon from "./Icon.jsx";

const sections = { classics: "book", loose: "users", lost: "alert" };

function tint(id) {
  let hash = 0;
  for (const letter of String(id)) hash = (hash * 31 + letter.codePointAt(0)) >>> 0;
  return "a" + hash % 5;
}

function PackageImage({ src, lazy = true, children }) {
  const [failed, setFailed] = useState("");
  if (!src || failed === src) return children;
  return <img key={src} src={src} alt="" loading={lazy ? "lazy" : "eager"} onError={() => setFailed(src)} />;
}

export function Avatar({ hero }) {
  const { t } = useTranslation("library");
  return <span aria-hidden="true" className={`lib-avatar ${tint(hero.id)}`}>
    <PackageImage src={portraitPreview(characterPortraitUrl(hero))}>{Array.from(characterTitle(hero, t))[0]}</PackageImage>
  </span>;
}

function Art({ world, land = false }) {
  return (
    <div className={`lib-art ${tint(world.id)}${land ? " lib-land" : ""}`} aria-hidden="true">
      <PackageImage src={worldCoverUrl(world)} lazy={land}><Icon name="globe" size={40} /></PackageImage>
    </div>
  );
}

function WorldText({ world, cover = false }) {
  const { t } = useTranslation("library");
  const title = worldTitle(world, t);
  const meta = [world.genre, world.world_lore?.genre, world.tone, world.world_lore?.tone]
    .find(text => typeof text === "string" && text.trim());
  const description = [worldPreview(world), world.public_premise, world.world_lore?.public_premise, world.world_size]
    .find(text => typeof text === "string" && text.trim() && ![title, meta].includes(text.trim()));
  return <>
    <small>{meta || t("entities.world")}</small>
    <div className="lib-row">
      <h2>{title}</h2>
      {cover && <><span className="lib-fill" /><Icon name="arrow-right" size={19} /></>}
    </div>
    <p>{description || t("cards.noDescription")}</p>
  </>;
}

export function Gallery({ catalog, navigate }) {
  const { t } = useTranslation("library");
  return (
    <div className="lib-shelf">
      <div className="lib-sect"><h3>{t("gallery.worlds")}</h3><span className="lib-num">{catalog.worlds.length}</span></div>
      {catalog.worlds.length ? (
        <div className="lib-covers">
          {catalog.worlds.map(({ world, stories, characters }) => (
            <button type="button" className="lib-cover" key={world.id}
              onClick={() => navigate({ section: "world", worldId: String(world.id) })}>
              <Art world={world} land />
              <div className="lib-summary">
                <WorldText world={world} cover />
                <div className="lib-nums">
                  {t("gallery.storyCount", { count: stories.length })}<i>·</i>
                  {t("gallery.characterCount", { count: characters.length })}
                </div>
              </div>
            </button>
          ))}
        </div>
      ) : <p className="lib-empty">{t("empty.worldsText")}</p>}
      <div className="lib-extras">
        {Object.entries(sections).map(([section, icon]) => {
          const group = catalog[section];
          const count = group.stories.length + group.characters.length;
          if (!count && section === "lost") return null;
          return (
            <button key={section} className={section === "lost" ? "lib-lost" : undefined} type="button" onClick={() => navigate({ section })}>
              <Icon name={icon} />{t(`gallery.${section}`)}<span className="lib-fill" /><small>{count}</small>
            </button>
          );
        })}
      </div>
    </div>
  );
}

export function More({ title, onClick, glass = false, disabled = false }) {
  const { t } = useTranslation("library");
  const label = t("cards.more", { title });
  return (
    <button type="button" className={glass ? "lib-glass" : "lib-icon"} aria-label={label} title={label}
      aria-haspopup="dialog" disabled={disabled} onClick={onClick}>
      <Icon name="dots" />
    </button>
  );
}

function Story({ story, heroes, world, unavailable, open, onToggle, selected, actions }) {
  const { t } = useTranslation("library");
  const ref = useRef(null);
  const title = storyTitle(story, t);
  const description = storyDescription(story);
  const procedural = story.procedural || story.kind === "procedural";
  const canCreate = !unavailable && !procedural;
  const expandable = canCreate || heroes.length > 0;
  const Trigger = expandable ? "button" : "div";
  const triggerProps = expandable ? { type: "button", "aria-expanded": open, onClick: onToggle } : {};
  const statusIcon = unavailable ? "alert" : "sparkles";
  const addLabel = t("gallery.addToStory", { title });
  useEffect(() => {
    if (selected) ref.current?.scrollIntoView({ block: "nearest" });
  }, [selected]);
  return (
    <section ref={ref} className={open && expandable ? "lib-story open" : "lib-story"}>
      <div className="lib-row">
        <Trigger className="lib-storybtn" {...triggerProps}>
          <Icon name={expandable ? (open ? "chevron-down" : "chevron-right") : statusIcon} size={15} />
          <div>
            <b>{title}</b>
            {!canCreate && <small>{t(unavailable ? "cards.worldUnavailable" : "badges.procedural")}</small>}
            {description && <p>{description}</p>}
          </div>
        </Trigger>
        {!unavailable && <button type="button" className="lib-primary" disabled={actions.locked}
          onClick={() => actions.play(story, "story")}>
          <Icon name="play" />{t("actions.play")}
        </button>}
        <More title={title} disabled={actions.locked} onClick={() => actions.menu("story", story)} />
      </div>
      {open && expandable ? (
        <div className="lib-cast">
          <small>{t("gallery.cast")}</small>
          {heroes.map(hero => (
            <button key={hero.id} type="button" className="lib-chip" aria-haspopup="dialog"
              onClick={() => actions.menu("character", hero)}>
              <Avatar hero={hero} />{characterTitle(hero, t)}
            </button>
          ))}
          {canCreate && <button type="button" className="lib-addcircle" title={addLabel} aria-label={addLabel}
            disabled={actions.locked} onClick={() => actions.create("character", {
              worldId: world ? String(world.id) : "", storyId: String(story.id),
            })}>
            <Icon name="plus" size={14} />
          </button>}
        </div>
      ) : heroes.length > 0 && (
        <button type="button" className="lib-names" onClick={onToggle}>
          <Icon name="users" size={14} />{heroes.map(c => characterTitle(c, t)).join(" · ")}
        </button>
      )}
    </section>
  );
}

export function HeroRow({ hero, origin, show }) {
  const { t } = useTranslation("library");
  const name = characterTitle(hero, t);
  const meta = characterMeta(hero, t);
  return (
    <button type="button" className="lib-hero" onClick={() => show("character", hero)} aria-haspopup="dialog">
      <Avatar hero={hero} />
      <div><b>{name}</b><small>{[meta !== name && meta, origin].filter(Boolean).join(" · ")}</small></div>
      <span className="lib-fill" /><Icon name="chevron-right" size={14} />
    </button>
  );
}

export function Collection({ catalog, location, group, actions, origin, navigate }) {
  const { t } = useTranslation("library");
  const { world, stories, characters } = group;
  const { section, tab, storyId } = location;
  const heroesTab = tab === "characters";
  const firstStory = stories.some(story => String(story.id) === storyId) ? storyId : String(stories[0]?.id ?? "");
  const expanded = location.expanded ?? [firstStory];
  const residents = section === "lost"
    ? characters.filter(hero => !catalog.byStory.has(String(hero.story_ref?.id ?? "")))
    : characters;
  const kind = heroesTab ? "character" : "story";

  function toggleStory(id) {
    const closing = expanded.includes(id);
    navigate({
      ...location,
      expanded: closing ? expanded.filter(value => value !== id) : [...expanded, id],
      storyId: closing ? undefined : id,
    });
  }

  return (
    <div className="lib-single">
      <button type="button" className="lib-back" onClick={() => navigate(null)}>
        <Icon name="arrow-left" />{t("gallery.back")}
      </button>
      {world ? <>
        <div className="lib-banner">
          <Art world={world} />
          <div className="lib-covertext"><WorldText world={world} /></div>
          <More glass title={worldTitle(world, t)} disabled={actions.locked} onClick={() => actions.menu("world", world)} />
        </div>
        <div className="lib-subnav">
          {["stories", "characters"].map(key => (
            <button type="button" key={key} className={(tab || "stories") === key ? "active" : ""}
              aria-pressed={(tab || "stories") === key} onClick={() => navigate({ ...location, tab: key })}>
              <Icon name={key === "stories" ? "book" : "users"} />{t(`filters.${key}`)} · {group[key].length}
            </button>
          ))}
          <span className="lib-fill" />
          <button type="button" className="lib-sub" disabled={actions.locked}
            onClick={() => actions.create(kind, { worldId: String(world.id) })}>
            <Icon name="plus" size={15} />{t(`entities.${kind}`)}
          </button>
        </div>
      </> : (
        <div className="lib-other">
          <h2>{t(`gallery.${section}`)}</h2>
          <p>{t(`gallery.${section}Note`)}</p>
          {section === "loose" && (
            <button type="button" className="lib-sub" disabled={actions.locked}
              onClick={() => actions.create("character", { standalone: true })}>
              <Icon name="plus" size={15} />{t("entities.character")}
            </button>
          )}
        </div>
      )}
      {(world ? !heroesTab : section !== "loose") && (
        <div className="lib-stories">
          {stories.map(story => (
            <Story key={story.id} story={story} heroes={catalog.byStory.get(String(story.id)) || []}
              world={world} unavailable={section === "lost"} open={expanded.includes(String(story.id))}
              onToggle={() => toggleStory(String(story.id))}
              selected={storyId === String(story.id)} actions={actions} />
          ))}
          {!stories.length && section !== "lost" && (
            <p className="lib-empty">{t(world ? "gallery.noStories" : "gallery.noClassics")}</p>
          )}
          {world && (
            <button type="button" className="lib-free" disabled={actions.locked} onClick={() => actions.playFree(world)}>
              <Icon name="sparkles" />{t("gallery.free")}<small>{t("gallery.freeNote")}</small>
              <span className="lib-fill" /><Icon name="arrow-right" />
            </button>
          )}
        </div>
      )}
      {(world ? heroesTab : section !== "classics") && (
        <div className="lib-residents">
          {residents.map(hero => <HeroRow key={hero.id} hero={hero} origin={origin(hero)} show={actions.menu} />)}
          {!residents.length && section !== "lost" && (
            <p className="lib-empty">{t(world ? "gallery.noHeroes" : "gallery.noLoose")}</p>
          )}
        </div>
      )}
    </div>
  );
}
