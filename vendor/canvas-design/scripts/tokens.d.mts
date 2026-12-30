type Group = Record<string, unknown>;
// Types for tokens.mjs, which the unit tests import.
export function flatten(group: Group, prefix?: string[]): [string, string][];
export function tokens(): { light: Group; dark: Group; base: Group };
export function buildTokensCss(): string;
