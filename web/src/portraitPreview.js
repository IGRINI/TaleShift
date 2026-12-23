export function portraitPreview(src) {
  if (!/^\/(?:image-files|images|character-assets)\//.test(src)) return src;
  return src + (src.includes("?") ? "&" : "?") + "portrait=1";
}
