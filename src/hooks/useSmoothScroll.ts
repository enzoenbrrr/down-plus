import Lenis from "lenis";
import { useEffect, type RefObject } from "react";

/**
 * Attaches buttery-smooth inertia scrolling (Lenis) to an inner scrollable view
 * with zero overscroll bounce, zero idle CPU usage (autoRaf sleeps when settled),
 * and full compatibility with CSS Anchor Positioning popovers & native scrollbars.
 */
export function useSmoothScroll(
  wrapperRef: RefObject<HTMLElement | null>,
  contentRef: RefObject<HTMLElement | null>,
  enabled = true
) {
  useEffect(() => {
    if (!enabled) return;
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

    return () => {
      lenis.destroy();
    };
  }, [wrapperRef, contentRef, enabled]);
}
