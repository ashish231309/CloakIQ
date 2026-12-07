// The overlay's design tokens, in one place.
//
// The overlay (the dark window that sits on top of a call) uses a lime accent,
// neutral greys, hairline borders and no shadows. The light setup screens keep
// their own palette; they are a different surface and are not themed from here.

/** Lime 500 — the one accent colour. */
export const ACCENT = "oklch(76.8% .233 130.85)";
/** The accent at low opacity, for fills behind accent text. */
export const ACCENT_SOFT = "oklch(76.8% .233 130.85 / 0.14)";
/** The accent at medium opacity, for borders. */
export const ACCENT_BORDER = "oklch(76.8% .233 130.85 / 0.35)";
/** The accent, dimmed, for secondary text. */
export const ACCENT_DIM = "oklch(76.8% .233 130.85 / 0.72)";
/** Text drawn on top of an accent fill. */
export const ON_ACCENT = "#0b0d08";

/** Recording, errors, and the End call button. */
export const RED = "#ef4444";
export const RED_SOFT = "rgba(239,68,68,0.14)";
export const RED_BORDER = "rgba(239,68,68,0.35)";

/** Surfaces: neutral greys, no tint. */
export const WINDOW_BG = "#0c0c0e";
export const SURFACE = "#121214";
export const SURFACE_2 = "#18181b";
export const SURFACE_3 = "#1f1f23";

/** 0.5 px hairlines. */
export const HAIRLINE = "rgba(255,255,255,0.08)";
export const HAIRLINE_STRONG = "rgba(255,255,255,0.14)";

export const TEXT = "rgba(255,255,255,0.92)";
export const TEXT_2 = "rgba(255,255,255,0.62)";
export const TEXT_3 = "rgba(255,255,255,0.40)";

/** The three radii: window, card, button. */
export const RADIUS_WINDOW = 20;
export const RADIUS_CARD = 16;
export const RADIUS_BUTTON = 24;

export const FONT_SANS = "'Inter Tight Variable', 'Inter', system-ui, sans-serif";
export const FONT_MONO = "'JetBrains Mono Variable', 'JetBrains Mono', ui-monospace, monospace";
