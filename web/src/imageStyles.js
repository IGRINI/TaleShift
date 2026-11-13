// Example art styles offered next to the picture style field. `text` is what goes
// to the image model into every prompt (English reads best for most models); the
// chip labels live in the settings locale under `general.imageStylePresets`.

export const IMAGE_STYLE_MAX_LENGTH = 240;

export const IMAGE_STYLE_PRESETS = [
  { id: "visualNovel", text: "visual novel art, detailed polished digital illustration" },
  { id: "realism", text: "photorealistic, natural lighting, realistic skin and materials, cinematic photography, high detail" },
  { id: "fantasy", text: "high fantasy illustration, rich colors, dramatic lighting, detailed concept art" },
  { id: "anime", text: "anime illustration, clean line art, cel shading, vibrant colors" },
  { id: "darkFantasy", text: "dark fantasy oil painting, moody chiaroscuro lighting, gritty textures, muted palette" },
  { id: "comic", text: "comic book art, bold ink outlines, halftone shading, dynamic colors" },
  { id: "watercolor", text: "soft watercolor illustration, delicate washes, visible paper texture" },
  { id: "pixel", text: "pixel art, 16-bit retro game style, limited color palette" },
  { id: "noir", text: "film noir style, high-contrast black and white, dramatic shadows, grainy film" },
];

function normalize(value) {
  return String(value ?? "").replace(/\s+/g, " ").trim().toLowerCase();
}

// The example the typed style equals, or null for a custom one.
export function presetForStyle(value) {
  const wanted = normalize(value);
  if (!wanted) return null;
  return IMAGE_STYLE_PRESETS.find((preset) => normalize(preset.text) === wanted) || null;
}
