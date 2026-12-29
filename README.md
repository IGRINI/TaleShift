# TaleShift

English | [Русский](README.ru.md)

TaleShift is a desktop application for role-playing games with an AI game master. The game master describes the world, plays out scenes, and invokes dedicated AI characters, while the application preserves the story, character state, and world memory between turns.

You can use the project as a ready-to-run desktop application or start it in server mode and open it in a browser. The primary language model is connected separately through Codex OAuth, SuperGrok OAuth, or an OpenAI-compatible API.

The current version is `0.1.0`. The project is under active development and currently targets Windows.

## What TaleShift can do

TaleShift uses **Narrative** for all campaigns and library content. D&D is retired. Existing D&D saves and packages stay on disk and are excluded from play, search and import.

Open a world cover in the **Library** to browse its stories and characters. Expand a story to see its heroes or create a character for that story. Create a hero on the world's **Characters** tab to use the world alone as their starting point. You can still choose heroes from other worlds when starting a game. The gallery also lists self-contained adventures, independent characters and any packages whose original world or story is missing.

In the world studio, tell the architect where the continents lie, who lives on each and which landscapes dominate. For example, ask for a volcanic demon homeland in the center, surrounded by human lowlands, elven forests and dwarven canyonlands. The hex map places the continents, biomes and settlements accordingly. When illustration is enabled, the artist receives their mapped positions, colors and architectural styles.

When creating a world, set the density of cities and villages independently from dungeons and ruins. Both values are per 1,000 land hexes. The form estimates totals for the whole map. Increasing dungeon and ruin density keeps settlements in place. During play the illustration covers explored hexes. Site markers and labels appear when discovered.

New place names follow the GM response language. Ask the world architect to reshape terrain. It moves existing places with their names and IDs intact. Redrawing the illustration leaves the geography unchanged. For individual edits, enable developer mode and **World map editor** under **Settings → Developer**. Select a library world on the map and expand **Debug**. Each existing campaign keeps its own map. See the [campaign migration guide](docs/CAMPAIGN_ATLAS_MIGRATION.md) for damaged saves.

Ask the story architect to open near a village ruled by a particular faction, or the character architect to find a hometown with a harbor. They look up places on the world map. If a plot needs a new dungeon, the architect can add it near an existing settlement and tie the opening to that location. Each place has a public description and private notes for the GM and story author. During play the GM updates the campaign’s own map as events change its places.

To illustrate a saved map with another model, download its prompt and reference from the world studio or the world map. The ZIP contains the English prompt in `map-prompt.txt` and the matching `map-reference.png`. Give both to the image model and keep the reference's framing so the hexes and settlements line up. Upload the finished PNG, JPEG or WebP as the map illustration. Export and upload work with built-in image generation turned off. TaleShift translates map descriptions using the configured prompt model. If that model is unavailable or returns an incomplete translation, drawing and ZIP export retry with the text model selected for the map. This can send the map descriptions to a different provider.

In **Narrative**, try *The Blackwood Crossing*. Play the ferrymaster facing an orc at the landing. The GM compares established abilities, training and circumstances, and the decision journal records each contested outcome. The **Bestiary** tab lets you edit creatures, organize them into named collections, set a collection's art style, share illustrated sets and assign creatures to a world.

In any ruleset, ask an adventurers’ guild about work or speak to an NPC who needs help. Open the **Quest journal** on the right to compare the offers, check the destination, difficulty and payment, and accept a job. The journal tracks your arrival and completed objectives as you play.

Open **Reputation & politics → Reputation** beside the quest journal. Standing with a faction or state ranges from −100 to +100. Fame in each state grows from 0 to 100, even for an infamous hero. Guild members receive their organization's reports and locals may recognize the hero from stories. NPCs weigh these accounts against personal experience. Recent changes show which deeds earned each response.

Completing a contract earns 3, 6, 10 or 15 points with its faction depending on difficulty. Failure costs half as many points, rounded up. Public outcomes also affect the state where the hero did the work. Confidential jobs stay within the faction. Starting at +25 the faction adds 10% to base pay for new contracts, rising to 20% at +60. At −25 it cuts pay by 10% and at −60 it stops offering work. Hostile authorities may pursue the hero. Existing offers keep their original terms. Older campaigns get credit for recognizable guild contracts in their journals without paying rewards again.

Turn on **Political borders** on the world map. Cities and villages govern nearby land within their region by overland distance. Seas separate territories. Land without a path to a governed settlement falls under the region's ruler if it has one. Independent settlements remain neutral. Fog of war limits the layer to revealed hexes of known states. Select a state in the legend to find it on the map.

In **Government & houses**, choose a state. Select a ruler to explore the family tree or expand a house to see its interests, arms, vassals and relations. On the map, **Holdings** shows the territory around known settlements. The library map shows the founding arrangement. Conquests, appointments and player decisions stay in their own campaign.

The first time a campaign loads, TaleShift builds its courts from the map and public lore. It uses the map seed to fill in missing names and kinship, with a council as the default when government is unclear. Monarchies follow the line of living heirs. Influence matters in elections. A courtier gets a full NPC card when encountered. Seek an audience, found a house, marry, earn a title or receive a fief through play. The head of a house can seek independence for its holdings. The GM plays out the terms and consequences.

Army strength, treasury, wealth and influence use a scale of 0 to 100. Governments and houses gain or lose resources every 30 game days. Exhaustion in a prolonged war can force peace and a frontier concession. Treaties, marriages and coups may be planned in advance and take effect while the hero is away. Public consequences appear in political news.

On desktop, use the button to the left of the story title to collapse or expand the game list. TaleShift remembers this choice.

On phones in portrait and on iPad in either orientation, the normal server address opens the Mini layout. Use the top bar to switch sections and the clock on the left to switch games. At 620 pixels wide, the character and scene panel appears beside the chat. The top-left button hides or restores that panel. TaleShift remembers the choice on this device. In a narrower window, tap the location above the chat to see the scene.

To open the scene panel, swipe right across the chat or swipe left starting in the left half of the screen. Swipe left on the open panel to close it.

In long campaigns the GM looks for a natural chapter break. On your next action it prepares a recap, and a new chat opens once that turn succeeds. The world, character, quests, NPC memories and turn count carry over. The previous chat stays in the game list as an **Autosave** with its full transcript. Use **⋯ → End chapter** after any completed turn to switch manually. **⋯ → Campaign chronicle** lists chapter recaps, consequences, unfinished business and links to available saves. Deleting an autosave keeps its recap but removes its dialogue from the GM's search.

In **Settings → Model → GM context**, choose 128K, 256K, 512K or 1M tokens. The choice applies to all campaigns from the next turn. The default is 512K unless you set an initial value through `GM_HISTORY_TOKENS`. TaleShift respects a smaller window reported by the model. For example, with 512K selected and a 500,000-token model window, chapter checks start at 375,000 tokens and compression during a scene starts at 450,000.

Before each turn TaleShift uses the token counts from the last GM call. If the model provides no counts, TaleShift estimates the request size including instructions and tools. At 75% the GM starts checking for a scene break. If the action is ongoing at 90%, TaleShift compresses history in the same chat and defers the chapter break.

TaleShift skips repeated world snapshots when summarizing the GM's history. Each NPC keeps a separate memory and recent exchanges. Repeated scene descriptions and instructions are trimmed from older NPC exchanges. Long histories are split into batches of up to `GM_COMPACT_INPUT_CHARS` characters (default 96,000), reduced for smaller model context windows. Up to three requests run in parallel. The progress bar shows completed requests and estimates the remaining time after the first response.

In **Settings → Game → Narration style**, choose a conversational or atmospheric preset, or enter your own prompt. It applies to new GM narration and player-visible NPC speech and actions in both rulesets. Each NPC keeps the manner of speech on their card. With **No style instructions**, the model uses its own phrasing. Architects, card generators and saved story openings are independent of this setting.

Enable **Settings → Game → 21+ mode** for more revealing outfits on characters aged 18 and up. The separate **Lustful cheat** temporarily makes them more flirtatious and defaults to off. Both effects skip characters of uncertain age or with childlike appearances. Existing pictures stay as drawn until you regenerate them.

For intimate scenes, choose the **Adults (18+)** story rating and sign in to **SuperGrok** under **Connections**. When consenting adults become physically intimate, the main GM decides when to hand over to Grok. A provider refusal in a romantic context can also trigger the handoff. Grok receives the setting, cast and scene dialogue. It narrates the encounter and returns a short recap to the main GM. Choose **Return to GM** or send `/return` to end the scene early. Outside 21+ mode, the story fades to black.

The scene captures the starting looks and portraits once. Grok then tracks clothing, poses and surroundings within the encounter. Outfit changes carry through subsequent frames and leave character cards and inventory unchanged. Grok chooses the framing and a first- or third-person viewpoint. The full scene stays in chat. The main GM receives only a neutral note about the meeting and any change in rapport. Chapter summaries and chapter searches for the GM exclude private details.

With the **Adults (18+)** image rating, Grok checks the prompt against the player's action, each character's response and their current state of dress. The images use a hand-drawn style. The Safe rating uses discreet framing. Redrawing an earlier illustration uses the actions from its original turn.

Choose the model for scene narration and image prompts in the mode settings. The default is `grok-4.7`. Each role keeps its existing reasoning level. With images enabled, each Grok reply gets its own chat illustration. Local ComfyUI on the selected port uses **TaleShift/03 - Edit with multiple references** for up to five references from the starting portraits and, for wide shots, the location. With no references, it uses **TaleShift/01 - Text to image**. Your normal game and image models stay selected.

Use **Interface & sound** to change the interface language, scene background and speech playback. The interface language, background and visibility switches under **Developer** take effect immediately in this browser. Choose **Save** for game, model, speech and image settings. You can switch sections without losing pending changes.

By default, text and response options appear as soon as they arrive while speech plays in the background. To reveal text as it's read aloud, enable **Sync text with speech** under **Interface & sound** and save. This option is available for OmniVoice, VoiceStudio and OpenAI.

With image generation on, try **[Show me a map of the area with the landmarks we know.]** or **I unfold the map they gave me and study it.** The GM can also show floor plans, documents and objects. One requested picture per turn appears in the chat. You can keep playing while it draws, then click to zoom in or redraw it. The sketch is approximate and leaves the campaign atlas unchanged.

- stream narrative and dialogue;
- undo and retry turns;
- play NPCs as dedicated agents with their own personalities and memories;
- store scenes, facts, rumors, characters, and history in a local SQLite database;
- track character state and movement, and handle dice rolls;
- create custom worlds, stories, and characters in the built-in studios;
- keep them in a searchable library, and import or export packages;
- retrieve world facts and memories with local or OpenAI embeddings,
- read responses aloud with a local TTS model;
- transcribe speech locally with a multilingual Whisper model or through a supported cloud connector;
- create illustrations with Codex, the OpenAI API, Grok or local ComfyUI in a style you choose, show a character's picture when you ask to see them and draw any picture again with one click;
- switch between English and Russian interfaces;
- run as a desktop application or a headless server;
- connect to Codex, SuperGrok, and OpenAI-compatible services.

Local models are optional. You can install only the application and use an external LLM provider.

## Supported configuration

The ready-to-use installer currently supports **Windows 10/11 x64**. Desktop mode requires WebView2, which is normally installed with Microsoft Edge.

Building the project requires:

- Git;
- Node.js 20.19+ or 22.12+;
- Rust 1.92 through rustup. Setup selects the MSVC toolchain;
- Visual Studio Build Tools 2022 with the **Desktop development with C++** workload;
- a Windows 10/11 SDK selected in Visual Studio Installer.

Local RAG and TTS require an NVIDIA Ampere GPU or newer (RTX 30+, compute capability 8+) with BF16 support and a current driver. The optional managed FLUX.2 Klein NVFP4 stack requires NVIDIA Blackwell (RTX 50). For an existing ComfyUI instance, GPU requirements depend on its workflow. Reserve about 36 GB for a full installation with the managed models.

The codebase remains cross-platform, but seamless installation on macOS and Linux is not ready and is not considered a supported scenario yet.

## Quick installation

```powershell
git clone https://github.com/IGRINI/TaleShift.git
cd TaleShift
.\setup.cmd
.\run.cmd
```

On first run, `setup.cmd` offers `Minimal` as the default profile. On later runs without `-Profile`, it uses the saved profile and reuses working environments.

If PowerShell blocks local scripts:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\setup.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\run.ps1
```

For an interactive installation, you can also double-click `setup.cmd`.

## Installation profiles

| Profile | Default capabilities |
| --- | --- |
| `Minimal` | Application |
| `Rag` | Local world memory and retrieval |
| `Voice` | RAG, speech recognition, and text-to-speech |
| `Images` | RAG and ComfyUI connection |
| `Full` | RAG, voice, and ComfyUI connection |

Setup honors explicit `.env` and process settings. For example, `GM_RAG_RERANK_ENABLED=false` skips installing and running the reranker. TaleShift verifies the checksums of the models it downloads.

### Local character voices with OmniVoice

Run `.\setup.cmd -OmniVoiceOnly` once on the Windows server. This installs a separate Python 3.12 environment. Setup imports an existing verified snapshot when available. Otherwise, review the [model terms](THIRD_PARTY_NOTICES.md) before downloading the weights. The [OmniVoice model card](https://huggingface.co/k2-fsa/OmniVoice) lists CC BY-NC. Verify the installation with `.\setup.cmd -OmniVoiceOnly -VerifyOnly`. Select **Settings → Interface & sound → Read dialogue aloud → Local · OmniVoice** and save.

Describe the GM voice in English or Russian using gender, age, pitch and optional whisper. **Regenerate** makes a new candidate. To clone a speaker with their permission, choose **Create a voice from a recording** and provide a clean 16-bit PCM WAV, mono or stereo, 2–20 seconds long. Aim for 3–10 seconds. Enter the exact words or leave the transcript empty if local Whisper is enabled. Listen to the result and save your selection. Each model retains the current and previous GM voices and the two most recent candidates.

**Delivery and test line** adjusts global speed, GM emotion presets and whisper. Presets vary speed and pitch. The GM reads actions. Each NPC keeps a voice per chat. English and Russian actions can cue the next dialogue beat, including a one-time reaction, such as a sigh, and sustained emotion, pace or whisper. Replay follows the same sentences as live playback. Put one spelling change per line in the pronunciation list, for example `Aryn = Ah rin`. It affects speech only.

TaleShift unloads each local speech model (OmniVoice, VoxCPM2 or Qwen3-TTS) after five minutes of inactivity. The next line that needs synthesis reloads the model, so it may take longer to play. You can also select **Unload model** for OmniVoice.

TaleShift stores voice tokens, reference transcripts and levels in `connectors/omnivoice/profiles` beside settings. Treat these files as private. Uploaded recordings are processed in memory. Previous OmniVoice samples in `connectors/voicestudio/voices` are converted on first use. The original files remain available. [API and runtime details](docs/OMNIVOICE.md).

**VoxCPM2 · VoiceStudio** remains a separate option. Install the engine and weights in [VoiceStudio](https://github.com/debpalash/voicestudio). Its runtime is detected automatically. To override it, set the runtime folder on the server via localhost or set `GM_VOICESTUDIO_RUNTIME` and `GM_VOICESTUDIO_VOXCPM2_MODEL`.

### Search world facts and memory with OpenAI

In **Settings → Model → Memory and world fact search (RAG)**, select **OpenAI API**, choose `text-embedding-3-small` or `text-embedding-3-large`, enter an API key and save. This works with the Minimal installation. The server stores the RAG key separately from the image key, unencrypted in `connectors/openai-rag/auth.json` beside the settings file. The server's `OPENAI_API_KEY` environment variable takes precedence for both features.

OpenAI charges for [embeddings](https://developers.openai.com/api/docs/guides/embeddings/). When this mode is selected, TaleShift sends queries and uncached text available to the requesting actor to OpenAI. It caches document vectors locally by world and model. This mode skips the local embedding and reranking models, including the reranker-based NPC duplicate check. If the API fails, search falls back to keywords. Select **Keywords only** or **Local model** to stop sending retrieval requests to OpenAI.

### Generate pictures with Codex or the OpenAI API

Enable image generation in **Settings → Images** and choose a provider.

- **Codex (ChatGPT OAuth)** uses your TaleShift ChatGPT sign-in and accepts up to five reference pictures. There is no image model selector. You can still select a Codex chat model under **Image prompt preparation**.
- **OpenAI (API key)** uses a separate, billable API connection. Choose a GPT Image model, enter your key and save. This provider accepts up to 16 reference pictures. The server stores the key unencrypted in `connectors/openai-images/auth.json` next to the settings file. To avoid saving it there, set `OPENAI_API_KEY` in the server environment before starting TaleShift. This variable takes precedence over the stored key.

Both providers receive the prompt and reference pictures. TaleShift never switches between them automatically. Keep `GM_IMAGE_ENABLED=true` for remote generation. ComfyUI is optional.

### Connect existing ComfyUI and RAG models

Start your ComfyUI instance and run `.\setup.cmd -Profile Images`. Setup reads `IMAGE_COMFY_URL` and checks local ports including `8189`, `8188` and `8000`. If it finds no instance, enter its URL, press Enter to skip images, or enter `install` for the managed ComfyUI and FLUX.2 stack. You can also supply the URL directly.

```powershell
.\setup.cmd -Profile Images -ComfyUrl http://127.0.0.1:8189
```

Open **Settings → Images**, choose **Local ComfyUI**, expand **ComfyUI settings** and enter its port. Select a model family, diffusion model, text encoder and VAE from that instance. MiniMax-H3-Image and P-Image-OSS accept up to eight reference images and generate at 1–16 MP (16 by default). Qwen-Image 2.1 accepts up to six references and defaults to 25 steps. Supplying references automatically selects the edit graph.

Optionally select an installed LoRA, set its strength from 0 to 1 and enter the trigger text to append to the prompt. Pictures retain their native dimensions by default. Enable **Downscale to requested** to save oversized pictures at the requested dimensions. To connect only ComfyUI, use `-Profile Minimal -ComfyUrl <URL>`.

For existing RAG models, set `GM_RAG_EMBEDDINGS_MODEL` and `GM_RAG_RERANK_MODEL` to their absolute directory paths in `.env`. Setup also looks for complete snapshots in the local Hugging Face cache. If it needs a model, it asks for a folder, offers to skip it, or downloads the pinned version.

### Pictures and their style

Open the **Character sheet** at the top of the right panel to check your character’s abilities, skills and inventory. On a narrow screen, expand the location bar first.

Expand **Inventory** below the quests to see your money above the item list. Entries such as “12 silver coins” are totaled separately for each recognized currency. A dash means no amount could be determined. The character sheet keeps the original entries.

Once the location art is ready, select **Illustrate this moment** next to the location name. TaleShift uses the location art and available portraits to illustrate the latest turn. Select the location name to switch between **Moment** and the original **Location**. Turn on **Current scene background** to show the blurred illustration behind the chat.

In **Settings → Images → Prompt preparation**, choose a text model and its reasoning effort. By default, the current chat or studio model prepares prompts. Bestiary redraws reuse the saved English prompt for the same description and effective art style, including after a restart. Changing the description or the style prepares a new prompt on the next draw. Portraits also reuse their prepared description when the subject, setting, references and prompt model settings match. With image debugging enabled, the Images log shows each request as it starts, with live timings for context, prompt writing and checks, queueing, rendering and saving.

With image generation enabled, TaleShift paints each location when you arrive. The scene artist writes the prompt from the time of day, the visible objects and the GM-only facts that leave a physical trace, such as an item lying somewhere. The hero and the characters nearby get portraits too, and a portrait is drawn again when how the character looks changes: new clothes, a wound, soaked clothes, soot. The game master records such changes in the character's appearance, lets temporary ones fade with in-game time (wet clothes dry, a wound closes and may leave a scar) and drops lasting marks when the story removes them, for example when a healer closes a scar. The first picture is a neutral full-body view on white. TaleShift saves it as the character’s permanent identity reference before drawing their scene portrait. On a change of appearance the GM chooses the base or the current scene as the starting image. An edit of the current scene also receives the base as its identity reference. Appearance redraws run in the background after the turn.

When the hero travels, their portrait and the portraits of companions who move with them update in the background after the turn. Each portrait uses the character’s own destination and its location art when available. Moving triggers a redraw even on consecutive turns.

When you look a character over (for example, "I examine her from head to toe"), the game master can show a picture of them. It is drawn from the character's recorded appearance and visible details, with the portrait as a reference so the face stays the same, and appears in the chat after the narration. Character edits require a provider that accepts references, such as Qwen-Image 2.1, FLUX.2 Klein or Grok. Open **Base appearance** in the detailed character or location view to see the saved reference. Every picture has a small refresh button that draws it again, including the cover and map prompts on the world editing screen.

Local pictures are drawn from short English tag lists (prompts in other languages are translated first), and the settings let you set the sampler steps and the resolution. Enable developer mode and the image debug log under **Settings → Developer** to view requests, results and self-check ratings in Image Lab or the debug panel. The self-check setting (default 1, 0 turns it off) lets the chat's model look at each local picture, rate it out of ten (floating parts and broken anatomy cost the most) and, when the rating is low, correct both prompts and draw again; the best picture is kept. Pictures start drawing as soon as the turn settles, while the game still consolidates its memory, and the first portrait of a character is always kept so edits start from it.

In **Settings → Images → Image style**, type any style, such as `photorealistic, natural light`, `dark fantasy oil painting` or `anime, cel shading`, or pick one of the example chips under the field. The style is added to every picture prompt, so it applies to new and redrawn pictures alike.

### Hugging Face token

Public models can be downloaded without a token. To provide a read token, set it in the current PowerShell session. Setup uses it for model downloads.

```powershell
$env:HF_TOKEN = "hf_..."
.\setup.cmd -Profile Full -NonInteractive -AcceptRestrictedModelLicenses
Remove-Item Env:HF_TOKEN
```

Before downloading private or restricted models, you must separately accept their terms on Hugging Face.

### Additional options

| Option | Purpose |
| --- | --- |
| `-InferenceHome <path>` | Store environments and models in another directory |
| `-ComfyUrl <URL>` | Connect an existing ComfyUI instance |
| `-InstallComfyUI` | Request the managed ComfyUI and FLUX.2 Klein NVFP4 installation |
| `-BuildOnly` | Build the application without provisioning local models |
| `-BuildProfile fast` or `-BuildProfile release` | Select the Cargo profile. Build-only defaults to `fast`, full setup to `release`. Verification defaults to the active build |
| `-SkipBuild` | Configure local components without rebuilding the application |
| `-VerifyOnly` | Check selected environments, managed models, external ComfyUI and build freshness without downloading. Combine with `-SkipBuild` to skip the build check |
| `-NonInteractive` | Use the supplied or saved profile, or `Minimal` on a new installation |
| `-AcceptRestrictedModelLicenses` | Explicitly accept the terms of models with restricted or unverified licenses |

Example: install models on another drive:

```powershell
.\setup.cmd -Profile Full -InferenceHome "D:\TaleShift\inference"
```

By default, local inference is stored in `%LOCALAPPDATA%\gm-lab\inference` and is not added to Git. The internal directory name `gm-lab` is preserved for compatibility with existing installations.

`run.cmd` and `server.cmd start` use the last successful setup build in `target\fast` or `target\release`. Older installations default to `release`. Close the app or run `.\server.cmd stop` before rebuilding.

## First run

Start the application:

```powershell
.\run.cmd
```

Then:

1. Open the connection settings.
2. Choose Codex, SuperGrok, or an OpenAI-compatible provider.
3. For Codex or SuperGrok, complete the sign-in. For **OpenAI-compatible**, enter your model server URL (for example, `http://127.0.0.1:47831/api`). Leave the API key blank if the server accepts anonymous requests, then click **Test and save**.
4. Choose the connector and one of its advertised models when starting a new game or architect session.

The model menu at the top right lists all selectable models from your Codex account, including GPT-6.3 Astra when available. It also shows available Grok 4.5, 4.6 and 4.7 models and the connected OpenAI-compatible catalog. Use **Refresh models** to reload the catalogs. Choosing another provider continues the game in a separate chat with the same progress and transcript.

The installer uses its own Hugging Face token for model downloads.

### Server mode

```powershell
.\server.cmd start
```

The command prints the localhost URL. Use `.\server.cmd status`, `.\server.cmd restart`, and `.\server.cmd stop` to manage the server. Run `.\run.cmd -Server` to keep it in the current terminal.

To open the web UI on a phone or another computer on your local network, run `.\server.cmd start -Lan` and open the printed `LAN` address. This restarts a server running in localhost mode. If Windows Firewall prompts for access, allow it for private networks.

Open the same game on two devices or in two windows connected to this server. Once you send a message, the other window shows it and follows the game master's reply as it arrives. When you return to a background tab, it catches up automatically. Each window keeps its own draft and stays on the game you selected there.

For dictation, use the `https://` address printed under `LAN` and allow microphone access. Your browser may warn about the self-signed certificate on first use. Check the address and certificate fingerprint against `%APPDATA%\gm-lab\data\.tls\lan\gmlab-cert.pem` on the server before accepting it. Existing `http://` links still work on the same port. On HTTP, the microphone button offers to open HTTPS in a new tab.

LAN mode accepts connections from private and link-local IPv4 addresses without a login. Use it on a trusted network. For access over the internet, use a reverse proxy with TLS and authentication.

### Playing in Telegram

The Mini App opens the mobile TaleShift interface with your saved games, map, and new game wizard. Keep the computer running the server online. Set up models and library content there first. One Telegram account can play. The Mini App opens the last game selected on the server.

1. Create a bot with `/newbot` in [@BotFather](https://t.me/BotFather). Outside the installer-managed block in `.env`, set `GM_TELEGRAM_PORT=8314` and `GM_TELEGRAM_BOT_ID` (only the digits before the colon in the bot token). The server needs no bot token. If you know your numeric user ID, set `GM_TELEGRAM_USER_ID` as well.
2. Use a dedicated HTTPS hostname. Forward the site root and all API paths to `http://127.0.0.1:8314`. Preserve Host, X-Forwarded-Proto and Cookie headers, disable caching, and stream SSE without buffering. **Keep the regular GM_PORT private** because it has no Telegram authentication.
3. Run `.\server.cmd restart` (or `.\server.cmd restart -Lan` to keep LAN access). In BotFather, configure the [Menu Button](https://core.telegram.org/bots/webapps#launching-mini-apps-from-the-menu-button) with your root HTTPS URL and the label “Play”. You can also enable the Main Mini App. An ordinary link in a message does not carry launch credentials.
4. Tap Play in the bot chat. If an owner has yet to be configured, the app displays your verified ID and keeps the games locked. Set `GM_TELEGRAM_USER_ID` to this ID, restart the server and reopen the Mini App.

The server [checks Telegram’s signature](https://core.telegram.org/bots/webapps#validating-data-for-third-party-use), the bot ID and the owner ID. Launch data is valid for five minutes. Sessions expire after 12 hours or a server restart. Reopen the app from the bot to sign in again. To show a public link to the bot when visitors open the site in a browser, set `GM_TELEGRAM_BOT_USERNAME` to its username without the `@`.

For [Cloudflare Tunnel](https://developers.cloudflare.com/tunnel/get-started/), create a remotely managed tunnel with a public hostname pointing to the Mini App port. Use a proxied CNAME to `<UUID>.cfargotunnel.com`. No inbound router port is required. To run the tunnel alongside the server, set `GM_TELEGRAM_CLOUDFLARED` to the cloudflared executable and `GM_TELEGRAM_TUNNEL_TOKEN_FILE` to a file containing the tunnel token outside the repository, readable only by your account. Leave both unset if you already run a separate tunnel service.

To disable the Mini App, remove `GM_TELEGRAM_PORT` from `.env` and restart the server. Remove the public route and DNS record if you retire the hostname.

### TaleShift Mini for Windows and macOS

Mini is a separate desktop client. It loads the compact UI from an updated TaleShift server. Chats, models and inference stay on the server. Closing or minimizing the window keeps the current game and draft open.

- On the server, rebuild the web UI and start the server as above. Use `-Lan` for another computer on your trusted network.
- On Windows, run `.\mini.cmd`. It builds the client on first use with the project's MSVC toolchain. Use `.\mini.cmd -BuildOnly` after client changes. You can also run `target\fast\gml-mini.exe` by itself with WebView2 installed.
- On macOS, install the Xcode command line tools, Rust via rustup and Tauri CLI 2 (`cargo install tauri-cli --version '^2' --locked`). Run `./mini.sh` from the repository root to build and open Mini. Use `./mini.sh --build-only` to rebuild without launching. You can copy `target/fast/bundle/macos/TaleShift Mini.app` to `~/Applications`. The app uses an ad hoc signature for local use and the macOS private API feature for transparency.

Enter the server origin, including its port, for example `http://127.0.0.1:8000`. Use the server computer's LAN address from another machine. HTTPS requires a trusted certificate. Before the first connection you can set `TALESHIFT_SERVER`.

To change the connection for the entire desktop client, open **Settings → Mini server** above the tabs. Mini remembers the last successful address on this device. Choose **Cancel** to return without switching servers.

On macOS, Mini is a menu bar utility with no Dock icon. Click the die to open the panel directly below it. Click again or switch to another app to hide it. The next click reopens the same page. While the panel has focus, press **⌘,** to change servers or **⌘Q** to quit. If macOS asks for local network access, allow it to connect to your LAN server.

On Windows, click the Mini taskbar button to bring the window forward or minimize it when active. The button stays on the taskbar when you close the window or click **−**. You can also toggle Mini from the system tray. Right-click the tray icon for **Server…** and **Quit TaleShift Mini**.

Drag the header or empty space in the left rail to move the window. Drag the edges to resize it. Mini starts at 372 × 690 and remembers its size across restarts. On Windows it also remembers its position. At 620 pixels wide, the scene appears beside the chat. The diagonal arrows also switch between the compact and expanded layouts.

The left rail has the character portrait, the **Why it happened** journal (question mark), the context ring and the clock for switching games. Tap the model name with the lightning bolt to choose a model and its supported speeds. The speaker at the top right toggles narration. Choose the travel method next to the chat input. These controls are shared with the mobile layout.

In the desktop Mini client, go to **Settings → Interface & sound → Mini window transparency**. The default is 100% transparency on macOS and 0% on Windows. Drag the slider to preview the window over your desktop. Text and controls stay visible. The setting is saved immediately on this device for the current server.

## Important limitations

- To dictate, tap the microphone, speak and tap stop. Review the draft before sending. Browser recording requires HTTPS or localhost. Local transcription over LAN HTTP can use an audio file instead.
- The `Voice` and `Full` profiles install Whisper Small. To reuse an existing Whisper or faster-whisper model such as Large v3, set `GM_STT_ENABLED=true` and `GM_STT_MODEL` to the absolute model directory in `.env` before setup. Weights are loaded in place. Set `GM_STT_LANGUAGE=ru` for Russian. Recognition runs on CPU. When local recognition is enabled, failures never forward the recording to a cloud connector.
- The `Images` and `Full` profiles require Blackwell/RTX 50 because of the current NVFP4 model.
- The first startup of local inference can take several minutes while models are loaded into memory and warmed up.
- If VRAM is insufficient, use a lighter profile or disable TTS and image generation in the settings.
- The application does not automatically make the LLM local: `Minimal` still requires an external provider, while the other profiles add only RAG, speech, and images.

## Data locations

On Windows, user settings, campaigns, the library, and caches are stored in the application directories under `%APPDATA%\gm-lab`. Models and Python environments are stored in `%LOCALAPPDATA%\gm-lab\inference` by default.

Conversations and the library remain on your computer. Prompt text sent to a cloud LLM is handled by the selected provider under its terms and privacy policy.

Models are not included in the repository or bundled into the executable. This allows the code to be updated without downloading tens of gigabytes again.

Local inference log:

```text
%LOCALAPPDATA%\gm-lab\inference\logs\sidecar.log
```

## Architecture

```mermaid
flowchart LR
    UI["React UI<br/>Tauri or browser"] --> API["Rust server<br/>Axum + SSE"]
    API --> GM["Orchestrator<br/>GM and NPC agents"]
    GM --> LLM["LLM provider<br/>Codex / SuperGrok / OpenAI API"]
    GM --> DB["SQLite<br/>campaigns and memory"]
    API --> SIDE["Python sidecar<br/>RAG / STT / TTS / Images"]
    SIDE --> GPU["Local models<br/>NVIDIA GPU"]
```

The main backend is written in Rust. The interface uses React and Vite. A single Python sidecar exposes local embedding, reranking, STT, TTS, and image endpoints on `127.0.0.1:8077`; the application starts and stops it automatically. Browser-produced WebM/WAV audio is decoded by the PyAV wheel bundled with Python, so STT does not require a system installation of ffmpeg.

Main repository directories:

| Directory | Contents |
| --- | --- |
| `crates/` | Rust backend, orchestrator, connectors, data storage, and desktop application |
| `web/` | React interface |
| `sidecar/` | Local inference and the model manifest |
| `tests/` | Reference scenarios and integration checks |
| `docs/` | Architecture notes |

Advanced configuration is available through `.env`; supported options and safe examples are listed in [`.env.example`](.env.example). Do not commit a working `.env`, API keys, or OAuth credentials to Git.

## Updating

```powershell
git pull
.\setup.cmd -BuildOnly -BuildProfile release
```

Run `.\setup.cmd` to update the selected local components as well. It uses the saved profile and checks the existing files.

## Development

Run `.\setup.cmd -BuildOnly` for incremental development builds. The first build populates a separate Cargo cache. Later builds reuse unchanged web assets and skip `npm ci` when the installed dependencies match the package files. Use `.\setup.cmd -BuildOnly -VerifyOnly` to check the active build. For distribution, run `.\setup.cmd -BuildOnly -BuildProfile release` to enable full optimization and ThinLTO.

After running `setup.ps1`, you can start the project directly:

```powershell
cargo run -p gml-app
cargo run -p gml-app -- --server
```

Project checks:

```powershell
cargo test --workspace --locked
cd web
npm test
npm run build
```

Build the release desktop application:

```powershell
cd web
npm ci
npm run build
cd ..
cargo build -p gml-app --release --locked
```

## Troubleshooting

**The installer reports a missing dependency.** Install the named program, open a new PowerShell window, and run `setup.cmd` again. The script is designed to be rerun safely.

**A model download was interrupted.** Run the same command again. Hugging Face will resume the download, while completed files will be verified and skipped.

**Local features take a long time to start or are unavailable.** Check that the NVIDIA driver is current and inspect `%LOCALAPPDATA%\gm-lab\inference\logs\sidecar.log`, then run:

```powershell
.\setup.cmd -Profile Full -VerifyOnly
```

Replace `Full` with your profile.

**ComfyUI uses port 8000.** Setup selects port `8001` for TaleShift when `GM_PORT` is unset. If you set the port yourself, use different ports for `GM_PORT` and `IMAGE_COMFY_URL`.

## Licensing

TaleShift source code is distributed under the [Apache License 2.0](LICENSE). Attribution information is available in [`NOTICE`](NOTICE), and third-party licenses are listed in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

Models are downloaded directly from their authors and have their own terms:

- Qwen3 Embedding, OpenAI Whisper Small, and Qwen3 TTS: Apache 2.0;
- FLUX.2 Klein 4B NVFP4: Apache 2.0;
- Jina Reranker v3: CC BY-NC 4.0 (non-commercial use only);
- reference voice recordings come from the MIT-licensed `faster-qwen3-tts` repository, but the rights to the voices themselves are not documented separately;
- some image-pipeline files are published with unverified licensing and require informed acceptance of their terms before installation.

The repository license does not replace model licenses. Before distribution, operating a public service, or commercial use, review the terms of every third-party component.

Pinned sources, revisions, and checksums are listed in [`sidecar/models.json`](sidecar/models.json).
