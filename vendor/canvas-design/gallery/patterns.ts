/**
 * Every section of the gallery, in page order. Each renders as `<section data-pattern={id}>`, and the
 * screenshot suite takes one picture of each in each theme.
 */
export const PATTERNS = [
  'tokens-color',
  'tokens-type',
  'tokens-space',
  'buttons',
  'keys-and-tooltip',
  'menu',
  'toolbar',
  'icons',
  'presence',
  'top-bar',
  'connection',
  'status-bar',
  'suggestion-card',
  'review-bar',
  'review-controls',
  'thread-card',
  'side-panel',
  'controls',
  'first-steps',
] as const;

export type PatternId = (typeof PATTERNS)[number];
