import { memo, useEffect, useRef } from "react";

interface OrbSpec {
  baseX: number;
  baseY: number;
  ampX: number;
  ampY: number;
  speedX: number;
  speedY: number;
  phase: number;
  radiusRatio: number;
  color: [number, number, number];
  alpha: number;
  followWeight: number;
}

const ORBS: OrbSpec[] = [
  {
    baseX: 0.28,
    baseY: 0.3,
    ampX: 0.14,
    ampY: 0.12,
    speedX: 0.00017,
    speedY: 0.00013,
    phase: 0.4,
    radiusRatio: 0.56,
    color: [255, 206, 137], // Warm DOWN+ amber
    alpha: 0.11,
    followWeight: 0.22,
  },
  {
    baseX: 0.74,
    baseY: 0.68,
    ampX: 0.16,
    ampY: 0.11,
    speedX: 0.00014,
    speedY: 0.00018,
    phase: 2.3,
    radiusRatio: 0.62,
    color: [194, 118, 62], // Deep smoked copper
    alpha: 0.095,
    followWeight: 0.14,
  },
  {
    baseX: 0.54,
    baseY: 0.2,
    ampX: 0.18,
    ampY: 0.14,
    speedX: 0.00011,
    speedY: 0.00015,
    phase: 4.1,
    radiusRatio: 0.52,
    color: [86, 114, 156], // Subtle cinema slate-blue depth
    alpha: 0.08,
    followWeight: 0.1,
  },
];

const TAU = Math.PI * 2;
const DOT_BUCKETS = 4;
const WHITE_BUCKET_STYLES = [
  "rgba(255, 255, 255, 0.024)",
  "rgba(255, 255, 255, 0.044)",
  "rgba(255, 255, 255, 0.064)",
  "rgba(255, 255, 255, 0.084)",
] as const;

const AMBER_BUCKET_STYLES = [
  "rgba(255, 206, 137, 0.16)",
  "rgba(255, 206, 137, 0.30)",
  "rgba(255, 206, 137, 0.48)",
  "rgba(255, 206, 137, 0.66)",
] as const;

/** Pre-renders a soft radial gradient orb once onto an offscreen sprite so per-frame drawing
 *  is a single GPU-accelerated drawImage with zero per-frame gradient or string allocations. */
function createOrbSprite(
  stops: Array<[number, string]>,
  size = 128
): HTMLCanvasElement {
  const off = document.createElement("canvas");
  off.width = size;
  off.height = size;
  const octx = off.getContext("2d");
  if (!octx) return off;
  const half = size * 0.5;
  const grad = octx.createRadialGradient(half, half, 0, half, half, half);
  for (const [offset, color] of stops) {
    grad.addColorStop(offset, color);
  }
  octx.fillStyle = grad;
  octx.fillRect(0, 0, size, size);
  return off;
}

interface HomeBackdropProps {
  reducedAnimations?: boolean;
}

export const HomeBackdrop = memo(function HomeBackdrop({
  reducedAnimations = false,
}: HomeBackdropProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d", { alpha: true });
    if (!ctx) return;

    const staticMode =
      reducedAnimations ||
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const params = new URLSearchParams(window.location.search);
    const demoHover = !staticMode && params.get("hover") === "1";

    // Pre-baked radial sprites (created once per mount)
    const orbSprites = ORBS.map((orb) => {
      const [r, g, b] = orb.color;
      return createOrbSprite([
        [0, `rgba(${r}, ${g}, ${b}, 1)`],
        [0.48, `rgba(${r}, ${g}, ${b}, 0.38)`],
        [1, `rgba(${r}, ${g}, ${b}, 0)`],
      ]);
    });

    const spotlightSprite = createOrbSprite([
      [0, "rgba(255, 206, 137, 1)"],
      [0.35, "rgba(255, 184, 108, 0.45)"],
      [0.7, "rgba(180, 120, 74, 0.12)"],
      [1, "rgba(255, 206, 137, 0)"],
    ]);

    let width = 0;
    let height = 0;
    let dpr = 1;
    let rafId = 0;
    let paused = document.hidden;
    let lastTime = 0;

    // Precomputed visible dot lattice typed arrays (rebuilt only on resize)
    const spacing = 42;
    let dotCount = 0;
    let dotGx = new Float32Array(0);
    let dotGy = new Float32Array(0);
    let dotCol = new Float32Array(0);
    let dotRow = new Float32Array(0);
    let dotVignette = new Float32Array(0);

    // Pre-allocated bucket buffers for batched drawing (zero GC churn per frame)
    let bucketCounts = new Int32Array(DOT_BUCKETS);
    let bucketX = Array.from({ length: DOT_BUCKETS }, () => new Float32Array(0));
    let bucketY = Array.from({ length: DOT_BUCKETS }, () => new Float32Array(0));
    let bucketR = Array.from({ length: DOT_BUCKETS }, () => new Float32Array(0));

    let amberCounts = new Int32Array(DOT_BUCKETS);
    const MAX_HOVER_DOTS = 160;
    const amberX = Array.from({ length: DOT_BUCKETS }, () => new Float32Array(MAX_HOVER_DOTS));
    const amberY = Array.from({ length: DOT_BUCKETS }, () => new Float32Array(MAX_HOVER_DOTS));
    const amberR = Array.from({ length: DOT_BUCKETS }, () => new Float32Array(MAX_HOVER_DOTS));

    const litX = new Float32Array(MAX_HOVER_DOTS);
    const litY = new Float32Array(MAX_HOVER_DOTS);
    const litBoost = new Float32Array(MAX_HOVER_DOTS);

    const pointer = {
      targetX: 0,
      targetY: 0,
      x: 0,
      y: 0,
      targetStrength: demoHover ? 1 : 0,
      strength: demoHover ? 1 : 0,
    };

    function rebuildLattice() {
      const cols = Math.ceil(width / spacing) + 1;
      const rows = Math.ceil(height / spacing) + 1;
      const offsetX = ((width - (cols - 1) * spacing) * 0.5) | 0;
      const offsetY = ((height - (rows - 1) * spacing) * 0.5) | 0;
      const maxDots = cols * rows;

      const gxArr = new Float32Array(maxDots);
      const gyArr = new Float32Array(maxDots);
      const colArr = new Float32Array(maxDots);
      const rowArr = new Float32Array(maxDots);
      const vigArr = new Float32Array(maxDots);

      let count = 0;
      for (let row = 0; row < rows; row++) {
        const gy = offsetY + row * spacing;
        const normY = (gy / height - 0.5) * 2;
        for (let col = 0; col < cols; col++) {
          const gx = offsetX + col * spacing;
          const normX = (gx / width - 0.5) * 2;
          const edgeDist = Math.hypot(normX * 0.88, normY * 0.92);
          const vignette = Math.max(0, 1 - Math.max(0, edgeDist - 0.35) * 0.92);
          if (vignette <= 0.02) continue;

          gxArr[count] = gx;
          gyArr[count] = gy;
          colArr[count] = col;
          rowArr[count] = row;
          vigArr[count] = vignette;
          count++;
        }
      }

      dotCount = count;
      dotGx = gxArr;
      dotGy = gyArr;
      dotCol = colArr;
      dotRow = rowArr;
      dotVignette = vigArr;

      for (let b = 0; b < DOT_BUCKETS; b++) {
        bucketX[b] = new Float32Array(count);
        bucketY[b] = new Float32Array(count);
        bucketR[b] = new Float32Array(count);
      }
    }

    function resize() {
      const rect = canvas!.getBoundingClientRect();
      width = Math.max(1, Math.floor(rect.width || window.innerWidth));
      height = Math.max(1, Math.floor(rect.height || window.innerHeight));
      // Static mode uses 1x DPR to minimize GPU/RAM footprint; animated caps at 1.25x
      dpr = staticMode ? 1 : Math.min(window.devicePixelRatio || 1, 1.25);
      canvas!.width = Math.floor(width * dpr);
      canvas!.height = Math.floor(height * dpr);
      ctx!.setTransform(dpr, 0, 0, dpr, 0, 0);

      rebuildLattice();

      if (pointer.x === 0 && pointer.y === 0) {
        pointer.x = width * 0.56;
        pointer.y = height * 0.44;
        pointer.targetX = pointer.x;
        pointer.targetY = pointer.y;
      }

      if (staticMode || paused) {
        drawFrame(1200);
      }
    }

    function onPointerMove(e: PointerEvent) {
      pointer.targetX = e.clientX;
      pointer.targetY = e.clientY;
      pointer.targetStrength = 1;
    }

    function onPointerLeave() {
      pointer.targetStrength = 0;
    }

    function setPaused(nextPaused: boolean) {
      paused = nextPaused;
      if (paused) {
        if (rafId) {
          window.cancelAnimationFrame(rafId);
          rafId = 0;
        }
      } else if (!staticMode && !rafId) {
        lastTime = 0;
        rafId = window.requestAnimationFrame(render);
      }
    }

    function onVisibilityChange() {
      setPaused(document.hidden);
    }

    function onWindowBlur() {
      pointer.targetStrength = 0;
      setPaused(true);
    }

    function onWindowFocus() {
      setPaused(document.hidden);
    }

    resize();

    function drawFrame(now: number) {
      if (!ctx) return;

      // Refresh-rate independent exponential smoothing (identical feel on 60Hz, 120Hz, 144Hz+)
      const dt = lastTime > 0 ? Math.min(0.05, (now - lastTime) * 0.001) : 1 / 60;
      lastTime = now;

      if (staticMode) {
        pointer.strength = 0;
      } else {
        const lerpPos = 1 - Math.exp(-3.0 * dt);
        const lerpAlpha = 1 - Math.exp(-2.15 * dt);
        pointer.x += (pointer.targetX - pointer.x) * lerpPos;
        pointer.y += (pointer.targetY - pointer.y) * lerpPos;
        pointer.strength += (pointer.targetStrength - pointer.strength) * lerpAlpha;
      }

      ctx.clearRect(0, 0, width, height);

      const minDim = Math.min(width, height);
      const maxDim = Math.max(width, height);

      // 1. Volumetric aurora orbs via pre-rendered sprites (zero gradient allocs, minimal overdraw)
      for (let i = 0; i < ORBS.length; i++) {
        const orb = ORBS[i];
        const driftX = (orb.baseX + Math.sin(now * orb.speedX + orb.phase) * orb.ampX) * width;
        const driftY =
          (orb.baseY + Math.cos(now * orb.speedY + orb.phase * 1.3) * orb.ampY) * height;

        const cx = driftX + (pointer.x - driftX) * orb.followWeight * pointer.strength;
        const cy = driftY + (pointer.y - driftY) * orb.followWeight * pointer.strength;
        const radius = maxDim * orb.radiusRatio;

        ctx.globalAlpha = orb.alpha * (1 + 0.25 * pointer.strength);
        ctx.drawImage(orbSprites[i], cx - radius, cy - radius, radius * 2, radius * 2);
      }

      // 2. Reactive soft golden hover spotlight gliding behind the UI
      if (pointer.strength > 0.005) {
        const spotRadius = Math.max(260, minDim * 0.48);
        ctx.globalAlpha = 0.145 * pointer.strength;
        ctx.drawImage(
          spotlightSprite,
          pointer.x - spotRadius,
          pointer.y - spotRadius,
          spotRadius * 2,
          spotRadius * 2
        );
      }

      ctx.globalAlpha = 1;

      // 3. Batched architectural dot lattice (4 fill calls instead of ~580 individual calls)
      const influenceRadius = 210;
      const influenceSq = influenceRadius * influenceRadius;
      const tWave = now * 0.00055;
      const hasPointer = pointer.strength > 0.005;
      const px = pointer.x;
      const py = pointer.y;
      const pStrength = pointer.strength;

      bucketCounts.fill(0);
      amberCounts.fill(0);
      let litCount = 0;

      for (let i = 0; i < dotCount; i++) {
        const col = dotCol[i];
        const row = dotRow[i];
        const vignette = dotVignette[i];

        const wave = Math.sin(col * 0.38 + row * 0.28 - tWave) * 0.5 + 0.5;
        let drawX = dotGx[i] + Math.sin(tWave * 0.7 + row * 0.45) * 2.2;
        let drawY = dotGy[i] + Math.cos(tWave * 0.65 + col * 0.42) * 2.2;

        let boost = 0;
        if (hasPointer) {
          const dx = drawX - px;
          const dy = drawY - py;
          const distSq = dx * dx + dy * dy;
          if (distSq < influenceSq) {
            const dist = Math.sqrt(distSq);
            const falloff = 1 - dist / influenceRadius;
            boost = falloff * falloff * (3 - 2 * falloff) * pStrength;
            if (dist > 1) {
              const push = Math.sin(falloff * Math.PI) * 9.5 * pStrength;
              drawX += (dx / dist) * push;
              drawY += (dy / dist) * push;
            }
          }
        }

        const radius = 1.0 + wave * 0.35 + boost * 1.65;
        const baseAlpha = (0.042 + wave * 0.042) * vignette;

        if (boost > 0.04) {
          const alpha = Math.min(0.68, baseAlpha + boost * 0.46);
          const bIdx = Math.min(DOT_BUCKETS - 1, Math.floor((alpha / 0.68) * DOT_BUCKETS));
          const pos = amberCounts[bIdx];
          if (pos < MAX_HOVER_DOTS) {
            amberX[bIdx][pos] = drawX;
            amberY[bIdx][pos] = drawY;
            amberR[bIdx][pos] = radius;
            amberCounts[bIdx] = pos + 1;
          }
          if (boost > 0.38 && litCount < MAX_HOVER_DOTS) {
            litX[litCount] = drawX;
            litY[litCount] = drawY;
            litBoost[litCount] = boost;
            litCount++;
          }
        } else {
          const bIdx = Math.min(DOT_BUCKETS - 1, Math.floor((baseAlpha / 0.088) * DOT_BUCKETS));
          const pos = bucketCounts[bIdx];
          bucketX[bIdx][pos] = drawX;
          bucketY[bIdx][pos] = drawY;
          bucketR[bIdx][pos] = radius;
          bucketCounts[bIdx] = pos + 1;
        }
      }

      // Draw all ambient white dots in at most 4 batched GPU paths
      for (let b = 0; b < DOT_BUCKETS; b++) {
        const cnt = bucketCounts[b];
        if (cnt === 0) continue;
        const xs = bucketX[b];
        const ys = bucketY[b];
        const rs = bucketR[b];
        ctx.fillStyle = WHITE_BUCKET_STYLES[b];
        ctx.beginPath();
        for (let k = 0; k < cnt; k++) {
          const x = xs[k];
          const y = ys[k];
          const r = rs[k];
          ctx.moveTo(x + r, y);
          ctx.arc(x, y, r, 0, TAU);
        }
        ctx.fill();
      }

      // Draw hovered amber dots in at most 4 batched GPU paths
      for (let b = 0; b < DOT_BUCKETS; b++) {
        const cnt = amberCounts[b];
        if (cnt === 0) continue;
        const xs = amberX[b];
        const ys = amberY[b];
        const rs = amberR[b];
        ctx.fillStyle = AMBER_BUCKET_STYLES[b];
        ctx.beginPath();
        for (let k = 0; k < cnt; k++) {
          const x = xs[k];
          const y = ys[k];
          const r = rs[k];
          ctx.moveTo(x + r, y);
          ctx.arc(x, y, r, 0, TAU);
        }
        ctx.fill();
      }

      // 4. Delicate warm hairline connections between the brightest hovered nodes (single stroke call)
      if (litCount > 1) {
        ctx.lineWidth = 0.75;
        ctx.strokeStyle = "rgba(255, 206, 137, 0.14)";
        const maxLinkDist = spacing * 1.65;
        const maxLinkSq = maxLinkDist * maxLinkDist;
        ctx.beginPath();
        let hasLinks = false;
        for (let i = 0; i < litCount; i++) {
          const ax = litX[i];
          const ay = litY[i];
          const ab = litBoost[i];
          for (let j = i + 1; j < litCount; j++) {
            const dx = ax - litX[j];
            const dy = ay - litY[j];
            const dSq = dx * dx + dy * dy;
            if (dSq < maxLinkSq && Math.min(ab, litBoost[j]) > 0.42) {
              ctx.moveTo(ax, ay);
              ctx.lineTo(litX[j], litY[j]);
              hasLinks = true;
            }
          }
        }
        if (hasLinks) {
          ctx.stroke();
        }
      }
    }

    function render(now: number) {
      if (paused || staticMode) {
        rafId = 0;
        return;
      }
      drawFrame(now);
      rafId = window.requestAnimationFrame(render);
    }

    window.addEventListener("resize", resize);

    if (staticMode) {
      drawFrame(1200);
      return () => {
        window.removeEventListener("resize", resize);
      };
    }

    window.addEventListener("pointermove", onPointerMove, { passive: true });
    document.addEventListener("pointerleave", onPointerLeave);
    document.addEventListener("visibilitychange", onVisibilityChange);
    window.addEventListener("blur", onWindowBlur);
    window.addEventListener("focus", onWindowFocus);

    // Paint frame 0 synchronously on mount so glassmorphic backdrop-filter behind InputBar
    // has live ambient luminance immediately from the very first millisecond
    drawFrame(performance.now());
    if (!paused) {
      rafId = window.requestAnimationFrame(render);
    }

    return () => {
      if (rafId) window.cancelAnimationFrame(rafId);
      window.removeEventListener("resize", resize);
      window.removeEventListener("pointermove", onPointerMove);
      document.removeEventListener("pointerleave", onPointerLeave);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      window.removeEventListener("blur", onWindowBlur);
      window.removeEventListener("focus", onWindowFocus);
    };
  }, [reducedAnimations]);

  return (
    <div className="home-backdrop" aria-hidden="true">
      <canvas ref={canvasRef} className="home-backdrop-canvas" />
      <div className="home-backdrop-vignette" />
    </div>
  );
});
