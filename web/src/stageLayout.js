// Geometry of the sprite stage. The server sends characters as fractions of the
// location picture (x = horizontal centre, y = line the feet touch, scale =
// sprite height); this turns them into CSS for a 16:9 stage.

export const STAGE_ASPECT = 16 / 9;
const MAX_ACTORS = 8;

function text(value) {
  return value == null ? "" : String(value).trim();
}

// The key the server files a location's picture under: the stable location id,
// else the scene id, else the title.
export function sceneVisualKey(scene) {
  if (!scene || typeof scene !== "object") return "";
  return text(scene.location_id) || text(scene.scene_id) || text(scene.title);
}

function number(value, fallback) {
  const parsed = typeof value === "number" ? value : Number.parseFloat(value);
  return Number.isFinite(parsed) ? parsed : fallback;
}

function clamp(value, low, high) {
  return Math.min(high, Math.max(low, value));
}

// A renderable stage, or null when there is nothing to stand on or nobody on it.
// Actors are ordered back to front so nearer figures paint over farther ones.
export function normalizeStage(stage) {
  if (!stage || typeof stage !== "object") return null;
  const background = text(stage.background_url);
  if (!background || !Array.isArray(stage.actors)) return null;
  const actors = stage.actors
    .filter((actor) => actor && typeof actor === "object" && text(actor.url) && text(actor.id))
    .slice(0, MAX_ACTORS)
    .map((actor) => ({
      id: text(actor.id),
      name: text(actor.name) || text(actor.id),
      url: text(actor.url),
      spriteId: text(actor.sprite_id),
      spriteLabel: text(actor.sprite_label),
      x: clamp(number(actor.x, 0.5), 0, 1),
      y: clamp(number(actor.y, 0.9), 0, 1),
      scale: clamp(number(actor.scale, 0.6), 0.1, 1),
      flip: actor.flip === true,
      aspect: Math.max(0, number(actor.aspect, 0)),
    }))
    .sort((left, right) => left.y - right.y);
  if (!actors.length) return null;
  return {
    background,
    locationKey: text(stage.location_key),
    note: text(stage.note),
    actors,
  };
}

function percent(value) {
  return `${Math.round(value * 10000) / 100}%`;
}

// The sprite is anchored by its feet: `top` is the foot line and the sprite is
// lifted by its own height, mirrored when the character faces the other way.
export function actorStyle(actor) {
  const style = {
    left: percent(actor.x),
    top: percent(actor.y),
    height: percent(actor.scale),
    zIndex: Math.round(actor.y * 100),
    transform: `translate(-50%, -100%)${actor.flip ? " scaleX(-1)" : ""}`,
  };
  if (actor.aspect > 0) style.aspectRatio = String(actor.aspect);
  return style;
}

// A soft contact shadow under the feet, as wide as the figure.
export function shadowStyle(actor) {
  const figureWidth = actor.aspect > 0 ? actor.scale * actor.aspect / STAGE_ASPECT : actor.scale * 0.3;
  return {
    left: percent(actor.x),
    top: percent(actor.y),
    width: percent(clamp(figureWidth * 0.85, 0.04, 0.5)),
    zIndex: Math.max(0, Math.round(actor.y * 100) - 1),
  };
}
