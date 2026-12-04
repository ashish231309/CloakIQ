/**
 * CloakLogo — the CloakIQ mark: a hooded cloak with a spark in the hood, on a rounded tile.
 *
 *   <CloakLogo size={96} variant="hello" />    // pops in, then periodically tips its hood
 *   <CloakLogo size={64} />                    // idle: float, breathe, spark twinkle
 *   <CloakLogo size={28} variant="calm" />     // float only (also forced for size <= 40)
 *   <CloakLogo size={20} animated={false} />   // completely still
 *
 * Pure CSS animation (see cloak-logo.css): transform / opacity only, no JS per frame.
 * The artwork is inline SVG, so there are no image assets to ship, load or keep in sync
 * with the app icon — it stays crisp at any size and on any background.
 */
import React, {
  useId,
  type CSSProperties,
  type KeyboardEvent,
  type MouseEvent,
} from "react";
import "./cloak-logo.css";

export type CloakLogoVariant = "idle" | "hello" | "calm";

export interface CloakLogoProps {
  /** Rendered box in CSS px (the artwork is square). Default 64. Sizes <= 40 always use the calm rendering. */
  size?: number;
  /** idle = float + breathe + twinkle; hello = idle + pop-in + periodic hood tip; calm = float only. */
  variant?: CloakLogoVariant;
  /** false renders the still logo (no motion). Default true. */
  animated?: boolean;
  className?: string;
  style?: CSSProperties;
  title?: string;
  /** Makes the logo a button (cursor, focus ring, Enter/Space). */
  onClick?: (e: MouseEvent<HTMLElement> | KeyboardEvent<HTMLElement>) => void;
  /** Accessible name. alt="" marks it decorative. */
  alt?: string;
  "aria-label"?: string;
}

const DEFAULT_ALT = "CloakIQ";
const CALM_MAX_SIZE = 40;

/** The cloak, with the hood cut out (evenodd) so the tile shows through. */
const CLOAK_PATH =
  "M33 5 C24 8.5 15.5 18 13.5 30 L10.5 46 C10 49.6 12.4 51.6 15.4 51 C21 49.8 25 50.5 29 52.6 C35 55.7 42 58.6 50 57.2 C54.6 56.4 57.6 53 56.2 49.6 C55.4 47.6 53.6 46.8 51.6 46.4 L50.5 31 C49 20 42.5 10 33 5 Z M32.6 15.5 C27 18.5 23 24.5 23 31 C23 35.5 26.5 38.5 32 38.5 C37.5 38.5 41 35.5 41 31 C41 24.5 37.5 18.5 32.6 15.5 Z";

/** The spark in the hood. */
const SPARK_PATH =
  "M32 20.5 L33.8 26.7 L40 28.5 L33.8 30.3 L32 36.5 L30.2 30.3 L24 28.5 L30.2 26.7 Z";

export const CloakLogo: React.FC<CloakLogoProps> = ({
  size = 64,
  variant = "idle",
  animated = true,
  className,
  style,
  title,
  onClick,
  alt,
  "aria-label": ariaLabel,
}) => {
  // Gradient ids have to be unique per instance: several logos are on screen at once
  // (top bar, minimized pill, splash...) and url(#id) resolves document-wide.
  const uid = useId().replace(/[^a-zA-Z0-9_-]/g, "");
  const bg = `cl-bg-${uid}`;
  const sheen = `cl-sheen-${uid}`;
  const glow = `cl-glow-${uid}`;

  // Small sizes are too busy with the full motion, so they always calm down.
  const motion = !animated ? "static" : size <= CALM_MAX_SIZE ? "calm" : variant;
  const label = ariaLabel ?? alt ?? DEFAULT_ALT;
  const decorative = alt === "" && !ariaLabel && !onClick;
  const clickable = !!onClick;

  const cls = [
    "cl",
    `cl--${motion}`,
    clickable ? "cl--clickable" : "",
    className || "",
  ]
    .filter(Boolean)
    .join(" ");

  const a11y = decorative
    ? { "aria-hidden": true as const }
    : clickable
      ? {
          role: "button" as const,
          tabIndex: 0,
          "aria-label": label,
          onClick: (e: MouseEvent<HTMLElement>) => onClick?.(e),
          onKeyDown: (e: KeyboardEvent<HTMLElement>) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              onClick?.(e);
            }
          },
        }
      : { role: "img" as const, "aria-label": label };

  return (
    <div
      className={cls}
      style={{ width: size, height: size, ...style }}
      title={title}
      {...a11y}
    >
      <svg
        viewBox="0 0 64 64"
        width={size}
        height={size}
        focusable="false"
        aria-hidden="true"
      >
        <defs>
          <linearGradient id={bg} x1="0" y1="0" x2="1" y2="1">
            <stop offset="0" stopColor="#7c6cff" />
            <stop offset="1" stopColor="#3a2bb8" />
          </linearGradient>
          <linearGradient id={sheen} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0" stopColor="#ffffff" stopOpacity="0.24" />
            <stop offset="0.55" stopColor="#ffffff" stopOpacity="0" />
          </linearGradient>
          <radialGradient id={glow} cx="0.5" cy="0.5" r="0.5">
            <stop offset="0" stopColor="#ffffff" stopOpacity="0.55" />
            <stop offset="1" stopColor="#ffffff" stopOpacity="0" />
          </radialGradient>
        </defs>

        {/* Tile */}
        <rect x="2" y="2" width="60" height="60" rx="14" fill={`url(#${bg})`} />
        <rect x="2" y="2" width="60" height="60" rx="14" fill={`url(#${sheen})`} />

        {/* Cloak: pop (hello) > float > tip (hello) > breathe */}
        <g className="cl-pop">
          <g className="cl-float">
            <g className="cl-tip">
              <g className="cl-breathe">
                <path fill="#ffffff" fillRule="evenodd" d={CLOAK_PATH} />
              </g>
              <circle className="cl-glow" cx="32" cy="28.5" r="10" fill={`url(#${glow})`} />
              <path className="cl-spark" fill="#ffffff" d={SPARK_PATH} />
            </g>
          </g>
        </g>
      </svg>
    </div>
  );
};

export default CloakLogo;
