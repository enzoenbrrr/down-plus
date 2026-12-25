import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Liquid } from "liquid-gooey";

interface LiquidGlassGroupProps {
  className?: string;
  /** Whether the detaching preload card is currently open (drives the smooth liquid blur envelope). */
  isOpen: boolean;
  /** Target corner radius in px preserved identically from start to finish of the animation. */
  cornerRadius?: number;
  /** Peak goo blur sigma in px during liquid detachment/reabsorption. */
  blur?: number;
  /** Alpha-contrast slope — higher gives crisper edges. */
  contrast?: number;
  /** Translucent glass fill rendered on the masked backdrop-filter surface. */
  glassFill?: string;
  /** 1px continuous border color rendered around the merged & separated liquid silhouette. */
  borderColor?: string;
  children: ReactNode;
}

const REST_BLUR = 0.35;

/**
 * Combines `liquid-gooey` (libraries.dev/gooey) SVG metaball silhouettes with a live
 * masked `backdrop-filter: blur(28px) saturate(170%)` frosted-glass surface and a
 * continuous 1px SVG glass border. Preserves exact `cornerRadius` corners on every
 * frame from start to finish while rendering a smooth concave liquid bridge between cards.
 */
export function LiquidGlassGroup({
  className = "",
  isOpen,
  cornerRadius = 20,
  blur = 8.5,
  contrast = 27,
  glassFill = "rgb(20 20 20 / 0.38)",
  borderColor = "rgb(255 255 255 / 0.08)",
  children,
}: LiquidGlassGroupProps) {
  const groupRef = useRef<HTMLDivElement>(null);
  const prevOpenRef = useRef<boolean | null>(null);
  const blurValRef = useRef<number>(REST_BLUR);
  const borderFilterId = `kino-goo-border-${useId().replace(/[^a-zA-Z0-9_-]/g, "")}`;
  const [refs, setRefs] = useState<{ silId: string; maskId: string }>({
    silId: "",
    maskId: "",
  });
  const [size, setSize] = useState<{ w: number; h: number }>({ w: 574, h: 120 });

  useLayoutEffect(() => {
    const el = groupRef.current;
    if (!el) return;

    const patchedRects = new WeakSet<SVGRectElement>();

    // liquid-gooey scales each observed <rect>'s `rx` down by `f.w / baseW`, which turns a
    // scaled emerging droplet into sharp 3-4px boxy corners. Intercept `rx`/`ry` writes so
    // every rect keeps an exact constant `cornerRadius` (clamped only to half width/height
    // while smaller than `2 * cornerRadius`).
    const patchRectRadius = (rect: SVGRectElement) => {
      if (patchedRects.has(rect)) return;
      patchedRects.add(rect);
      const origSetAttribute = rect.setAttribute.bind(rect);
      const clampRx = () => {
        const w = parseFloat(rect.getAttribute("width") || "0");
        const h = parseFloat(rect.getAttribute("height") || "0");
        return Math.max(0, Math.min(cornerRadius, w / 2, h / 2));
      };
      rect.setAttribute = ((name: string, value: string) => {
        if (name === "rx" || name === "ry") {
          origSetAttribute(name, String(clampRx()));
          return;
        }
        origSetAttribute(name, value);
      }) as typeof rect.setAttribute;
      if (rect.hasAttribute("rx")) {
        origSetAttribute("rx", String(clampRx()));
      }
    };

    const patchAllSilRects = (sil: SVGGElement | null) => {
      if (!sil) return;
      sil.querySelectorAll<SVGRectElement>("rect").forEach(patchRectRadius);
    };

    const readIds = () => {
      const sil = el.querySelector<SVGGElement>('svg[data-gooey-svg] g[id$="-sil"]');
      const mask = el.querySelector<SVGMaskElement>('svg[data-gooey-overlay] mask[id$="-meltmask"]');
      const silId = sil?.id ?? "";
      const maskId = mask?.id ?? "";
      setRefs((prev) =>
        prev.silId === silId && prev.maskId === maskId ? prev : { silId, maskId }
      );
      patchAllSilRects(sil);

      // Patch liquid-gooey's SVG filter for mathematically exact corner preservation:
      // 1) Set alpha threshold to exactly 0.50 (zero edge inflation on straight edges, strictly
      //    inward on convex corners, strictly outward on concave liquid bridges).
      // 2) Switch feComposite(SourceGraphic, goo) from "atop" to "over" (union R ∪ G(R)) so
      //    all outer 20px corners stay razor-sharp and 100% unchanged from frame 0 to frame N
      //    while the centered liquid bridge & concave meniscus render smoothly between the cards.
      const matrixNode = el.querySelector<SVGFEColorMatrixElement>(
        'svg[data-gooey-svg] filter feColorMatrix[result="goo"]'
      );
      if (matrixNode) {
        const exactIntercept = -(contrast * 0.5 - 0.5);
        matrixNode.setAttribute(
          "values",
          `1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 ${contrast} ${exactIntercept.toFixed(2)}`
        );
      }
      const compNode = el.querySelector<SVGFECompositeElement>(
        'svg[data-gooey-svg] filter feComposite[in="SourceGraphic"][in2="goo"]'
      );
      if (compNode) {
        compNode.setAttribute("operator", "over");
      }

      // Keep corners razor-sharp at rest on initial mount
      const blurNode = el.querySelector<SVGFEGaussianBlurElement>(
        'svg[data-gooey-svg] filter feGaussianBlur[result="blur"]'
      );
      if (blurNode) {
        blurNode.setAttribute("stdDeviation", String(blurValRef.current));
      }
      return sil;
    };

    const measure = () => {
      const w = el.offsetWidth;
      const h = el.offsetHeight;
      setSize((prev) => (prev.w === w && prev.h === h ? prev : { w, h }));
    };

    const sil = readIds();
    measure();

    const mo = sil
      ? new MutationObserver(() => patchAllSilRects(sil))
      : null;
    if (mo && sil) {
      mo.observe(sil, { childList: true });
    }

    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => {
      mo?.disconnect();
      ro.disconnect();
    };
  }, [contrast, cornerRadius]);

  // Animate goo blur sigma smoothly ONLY during open/close liquid transition, then settle back
  // to REST_BLUR so both cards keep exact, identical 16px corners when idle.
  useEffect(() => {
    const el = groupRef.current;
    if (!el) return;
    const blurNode = el.querySelector<SVGFEGaussianBlurElement>(
      'svg[data-gooey-svg] filter feGaussianBlur[result="blur"]'
    );
    if (!blurNode) return;

    // First mount: stay crisp at rest without flashing goo blur
    if (prevOpenRef.current === null) {
      prevOpenRef.current = isOpen;
      blurValRef.current = REST_BLUR;
      blurNode.setAttribute("stdDeviation", String(REST_BLUR));
      return;
    }

    if (prevOpenRef.current === isOpen) return;
    prevOpenRef.current = isOpen;

    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      blurValRef.current = REST_BLUR;
      blurNode.setAttribute("stdDeviation", String(REST_BLUR));
      return;
    }

    const startVal = blurValRef.current;
    const startTime = performance.now();
    const opening = isOpen;
    const totalMs = 860;
    let rafId = 0;

    const smoothstep = (x: number) => {
      const t = Math.max(0, Math.min(1, x));
      return t * t * t * (t * (t * 6 - 15) + 10);
    };

    const tick = (now: number) => {
      const elapsed = now - startTime;
      let val: number;
      if (opening) {
        if (elapsed < 90) {
          val = startVal + (blur - startVal) * smoothstep(elapsed / 90);
        } else if (elapsed < 560) {
          val = blur;
        } else {
          val = blur + (REST_BLUR - blur) * smoothstep((elapsed - 560) / (totalMs - 560));
        }
      } else {
        if (elapsed < 120) {
          val = startVal;
        } else if (elapsed < 280) {
          val = startVal + (blur - startVal) * smoothstep((elapsed - 120) / 160);
        } else if (elapsed < 680) {
          val = blur;
        } else {
          val = blur + (REST_BLUR - blur) * smoothstep((elapsed - 680) / (totalMs - 680));
        }
      }

      blurValRef.current = val;
      blurNode.setAttribute("stdDeviation", val.toFixed(2));

      if (elapsed < totalMs) {
        rafId = window.requestAnimationFrame(tick);
      } else {
        blurValRef.current = REST_BLUR;
        blurNode.setAttribute("stdDeviation", String(REST_BLUR));
      }
    };

    rafId = window.requestAnimationFrame(tick);
    return () => {
      if (rafId) window.cancelAnimationFrame(rafId);
    };
  }, [isOpen, blur]);

  const pad = 48;

  return (
    <Liquid
      ref={groupRef}
      className={`kino-goo-group ${className}`}
      blur={blur}
      contrast={contrast}
      fill="#ffffff"
      filterPadding={pad}
    >
      {/* Layer 1: True frosted glass (backdrop-filter) masked by liquid-gooey's live silhouette */}
      <div
        className="kino-goo-glass-surface"
        aria-hidden="true"
        style={{
          backgroundColor: glassFill,
          maskImage: refs.maskId ? `url(#${refs.maskId})` : undefined,
          WebkitMaskImage: refs.maskId ? `url(#${refs.maskId})` : undefined,
        }}
      />

      {/* Layer 2: Continuous 1px glass border + soft drop shadow hugging the merged/splitting liquid */}
      {refs.silId && (
        <svg
          className="kino-goo-border-svg"
          aria-hidden="true"
          focusable="false"
        >
          <defs>
            <filter
              id={borderFilterId}
              filterUnits="userSpaceOnUse"
              x={-pad}
              y={-pad}
              width={size.w + pad * 2}
              height={size.h + pad * 2}
              colorInterpolationFilters="sRGB"
            >
              {/* Binarize merged silhouette for a razor-sharp 1px inner border */}
              <feColorMatrix
                in="SourceGraphic"
                type="matrix"
                values="1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 60 -29.5"
                result="bin"
              />
              <feMorphology in="bin" operator="erode" radius="1" result="inner" />
              <feComposite in="bin" in2="inner" operator="out" result="ring" />
              <feFlood floodColor={borderColor} result="ringCol" />
              <feComposite in="ringCol" in2="ring" operator="in" result="border" />

              {/* Soft outer drop shadow carved cleanly outside the glass silhouette */}
              <feGaussianBlur in="SourceGraphic" stdDeviation="16" result="shBlur" />
              <feOffset in="shBlur" dx="0" dy="14" result="shOff" />
              <feFlood floodColor="rgb(0 0 0 / 0.42)" result="shCol" />
              <feComposite in="shCol" in2="shOff" operator="in" result="shRaw" />
              <feComposite in="shRaw" in2="bin" operator="out" result="shadow" />

              <feMerge>
                <feMergeNode in="shadow" />
                <feMergeNode in="border" />
              </feMerge>
            </filter>
          </defs>
          <use href={`#${refs.silId}`} filter={`url(#${borderFilterId})`} />
        </svg>
      )}

      {children}
    </Liquid>
  );
}
