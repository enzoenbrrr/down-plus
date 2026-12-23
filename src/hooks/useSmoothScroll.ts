import Lenis from "lenis";
import { useEffect, useRef, type RefObject } from "react";

/**
 * Attaches buttery-smooth inertia scrolling (Lenis) to an inner scrollable view
 * with zero overscroll bounce, zero idle CPU usage (autoRaf sleeps when settled),
 * and full compatibility with CSS Anchor Positioning popovers & native scrollbars.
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

    return () => {
      lenisRef.current = null;
      lenis.destroy();
    };
  }, [wrapperRef, contentRef, enabled]);

  return lenisRef;
}
