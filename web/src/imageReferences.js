const REFERENCE_BUDGET = 24 * 1024 * 1024;
const REFERENCE_PIXELS = 1_100_000;

export class ImageReferenceError extends Error {
  constructor(file, cause) {
    super(file.name, { cause });
  }
}

export function readImageDataUrl(blob) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}

function canvasBlob(canvas, type) {
  return new Promise((resolve, reject) => {
    canvas.toBlob(blob => blob ? resolve(blob) : reject(new Error("Image encoding failed")), type, 0.92);
  });
}

async function shrinkReference(file, budget) {
  const image = await createImageBitmap(file);
  const canvas = document.createElement("canvas");
  try {
    let scale = Math.min(1, Math.sqrt(REFERENCE_PIXELS / (image.width * image.height)), 4096 / Math.max(image.width, image.height));
    let type = file.type === "image/jpeg" ? "image/jpeg" : "image/png";
    for (;;) {
      canvas.width = Math.max(1, Math.floor(image.width * scale));
      canvas.height = Math.max(1, Math.floor(image.height * scale));
      const context = canvas.getContext("2d", { alpha: false });
      context.fillStyle = "#fff";
      context.fillRect(0, 0, canvas.width, canvas.height);
      context.imageSmoothingQuality = "high";
      context.drawImage(image, 0, 0, canvas.width, canvas.height);
      const blob = await canvasBlob(canvas, type);
      if (blob.size <= budget) return blob;
      if (type === "image/jpeg") scale *= 0.75;
      type = "image/jpeg";
    }
  } finally {
    image.close();
    canvas.width = canvas.height = 0;
  }
}

export async function prepareImageReferences(files) {
  const total = files.reduce((bytes, file) => bytes + file.size, 0);
  const perFile = total <= REFERENCE_BUDGET ? Infinity : Math.floor(REFERENCE_BUDGET / files.length);
  const references = [];
  for (const file of files) {
    try {
      const blob = file.size > perFile ? await shrinkReference(file, perFile) : file;
      const url = await readImageDataUrl(blob);
      references.push(url.slice(url.indexOf(",") + 1));
    } catch (error) {
      throw new ImageReferenceError(file, error);
    }
  }
  return references;
}
