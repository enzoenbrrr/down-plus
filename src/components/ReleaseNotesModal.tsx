import { memo, useCallback, useEffect, useId, useRef } from "react";
import popcornMask from "../assets/figma/popcorn-mask.svg";
import popcornSvg from "../assets/figma/popcorn.svg";
import type { ReleaseNoteEntry } from "../data/releaseNotes";
import { useI18n } from "../i18n";
import { UiIcon } from "./UiIcon";

interface ReleaseNotesModalProps {
  open: boolean;
  entry: ReleaseNoteEntry;
  reducedAnimations?: boolean;
  onClose: () => void;
}

let cachedSupportsDisplayTransition: boolean | undefined;

function canTransitionDisplay(): boolean {
  if (cachedSupportsDisplayTransition !== undefined) {
    return cachedSupportsDisplayTransition;
  }
  if (
    typeof window === "undefined" ||
    !window.CSS?.supports?.("transition-behavior", "allow-discrete") ||
    !document.body
  ) {
    return false;
  }
  const probe = document.createElement("div");
  probe.style.cssText = "transition: display 1s allow-discrete !important; display: block;";
  document.body.appendChild(probe);
  getComputedStyle(probe).display;
  probe.style.display = "none";
  cachedSupportsDisplayTransition = getComputedStyle(probe).display === "block";
  probe.remove();
  return cachedSupportsDisplayTransition;
}

function supportsTopLayerExit(): boolean {
  return (
    typeof window !== "undefined" &&
    Boolean(window.CSS?.supports?.("overlay", "auto")) &&
    canTransitionDisplay()
  );
}

export const ReleaseNotesModal = memo(function ReleaseNotesModal({
  open,
  entry,
  reducedAnimations = false,
  onClose,
}: ReleaseNotesModalProps) {
  const { lang } = useI18n();
  const titleId = useId();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const surfaceRef = useRef<HTMLDivElement>(null);
  const spotlightRef = useRef<HTMLDivElement>(null);
  const closingRef = useRef(false);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  const content = entry.content[lang] ?? entry.content.fr;

  const requestAnimatedClose = useCallback(async () => {
    const dialog = dialogRef.current;
    if (!dialog || !dialog.open || closingRef.current) return;

    if (!supportsTopLayerExit()) {
      closingRef.current = true;
      dialog.setAttribute("data-closing", "");
      const animations = dialog.getAnimations({ subtree: true });
      if (animations.length > 0) {
        await Promise.race([
          Promise.allSettled(animations.map((a) => a.finished)),
          new Promise((r) => window.setTimeout(r, 900)),
        ]);
      }
      closingRef.current = false;
      if (!dialog.hasAttribute("data-closing")) return;
      dialog.removeAttribute("data-closing");
    }

    if (dialog.open) {
      dialog.close();
    }
  }, []);

  // Sync React `open` state with native top-layer `<dialog>` via `showModal()`
  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;

    if (open) {
      dialog.removeAttribute("data-closing");
      closingRef.current = false;
      if (!dialog.open) {
        try {
          dialog.showModal();
        } catch {
          // Ignore if already modal
        }
      }
    } else if (dialog.open) {
      requestAnimatedClose().catch(() => {});
    }
  }, [open, requestAnimatedClose]);

  // Native `close`, `cancel`, and light-dismiss fallback when `closedBy` is unsupported
  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;

    const handleClose = () => {
      dialog.returnValue = "";
      dialog.removeAttribute("data-closing");
      closingRef.current = false;
      onCloseRef.current();
    };

    const handleCancel = (ev: Event) => {
      if (!supportsTopLayerExit()) {
        ev.preventDefault();
        requestAnimatedClose().catch(() => {});
      }
    };

    dialog.addEventListener("close", handleClose);
    dialog.addEventListener("cancel", handleCancel);

    // Fallback for engines without declarative `closedby="any"` support
    let removeFallback: (() => void) | null = null;
    if (
      typeof HTMLDialogElement !== "undefined" &&
      !("closedBy" in HTMLDialogElement.prototype)
    ) {
      const isOutside = (e: PointerEvent) => {
        const r = dialog.getBoundingClientRect();
        return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
      };
      let pressedOutside = false;
      const onDown = (e: PointerEvent) => {
        pressedOutside = isOutside(e);
      };
      const onUp = (e: PointerEvent) => {
        if (pressedOutside && isOutside(e)) {
          requestAnimatedClose().catch(() => {});
        }
        pressedOutside = false;
      };
      dialog.addEventListener("pointerdown", onDown);
      dialog.addEventListener("pointerup", onUp);
      removeFallback = () => {
        dialog.removeEventListener("pointerdown", onDown);
        dialog.removeEventListener("pointerup", onUp);
      };
    }

    return () => {
      dialog.removeEventListener("close", handleClose);
      dialog.removeEventListener("cancel", handleCancel);
      removeFallback?.();
    };
  }, [requestAnimatedClose]);

  // Subtle stage-spotlight follow on pointer movement (GPU transform-only, sleeps at 0% CPU when idle)
  useEffect(() => {
    const surface = surfaceRef.current;
    const spotlight = spotlightRef.current;
    if (!open || !surface || !spotlight) return;

    const prefersReduced =
      reducedAnimations ||
      (typeof window !== "undefined" &&
        window.matchMedia("(prefers-reduced-motion: reduce)").matches);

    if (prefersReduced) {
      spotlight.style.transform = "translate3d(0px, 0px, 0) rotate(0deg)";
      return;
    }

    let targetX = 0;
    let targetAngle = 0;
    let currentX = 0;
    let currentAngle = 0;
    let rafId: number | null = null;

    const tick = () => {
      currentX += (targetX - currentX) * 0.085;
      currentAngle += (targetAngle - currentAngle) * 0.085;

      spotlight.style.transform = `translate3d(${currentX.toFixed(2)}px, 0px, 0) rotate(${currentAngle.toFixed(2)}deg)`;

      if (
        Math.abs(targetX - currentX) > 0.15 ||
        Math.abs(targetAngle - currentAngle) > 0.03
      ) {
        rafId = window.requestAnimationFrame(tick);
      } else {
        currentX = targetX;
        currentAngle = targetAngle;
        spotlight.style.transform = `translate3d(${currentX.toFixed(2)}px, 0px, 0) rotate(${currentAngle.toFixed(2)}deg)`;
        rafId = null;
      }
    };

    const schedule = () => {
      if (rafId === null) {
        rafId = window.requestAnimationFrame(tick);
      }
    };

    const onPointerMove = (e: PointerEvent) => {
      const rect = surface.getBoundingClientRect();
      if (rect.width <= 0) return;
      const nx = Math.max(-1, Math.min(1, ((e.clientX - rect.left) / rect.width) * 2 - 1));
      // Gentle lateral drift + theater-rigging pivot toward pointer
      targetX = nx * Math.min(145, rect.width * 0.13);
      targetAngle = -nx * 11;
      schedule();
    };

    const onPointerLeave = () => {
      targetX = 0;
      targetAngle = 0;
      schedule();
    };

    surface.addEventListener("pointermove", onPointerMove, { passive: true });
    surface.addEventListener("pointerleave", onPointerLeave, { passive: true });

    return () => {
      surface.removeEventListener("pointermove", onPointerMove);
      surface.removeEventListener("pointerleave", onPointerLeave);
      if (rafId !== null) {
        window.cancelAnimationFrame(rafId);
      }
    };
  }, [open, reducedAnimations]);

  return (
    <dialog
      ref={dialogRef}
      className="release-dialog"
      aria-labelledby={titleId}
      {...({ closedby: "any" } as Record<string, string>)}
    >
      <div ref={surfaceRef} className="release-dialog-surface">
        <div className="release-spotlight-stage" aria-hidden="true">
          <div ref={spotlightRef} className="release-spotlight-rig">
            <div className="release-spotlight-beam" />
            <div className="release-spotlight-core" />
          </div>
        </div>

        <header className="release-dialog-topbar">
          <div className="setup-brand" aria-hidden="true">
            <div className="kino-popcorn">
              <div
                className="kino-popcorn-masked"
                style={{
                  maskImage: `url("${popcornMask}")`,
                  WebkitMaskImage: `url("${popcornMask}")`,
                }}
              >
                <img src={popcornSvg} alt="" width={24} height={24} />
              </div>
            </div>
            <span className="setup-brand-name">
              DOWN<span className="kino-brand-plus">+</span>
            </span>
          </div>

          <button
            type="button"
            className="release-close-btn"
            onClick={() => requestAnimatedClose().catch(() => {})}
            aria-label={content.closeAria}
            title={content.closeAria}
          >
            <UiIcon name="cross-small" size={18} />
          </button>
        </header>

        <div className="release-dialog-body kino-scroll" data-lenis-prevent>
          <div className="release-hero">
            <h1 id={titleId} className="release-headline">
              {content.headline}
            </h1>
            <p className="release-version-subtitle">v{entry.version}</p>
          </div>

          <div className="release-notes-list">
            {content.highlights.map((item) => (
              <section key={item.title} className="release-note-item">
                <h2 className="release-note-heading">
                  <UiIcon name={item.icon} size={14} className="release-note-icon" />
                  <span>{item.title}</span>
                </h2>
                <p className="release-note-text">{item.description}</p>
              </section>
            ))}
          </div>
        </div>

        <footer className="release-dialog-footer">
          <span className="release-date">{content.date}</span>
          <button
            type="button"
            className="kino-btn kino-btn-accent release-cta-btn"
            autoFocus
            onClick={() => requestAnimatedClose().catch(() => {})}
          >
            <span>{content.ctaLabel}</span>
            <UiIcon name="arrow-small-right" size={18} />
          </button>
        </footer>
      </div>
    </dialog>
  );
});
