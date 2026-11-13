// The key the server files a location's picture under: the stable location id,
// else the scene id, else the title.
export function sceneVisualKey(scene) {
  if (!scene || typeof scene !== "object") return "";
  const text = (value) => (value == null ? "" : String(value).trim());
  return text(scene.location_id) || text(scene.scene_id) || text(scene.title);
}
