import Lenis from "lenis";
import { useEffect, useRef, type RefObject } from "react";

/**
 * Attaches buttery-smooth inertia scrolling (Lenis) + iOS-style elastic rubber-band
 * overscroll bounce at the top and bottom edges of an inner scrollable view.
 * Zero idle CPU usage (sleeps & clears transform as soon as settled) and full
 * compatibility with CSS Anchor Positioning popovers & native scrollbars.
 */
export function useSmoothScroll(
  wrapperRef: RefObject<HTMLElement | null>,
  contentRef: RefObject<HTMLElement | null>,
  enabled = true
): RefObject<Lenis | null> {
  const lenisRef = useRef<Lenis | null>(null);

  useEffect(() => {
    if (!enabled) {
      lenisRef.current = null;
      return;
    }
    const wrapper = wrapperRef.current;
    const content = contentRef.current;
    if (!wrapper || !content) return;

    const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;

    const lenis = new Lenis({
      wrapper,
      content,
      eventsTarget: wrapper,
      smoothWheel: true,
      lerp: 0.11,
      wheelMultiplier: 0.95,
      overscroll: false,
      autoRaf: true,
      autoResize: true,
      allowNestedScroll: true,
      respectReducedMotion: true,
      prevent: (node) =>
        Boolean(
          node.closest(
            "[data-lenis-prevent], .kino-popover, .update-log-box, .kino-preview-multi-list"
          )
        ),
    });
    lenisRef.current = lenis;

    // Elastic rubber-band overscroll state (GPU translate3d on content, zero idle cost)
    const MAX_OFFSET = 165;
    let offset = 0;
    let velocity = 0;
    let springRaf = 0;
    let lastFrameTime = 0;
    let lastImpulseAt = 0;
    let prevScroll = lenis.scroll;
    let lastNonZeroVel = 0;

    function applyOffset(y: number) {
      if (Math.abs(y) < 0.05) {
        content!.style.transform = "";
        content!.style.willChange = "";
      } else {
        content!.style.willChange = "transform";
        content!.style.transform = `translate3d(0, ${y.toFixed(2)}px, 0)`;
      }
    }

    function stepSpring(now: number) {
      const rawDt = lastFrameTime > 0 ? Math.min(0.05, (now - lastFrameTime) * 0.001) : 1 / 60;
      lastFrameTime = now;

      const activelyPulling = now - lastImpulseAt < 90;
      // Soft resistance while continuously scrolling; crisp iOS-like elastic rebound on release
      const stiffness = activelyPulling ? 28 : 190;
      const damping = activelyPulling ? 9.5 : 20.5;

      // Sub-step integration keeps spring physics identical across 60Hz–240Hz monitors
      const subSteps = rawDt > 0.018 ? 2 : 1;
      const dt = rawDt / subSteps;
      for (let i = 0; i < subSteps; i++) {
        const force = -stiffness * offset - damping * velocity;
        velocity += force * dt;
        offset += velocity * dt;
        if (offset > MAX_OFFSET) {
          offset = MAX_OFFSET;
          if (velocity > 0) velocity *= 0.2;
        } else if (offset < -MAX_OFFSET) {
          offset = -MAX_OFFSET;
          if (velocity < 0) velocity *= 0.2;
        }
      }

      if (
        !activelyPulling &&
        now - lastImpulseAt >= 120 &&
        Math.abs(offset) < 0.08 &&
        Math.abs(velocity) < 0.5
      ) {
        offset = 0;
        velocity = 0;
        lastFrameTime = 0;
        springRaf = 0;
        applyOffset(0);
        return;
      }

      applyOffset(offset);
      springRaf = window.requestAnimationFrame(stepSpring);
    }

    function ensureSpringRunning() {
      if (!springRaf) {
        lastFrameTime = performance.now();
        springRaf = window.requestAnimationFrame(stepSpring);
      }
    }

    if (!reducedMotion) {
      lenis.on("virtual-scroll", ({ deltaY }) => {
        if (deltaY === 0) return;

        const limit = Math.max(0, lenis.limit);
        const scroll = lenis.scroll;
        const atTop = scroll <= 1.5;
        const atBottom = scroll >= limit - 1.5;

        const pullingTop = deltaY < 0 && (atTop || offset > 0.5);
        const pullingBottom = deltaY > 0 && (atBottom || offset < -0.5);
        const retracting =
          (offset > 0.5 && deltaY > 0) || (offset < -0.5 && deltaY < 0);

        if (!pullingTop && !pullingBottom && !retracting) return;

        const clampedDelta = Math.max(-180, Math.min(180, deltaY));
        const absOff = Math.abs(offset);
        // Progressive rubber-band resistance: yields softly at first, resists smoothly farther out
        const resistance = retracting
          ? 0.65
          : 1 / (1 + (absOff / 82) * (1 + absOff / 150));

        velocity = Math.max(
          -1650,
          Math.min(1650, velocity + -clampedDelta * 4.2 * resistance)
        );
        lastImpulseAt = performance.now();
        ensureSpringRunning();
      });

      // Transfer remaining scroll momentum into a soft elastic rebound when hitting top/bottom
      lenis.on("scroll", () => {
        const scroll = lenis.scroll;
        const limit = Math.max(0, lenis.limit);

        if (prevScroll > 2 && scroll <= 0.5 && lastNonZeroVel < -2.5) {
          const impact = Math.min(680, Math.abs(lastNonZeroVel) * 18);
          velocity = Math.min(1200, velocity + impact);
          lastImpulseAt = performance.now() - 95; // Rebound immediately
          ensureSpringRunning();
        } else if (
          limit > 2 &&
          prevScroll < limit - 2 &&
          scroll >= limit - 0.5 &&
          lastNonZeroVel > 2.5
        ) {
          const impact = Math.min(680, Math.abs(lastNonZeroVel) * 18);
          velocity = Math.max(-1200, velocity - impact);
          lastImpulseAt = performance.now() - 95;
          ensureSpringRunning();
        }

        prevScroll = scroll;
        if (Math.abs(lenis.velocity) > 0.5) {
          lastNonZeroVel = lenis.velocity;
        }
      });
    }

    return () => {
      if (springRaf) {
        window.cancelAnimationFrame(springRaf);
        springRaf = 0;
      }
      applyOffset(0);
      lenisRef.current = null;
      lenis.destroy();
    };
  }, [wrapperRef, contentRef, enabled]);

  return lenisRef;
}
