import { createContext, useContext, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import Icon from "./Icon.jsx";
import HouseArms from "./HouseArms.jsx";
import "./politics-journal.css";

const Court = createContext(null);

function Person({ id }) {
  const { people, selectPerson, t } = useContext(Court);
  const person = people.get(id);
  if (!person) return null;
  return <button type="button" className="politics-person" onClick={() => selectPerson(id)}
    title={t("showFamily", { name: person.name })}>
    {person.name}{person.alive === false && <small> · {t("deceased")}</small>}
  </button>;
}

function Pick({ label, rows, selected, onSelect }) {
  return <select className="control" aria-label={label} value={rows.indexOf(selected)}
    onChange={event => onSelect(rows[event.target.selectedIndex].id)}>
    {rows.map((row, i) => <option key={row.id} value={i}>{row.name}</option>)}
  </select>;
}

function Facts({ rows }) {
  const visible = rows.filter(([, value]) => value);
  if (!visible.length) return null;
  return <dl>{visible.map(([label, value], i) => <div key={i}>
    <dt>{label}</dt><dd>{value}</dd>
  </div>)}</dl>;
}

function Strength({ row, fields }) {
  const { t } = useContext(Court);
  return <div className="politics-stats">
    {fields.map(key => Number.isFinite(row[key]) && <span key={key}>
      {t(key)}<b>{key === "standing" && row[key] > 0 ? "+" : ""}{row[key]}</b>
    </span>)}
  </div>;
}

function Relations({ group, index }) {
  const { t, relations } = useContext(Court);
  const ties = relations.filter(row => row.a === group.id || row.b === group.id)
    .map(row => [index.get(row.a === group.id ? row.b : row.a), row.status])
    .filter(([other]) => other);
  if (!ties.length) return null;
  return <div className="politics-ties">
    <h4>{t("diplomacy")}</h4>
    {ties.map(([other, status]) => <div key={other.id}>
      <span>{other.name}</span><b data-relation={status}>{t("relations." + status)}</b>
    </div>)}
  </div>;
}

function Estates({ rows }) {
  const { t, people, houses, onShowMap, currentEstate } = useContext(Court);
  if (!rows.length) return null;
  return <div className="politics-estates">
    <h4>{t("holdings")}</h4>
    {rows.map(row => {
      const { hex } = row;
      const canShow = onShowMap && Number.isInteger(hex?.x) && Number.isInteger(hex?.y) && hex.x >= 0 && hex.y >= 0;
      return <div key={row.id}>
        <div>
          <strong>{row.name}</strong>
          {row.id === currentEstate && <span className="politics-here">{t("here")}</span>}
          <p>{[row.title, houses.get(row.house_id)?.name, people.get(row.holder_id)?.name].filter(Boolean).join(" · ")}</p>
        </div>
        {canShow && <button className="quest-hex" type="button" onClick={() => onShowMap(hex)}
          aria-label={t("locate", { name: row.name })}>
          <Icon name="map" size={14} />{hex.x}, {hex.y}
        </button>}
      </div>;
    })}
  </div>;
}

function Hero({ realms, estates }) {
  const { t, people, houses } = useContext(Court);
  const hero = people.get("player");
  if (!hero) return null;
  const roles = realms.flatMap(realm => [
    ...(realm.ruler_id === hero.id ? [[t("ruler"), realm.name]] : []),
    ...(realm.offices || []).filter(office => office.person_id === hero.id).map(office => [office.title, realm.name]),
  ]);
  return <section className="politics-hero">
    <h3>{t("hero")}</h3>
    <Facts rows={[
      [t("rank"), hero.title], [t("house"), houses.get(hero.house_id)?.name], ...roles,
      ...Array.from(houses.values()).filter(h => h.head_id === hero.id).map(h => [t("head"), h.name]),
    ]} />
    <Estates rows={estates.filter(row => row.holder_id === hero.id)} />
  </section>;
}

function Government({ realm, realms }) {
  const { t, people, houses, currentState } = useContext(Court);
  const ruler = people.get(realm.ruler_id);
  const heirs = (realm.heirs || []).filter(id => people.has(id));
  return <section className="politics-card">
    <h3>{realm.name}{realm.id === currentState && <span className="politics-here">{t("here")}</span>}</h3>
    <p>{t("forms." + realm.form)}</p>
    <Facts rows={[
      [t("capital"), realm.capital],
      [ruler?.title || t("ruler"), ruler && <Person id={ruler.id} />],
      [t("house"), houses.get(ruler?.house_id)?.name],
      [t("succession"), realm.succession],
      [t("heirs"), heirs.length > 0 && <ol>{heirs.map(id => <li key={id}><Person id={id} /></li>)}</ol>],
      [t("council"), realm.council],
      ...(realm.offices || []).map(office => [office.title, people.has(office.person_id) && <Person id={office.person_id} />]),
    ]} />
    <Strength row={realm} fields={["army", "treasury"]} />
    {!!realm.laws?.length && <details>
      <summary>{t("laws")}</summary><ul>{realm.laws.map((law, i) => <li key={i}>{law}</li>)}</ul>
    </details>}
    <Relations group={realm} index={realms} />
  </section>;
}

function House({ house, residents }) {
  const { t, people, houses } = useContext(Court);
  const members = residents.filter(person => person.house_id === house.id && person.id !== house.head_id);
  const vassals = Array.from(houses.values()).filter(row => row.overlord_id === house.id);
  return <details className="politics-card politics-house">
    <summary>
      <HouseArms blazon={house.blazon} />
      <div><h4>{house.name}</h4>{house.motto && <p>{house.motto}</p>}</div>
      <Icon name="chevron-down" size={15} />
    </summary>
    <div>
      <Strength row={house} fields={["wealth", "army", "influence", "standing"]} />
      <Facts rows={[
        [t("arms"), house.arms], [t("seat"), house.seat],
        [t("head"), people.has(house.head_id) && <Person id={house.head_id} />],
        [t("members"), members.length > 0 && <div className="politics-names">
          {members.map(person => <Person key={person.id} id={person.id} />)}
        </div>],
        [t("overlord"), houses.get(house.overlord_id)?.name],
        [t("vassals"), vassals.map(row => row.name).join(", ")],
        [t("tradition"), house.tradition], [t("goal"), house.goal],
      ]} />
      <Relations group={house} index={houses} />
    </div>
  </details>;
}

function Family({ person, residents, ref }) {
  const { people, houses, t, selectPerson } = useContext(Court);
  const parents = (person.parents || []).filter(id => people.has(id));
  const children = residents.filter(row => row.parents?.includes(person.id));
  const spouse = people.get(person.spouse_id) || residents.find(row => row.spouse_id === person.id);
  const description = [person.title, houses.get(person.house_id)?.name, person.alive === false && t("deceased")].filter(Boolean);
  return <section className="politics-family" ref={ref} tabIndex={-1}>
    <h3>{t("family")}</h3>
    <Pick label={t("person")} rows={residents} selected={person} onSelect={selectPerson} />
    <div className="politics-tree">
      {parents.length > 0 && <div>
        <span>{t("parents")}</span>{parents.map(id => <Person key={id} id={id} />)}
      </div>}
      <div className="politics-focus">
        <strong>{person.name}</strong>
        {!!description.length && <p>{description.join(" · ")}</p>}
        {spouse && <div><span>{t("spouse")}</span> <Person id={spouse.id} /></div>}
      </div>
      {children.length > 0 && <div>
        <span>{t("children")}</span>{children.map(row => <Person key={row.id} id={row.id} />)}
      </div>}
    </div>
    {!parents.length && !children.length && !spouse && <p>{t("noKin")}</p>}
  </section>;
}

function indexById(rows) {
  return new Map(rows.map(row => [row.id, row]));
}

export default function PoliticsJournal({ politics, onShowMap }) {
  const { t } = useTranslation(["game", "atlas"], { keyPrefix: "politics", nsMode: "fallback" });
  const [stateId, setStateId] = useState(null);
  const [personId, setPersonId] = useState(null);
  const family = useRef(null);
  const { governments = [], people: residents = [], estates = [], relations = [], events = [],
    current_state_id: currentState, current_estate_id: currentEstate } = politics;
  const realms = indexById(governments);
  const realm = realms.get(stateId) || realms.get(currentState) || governments[0];
  const houses = indexById(politics.houses || []);
  const people = indexById(residents);
  const person = people.get(personId) || people.get(realm?.ruler_id) || people.get("player") || residents[0];
  const local = row => !realm || row.state_id === realm.id;
  const families = Array.from(houses.values()).filter(local);
  function selectPerson(id) {
    setPersonId(id);
    family.current.focus({ preventScroll: true });
    family.current.scrollIntoView({ block: "nearest" });
  }
  return <Court.Provider value={{ t, people, houses, relations, currentState, currentEstate, selectPerson, onShowMap }}>
    <div className="politics-list">
      <Hero realms={governments} estates={estates} />
      {governments.length > 1 && <Pick label={t("realm")} rows={governments} selected={realm}
        onSelect={id => { setStateId(id); setPersonId(null); }} />}
      {realm ? <Government realm={realm} realms={realms} /> : <p>{t("empty")}</p>}
      {families.length > 0 && <section>
        <h3>{t("houses")}</h3>
        {families.map(house => <House key={house.id} house={house} residents={residents} />)}
      </section>}
      <Estates rows={estates.filter(local)} />
      {person && <Family ref={family} person={person} residents={residents} />}
      {events.length > 0 && <section className="politics-news">
        <h3>{t("news")}</h3>
        {events.map((event, i) => <div key={i}><span>{t("day", { day: event.day })}</span>{event.text}</div>)}
      </section>}
    </div>
  </Court.Provider>;
}
