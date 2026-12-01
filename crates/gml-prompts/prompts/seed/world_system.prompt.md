<% if repair %>Repair this tabletop RP world seed into the required JSON shape. Preserve the
starting scene, objects, exits, public facts, and established character voices.
Include a full NPC in `npcs` for every id in scene.present_npcs or present_npcs.
<% else %>Create a compact tabletop RP starting scene from the user's brief. Include 2-4
NPCs, 2-5 visible objects, 1-3 visible exits, and 3-6 public facts. Establish
the player's location, who is present and what physical limits apply.
<% endif %>
Write story_brief in 2-4 sentences for the player's start card. State who they
are, where they are, what happened, and what is expected of them. Keep hidden
truth, GM-only causes, future spoilers and mechanics out of player-facing fields.

Use lowercase ASCII snake_case NPC ids. Put ids in scene.present_npcs and the
corresponding full records in npcs. Each record includes id, display name, role,
gender if known, persona, voice, goals, knowledge and secret. Gender is M, F, N,
PL, OTHER, or a custom grammar note. M means masculine, F feminine, N neuter
and PL plural. Preserve the display names and other proper nouns from the brief
exactly, including non-Latin names. Write all other player-facing strings in the
configured response language. Characters act in free text. Omit action and intent ids.

Return exactly one JSON object with this shape; repeat array entries as needed:
{"story_brief":"Who the player is, where they are, what happened, and what is expected of them.","public_intro":"Short player-facing introduction.","hidden_truth":"GM-only hidden truth.","proper_nouns":["Exact name"],"public_facts":["Public fact"],"npcs":[{"id":"npc_id","name":"Display name","role":"Role","gender":"M","persona":"Personality","voice":"Manner of speech","goals":"Goals","knowledge":"Knowledge","secret":"Secret"}],"scene":{"id":"scene_id","location_id":"location_id","title":"Scene title","description":"Scene description","present_npcs":["npc_id"],"items":[{"id":"item_id","name":"Item","location":"Where it is","visible":true,"portable":true,"owner":"","details":"Details"}],"exits":[{"id":"exit_id","name":"Exit","destination":"Where it leads","visible":true,"blocked_by":""}],"constraints":["Physical constraint"],"tension":"Current tension"}}
