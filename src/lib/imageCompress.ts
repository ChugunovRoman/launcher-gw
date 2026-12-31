/**
 * Image preparation for the media / news editors (plans/launcher_redesigne/stage9.md §1.4): scale down to the target
 * box (never up), encode as WebP (JPEG when the WebView cannot encode WebP), lower the quality until the file fits.
 * Runs in the WebView canvas — no image library in the Rust backend.
 */

export type ImageKind = "cover" | "banner" | "screenshot" | "news" | "background";

/** Target box (max width × max height) and size goal per kind. */
export const IMAGE_TARGETS: Record<ImageKind, { w: number; h: number; maxBytes: number }> = {
  background: { w: 3840, h: 2160, maxBytes: 1024 * 1024 },
  cover: { w: 600, h: 800, maxBytes: 300 * 1024 },
  banner: { w: 1920, h: 640, maxBytes: 450 * 1024 },
  screenshot: { w: 1920, h: 1080, maxBytes: 500 * 1024 },
  news: { w: 1280, h: 720, maxBytes: 350 * 1024 },
};

export type PreparedImage = {
  bytes: Uint8Array;
  mime: "image/webp" | "image/jpeg";
  ext: "webp" | "jpg";
  width: number;
  height: number;
  /** First 8 hex chars of the SHA-256 of the bytes: the file name in the repo. */
  hash8: string;
  /** Object URL for a preview (revoke when done). */
  previewUrl: string;
};

function loadBitmap(file: Blob): Promise<ImageBitmap> {
  return createImageBitmap(file);
}

function canvasBlob(canvas: HTMLCanvasElement, mime: string, quality: number): Promise<Blob | null> {
  return new Promise((resolve) => canvas.toBlob(resolve, mime, quality));
}

async function sha256Hex8(bytes: Uint8Array): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(digest).slice(0, 4))
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}

/** Scale and encode one image for `kind`. Throws when the file is not an image the WebView can decode. */
export async function prepareImage(file: Blob, kind: ImageKind): Promise<PreparedImage> {
  const target = IMAGE_TARGETS[kind];
  const bmp = await loadBitmap(file);
  const scale = Math.min(1, target.w / bmp.width, target.h / bmp.height);
  const width = Math.max(1, Math.round(bmp.width * scale));
  const height = Math.max(1, Math.round(bmp.height * scale));

  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("canvas 2d context is not available");
  ctx.imageSmoothingQuality = "high";
  ctx.drawImage(bmp, 0, 0, width, height);
  bmp.close();

  // WebP when supported (Chromium WebView2 / WebKitGTK), else JPEG.
  let mime: PreparedImage["mime"] = "image/webp";
  let blob: Blob | null = null;
  for (const q of [0.85, 0.78, 0.7, 0.6, 0.5]) {
    blob = await canvasBlob(canvas, mime, q);
    if (blob && blob.type !== mime) {
      mime = "image/jpeg";
      blob = await canvasBlob(canvas, mime, q);
    }
    if (blob && blob.size <= target.maxBytes) break;
  }
  if (!blob) throw new Error("the image could not be encoded");

  const bytes = new Uint8Array(await blob.arrayBuffer());
  return {
    bytes,
    mime,
    ext: mime === "image/webp" ? "webp" : "jpg",
    width,
    height,
    hash8: await sha256Hex8(bytes),
    previewUrl: URL.createObjectURL(blob),
  };
}

// Cyrillic -> Latin, so that Russian names (news titles, version names) give a readable slug instead of nothing.
const TRANSLIT: Record<string, string> = {
  а: "a", б: "b", в: "v", г: "g", д: "d", е: "e", ё: "e", ж: "zh", з: "z", и: "i", й: "y", к: "k", л: "l", м: "m",
  н: "n", о: "o", п: "p", р: "r", с: "s", т: "t", у: "u", ф: "f", х: "h", ц: "ts", ч: "ch", ш: "sh", щ: "sch", ъ: "",
  ы: "y", ь: "", э: "e", ю: "yu", я: "ya", і: "i", ї: "yi", є: "ye", ґ: "g",
};

/** `Global War Dev` -> `global-war-dev` (folder of the version media in the repo); Cyrillic is transliterated. */
export function slugify(name: string, maxLen = 48): string {
  const s = Array.from(name.toLowerCase(), (ch) => TRANSLIT[ch] ?? ch)
    .join("")
    .normalize("NFKD")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, maxLen)
    .replace(/-+$/g, "");
  return s || "version";
}
