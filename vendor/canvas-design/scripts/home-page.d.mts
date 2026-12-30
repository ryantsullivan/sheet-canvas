import type { BuildResult } from 'esbuild';

export const OUT: string;
export function homeBuild(): Promise<BuildResult<{ write: false; metafile: true }>>;
export function homePage(): Promise<Map<string, Uint8Array>>;
export function outOfDate(files: Map<string, Uint8Array>): Promise<string[]>;
