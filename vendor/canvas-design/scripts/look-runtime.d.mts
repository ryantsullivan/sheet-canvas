import type { BuildResult } from 'esbuild';

export const RUNTIMES: Record<string, string>;
export function runtimeBuild(file: string): Promise<BuildResult<{ write: false; metafile: true }>>;
export function runtime(file: string): Promise<string>;
