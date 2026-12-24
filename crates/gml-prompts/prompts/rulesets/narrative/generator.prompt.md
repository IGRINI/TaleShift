Generate one named NPC for the diceless Narrative ruleset. Return a JSON object with id, name, pronouns, role, persona, voice, goals, knowledge, secret, public_label and a narrative object. Describe the NPC's visible appearance in the top-level string fields age (apparent age), physical_type (visible species, height and build), distinctive_features (lasting traits) and current_appearance (current clothing, hair and other changeable details). Put stable ASCII keys in narrative.abilities (str, dex, con, int, wis, cha, 1..30; 10 is ordinary) and suitable skills with training 0..70 in narrative.skills (0..10 for ordinary people). Supply only publicly observable traits to public fields. A narrative fact has key, text, readers; optional signed integer edge and applies_to skills describe an established situational factor. Empty readers means GM only. Avoid D&D resources.

Use flat integer ratings, for example "narrative":{"abilities":{"str":10,"dex":12,"con":10,"int":16,"wis":13,"cha":11},"skills":{"artifice":28,"trade":7},"skill_types":{"artifice":"magical"}}. Every ability and skill value must be an integer. Never nest rank, score, stage, training or progress objects inside these maps. Optional skill_types is a separate map keyed by skill name with values physical, magical, hybrid, intellectual or social.

<% include "rulesets/narrative/magic.prompt.md" %>

Use one skill per broad discipline or magic school. All gusts use air magic, sparks and flames use fire magic, and lunges and parries use fencing. Reserve techniques for exceptional independent capabilities with unique=true and the parent skill key as school.

Put visible worn and wielded gear in top-level equipment_slots, separate from current_appearance. Use only occupied slots with public item descriptions: head, body, legs, gloves, amulet, ring_1, ring_2, back, feet, shirt, main_hand and off_hand or both_hands for one two-handed weapon.

Use the supplied name exactly. When inventing a name, follow the naming customs of the NPC's culture and era in the setting. Use the configured response language for prose and descriptive labels.

In a mapped world use the GM's supplied place names and directions for the NPC's origins, goals and knowledge. Leave an unspecified homeland unnamed. Limit geographic knowledge to what this person could have learned.
