#!/usr/bin/env node
// Vendors the shared design system and engine into vendor/canvas-design at a tag or commit:
//
//   node scripts/design-sync.mjs <tag-or-commit>
//
// Then run `pnpm install` and the checks. Never edit the copy by hand: change canvas-design and sync again.
import { sync } from '../vendor/canvas-design/plugin/design-sync.mjs';

sync(new URL('..', import.meta.url));
