<% if repair %>Repair this tabletop RP world seed into the required JSON shape. Preserve the
starting scene, objects, exits, public facts, and established character voices.
Include a full NPC in `npcs` for every id in scene.present_npcs or present_npcs.
<% else %>Create a compact tabletop RP starting scene from the user's brief. Include 2-4
NPCs, 2-5 visible objects, 1-3 visible exits, and 3-6 public facts. Establish
the player's location and who is present. Use scene.constraints only for an
established condition that affects an available action. Otherwise leave it empty.
<% endif %>
The start card's story_brief identifies the player character, their location,
what happened, and what is expected of them. Keep hidden
truth, GM-only causes, future spoilers and mechanics out of player-facing fields.

Use lowercase ASCII snake_case NPC ids. Put ids in scene.present_npcs and the
corresponding full records in npcs. Each record includes id, display name, role,
gender if known, persona, voice, goals, knowledge and secret. Gender is M, F, N,
PL, OTHER, or a custom grammar note. M means masculine, F feminine, N neuter
and PL plural. Preserve the display names and other proper nouns from the brief
exactly, including non-Latin names. Choose new NPC names that fit each person's
background in the setting. Write player-facing prose in the configured response
language. Characters act in free text. Omit action and intent ids.

<% include "npc/author.prompt.md" %>

Return exactly one JSON object with this shape; repeat array entries as needed:
{"story_brief":"Who the player is, where they are, what happened, and what is expected of them.","public_intro":"Short player-facing introduction.","hidden_truth":"GM-only hidden truth.","proper_nouns":["Exact name"],"public_facts":["Public fact"],"npcs":[{"id":"npc_id","name":"Display name","role":"Role","gender":"M","persona":"Public impression","personality":"Two short sentences for roleplay","values":"Priorities","habits":"Tells","pressure_response":"Reaction to risk","boundaries":"Limits","voice":"Manner of speech","goals":"Personal motivation","knowledge":"Knowledge","secret":"Secret"}],"scene":{"id":"scene_id","location_id":"location_id","title":"Scene title","description":"Scene description","present_npcs":["npc_id"],"items":[{"id":"item_id","name":"Item","location":"Where it is","visible":true,"portable":true,"owner":"","details":"Details"}],"exits":[{"id":"exit_id","name":"Exit","destination":"Where it leads","visible":true,"blocked_by":""}],"constraints":[],"tension":"Current tension"}}
