export interface CardPalette {
  bgStart: string;
  bgEnd: string;
  glow: string;
}

const DEFAULT_PALETTES: CardPalette[] = [
  // Warm golden-amber (matching Figma card 1: #1f160a -> #312b15)
  {
    bgStart: "rgb(31, 22, 10)",
    bgEnd: "rgb(49, 43, 21)",
    glow: "rgba(49, 43, 21, 0.42)",
  },
  // Cool cinema cyan-slate (matching Figma card 2: #0a181f -> #152b31)
  {
    bgStart: "rgb(10, 24, 31)",
    bgEnd: "rgb(21, 43, 49)",
    glow: "rgba(21, 43, 49, 0.42)",
  },
  // Warm olive-amber (matching Figma card 3: #111f0a -> #312915)
  {
    bgStart: "rgb(17, 31, 10)",
    bgEnd: "rgb(49, 41, 21)",
    glow: "rgba(49, 43, 21, 0.48)",
  },
  // Deep wine-rose
  {
    bgStart: "rgb(28, 12, 18)",
    bgEnd: "rgb(48, 22, 30)",
    glow: "rgba(48, 22, 30, 0.42)",
  },
  // Midnight indigo
  {
    bgStart: "rgb(14, 15, 31)",
    bgEnd: "rgb(26, 28, 52)",
    glow: "rgba(26, 28, 52, 0.42)",
  },
];

const paletteCache = new Map<string, CardPalette>();

export function getFallbackPalette(seed: string): CardPalette {
  let hash = 0;
  for (let i = 0; i < seed.length; i++) {
    hash = (hash * 31 + seed.charCodeAt(i)) >>> 0;
  }
  return DEFAULT_PALETTES[hash % DEFAULT_PALETTES.length];
}

function rgbToPalette(r: number, g: number, b: number): CardPalette {
  // Keep luminance deep and cinematic like Figma's #1f160a..#312b15 / #0a181f..#152b31
  const max = Math.max(r, g, b, 1);
  const nr = r / max;
  const ng = g / max;
  const nb = b / max;

  const sR = Math.round(10 + nr * 22);
  const sG = Math.round(10 + ng * 20);
  const sB = Math.round(10 + nb * 22);

  const eR = Math.round(18 + nr * 34);
  const eG = Math.round(18 + ng * 30);
  const eB = Math.round(18 + nb * 34);

  return {
    bgStart: `rgb(${sR}, ${sG}, ${sB})`,
    bgEnd: `rgb(${eR}, ${eG}, ${eB})`,
    glow: `rgba(${eR}, ${eG}, ${eB}, 0.45)`,
  };
}

export async function extractThumbnailPalette(
  thumbnailUrl: string | null,
  seed: string
): Promise<CardPalette> {
  if (!thumbnailUrl) {
    return getFallbackPalette(seed);
  }
  const cached = paletteCache.get(thumbnailUrl);
  if (cached) {
    return cached;
  }

  return new Promise((resolve) => {
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.decoding = "async";

    const finishFallback = () => {
      const fb = getFallbackPalette(seed);
      paletteCache.set(thumbnailUrl, fb);
      resolve(fb);
    };

    img.onerror = finishFallback;
    img.onload = () => {
      try {
        const canvas = document.createElement("canvas");
        canvas.width = 24;
        canvas.height = 24;
        const ctx = canvas.getContext("2d", { willReadFrequently: true });
        if (!ctx) {
          finishFallback();
          return;
        }
        ctx.drawImage(img, 0, 0, 24, 24);
        const { data } = ctx.getImageData(0, 0, 24, 24);
        let rSum = 0;
        let gSum = 0;
        let bSum = 0;
        let weightSum = 0;

        for (let i = 0; i < data.length; i += 4) {
          const r = data[i];
          const g = data[i + 1];
          const b = data[i + 2];
          const mx = Math.max(r, g, b);
          const mn = Math.min(r, g, b);
          const sat = mx === 0 ? 0 : (mx - mn) / mx;
          const lum = (r + g + b) / 3;
          // Favor colorful midtones over pure black/white pixels
          if (lum < 18 || lum > 240) continue;
          const weight = 0.4 + sat * 2.2;
          rSum += r * weight;
          gSum += g * weight;
          bSum += b * weight;
          weightSum += weight;
        }

        if (weightSum <= 0) {
          finishFallback();
          return;
        }

        const palette = rgbToPalette(
          rSum / weightSum,
          gSum / weightSum,
          bSum / weightSum
        );
        paletteCache.set(thumbnailUrl, palette);
        resolve(palette);
      } catch {
        finishFallback();
      }
    };

    img.src = thumbnailUrl;
  });
}
