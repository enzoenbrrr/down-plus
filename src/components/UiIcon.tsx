import type { CSSProperties } from "react";

export type UiIconName =
  | "angle-small-down"
  | "angle-small-up"
  | "arrow-left-from-line"
  | "arrow-small-right"
  | "bolt"
  | "calendar"
  | "check"
  | "check-circle"
  | "clock"
  | "cross-small"
  | "disk"
  | "download"
  | "exchange"
  | "exclamation"
  | "eye"
  | "file-audio"
  | "file-video"
  | "film"
  | "folder"
  | "globe"
  | "layers"
  | "list-check"
  | "music-alt"
  | "play"
  | "play-alt"
  | "plus-small"
  | "refresh"
  | "screen"
  | "search"
  | "social-network"
  | "star"
  | "tachometer-fast"
  | "theater-masks"
  | "time-past"
  | "tools"
  | "video-camera-alt"
  | "waveform";

interface UiIconProps {
  name: UiIconName;
  size?: number;
  className?: string;
  style?: CSSProperties;
  label?: string;
}

export function UiIcon({ name, size = 16, className, style, label }: UiIconProps) {
  return (
    <i
      className={`ui-icon fi fi-rr-${name}${className ? ` ${className}` : ""}`}
      style={{ fontSize: `${size}px`, ...style }}
      aria-hidden={label ? undefined : true}
      aria-label={label}
      role={label ? "img" : undefined}
    />
  );
}
