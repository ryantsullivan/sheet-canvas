/** Names of the kit's colours, so that a workbook keeps to its brand and reads in both themes. */
export const INKS: Record<string, string> = {
  text: 'Plain',
  'text-muted': 'Muted',
  accent: 'Accent',
  success: 'Good',
  warning: 'Caution',
  danger: 'Bad',
};
/** The kit's colours for charts, in the order that a chart takes them. */
export const CHART_COLORS: readonly [token: string, name: string][] = [
  ['chart-1', 'First chart color'],
  ['chart-5', 'Second chart color'],
  ['chart-3', 'Third chart color'],
  ['chart-4', 'Fourth chart color'],
  ['chart-6', 'Fifth chart color'],
  ['accent', 'Accent'],
];
export const FILLS: Record<string, string> = {
  'surface-sunken': 'Quiet',
  'accent-soft': 'Accent',
  highlight: 'Highlight',
  'insert-soft': 'Good',
  'delete-soft': 'Bad',
};

/**
 * Colours beside the kit's, the same in both themes: a light, a middle and a dark one of each. None is
 * close to Claude's clay.
 */
const HUES: readonly [name: string, light: string, middle: string, dark: string][] = [
  ['gray', '#e4e4e7', '#a1a1aa', '#52525b'],
  ['red', '#fbd5d9', '#e5626f', '#b3243a'],
  ['yellow', '#fdf0b3', '#ecc94b', '#806000'],
  ['green', '#d3efd6', '#5fb878', '#23703c'],
  ['teal', '#cdeeed', '#45b0b0', '#136a6c'],
  ['blue', '#d5e5fb', '#5b93e0', '#2456a6'],
  ['purple', '#e5dcf8', '#9a7bd8', '#6440a8'],
  ['pink', '#f9d9ec', '#d968ab', '#a02a72'],
];
const SHADES = ['Light', 'Medium', 'Dark'];
export const MORE: readonly { value: string; name: string }[] = SHADES.flatMap((shade, i) =>
  HUES.map(([hue, ...colors]) => ({ value: colors[i]!, name: `${shade} ${hue}` })),
);
