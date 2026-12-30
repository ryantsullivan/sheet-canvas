/** The kit.json format versions this module reads. */
export const KIT_FORMAT_VERSIONS = [1] as const;
export type KitFormatVersion = (typeof KIT_FORMAT_VERSIONS)[number];

/** A font face the kit bundles. Paths are relative to kit.json. */
export interface KitFont {
  family: string;
  /** A .woff2 file. */
  file: string;
  /** One weight (400) or a variable range ("100 900"). */
  weight: number | string;
  style: 'normal' | 'italic';
}

/** React components a design is drawn with, built so that a page can load them as they are. */
export interface KitComponents {
  /** What a design imports them from, such as `@kit`. */
  import: string;
  /** A .json file listing every component with its props. */
  catalog: string;
  /** One ES module, with React left outside. */
  module: string;
  /** The stylesheet a page loads with the module: fonts, tokens and component styles. */
  styles: string;
}

/** A validated kit.json. Every path is relative to kit.json, with forward slashes and no `./`. */
export interface Kit {
  canvasKit: KitFormatVersion;
  id: string;
  label: string;
  version: string;
  tokens: { light?: string; dark?: string; base?: string };
  fonts: KitFont[];
  logo?: string;
  icons?: string;
  /** One or two sentences on the look, for choosing between kits. */
  description?: string;
  components?: KitComponents;
  /** More modules a design may import, by name. Each is a .js file in the kit. */
  importMap?: Record<string, string>;
  /** What a checker enforces, as a .json file. */
  rules?: string;
  /** How to design with the kit, as a .md file for Claude and for people. */
  guide?: string;
  /** Optional add-ons per canvas, by canvas name (`doc`, `deck`, `sheet`, `design`, `motion`). */
  canvases: Record<string, string>;
}

/** What a canvas lists in its kit picker. */
export interface KitSummary {
  id: string;
  label: string;
  version: string;
  fonts: string[];
  hasLogo: boolean;
  hasIcons: boolean;
  canvases: string[];
}

export type KitValidation =
  /** `warnings` says which optional parts were left out because something in them is wrong. */
  { ok: true; kit: Kit; warnings?: string[] } | { ok: false; errors: string[] };

const ID = /^[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?$/;
const SEMVER =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;
// Font family names go into CSS, so keep them to letters, digits, spaces and a little punctuation.
const FAMILY = /^[\p{L}\p{N} _.-]{1,64}$/u;
// A module's name in an import: `@kit`, `@acme/motion` or `charts`.
const SPECIFIER = /^@?[a-z0-9][a-z0-9._-]*(?:\/[a-z0-9][a-z0-9._-]*)*$/;
// The page supplies these, so that a design and its kit share one copy.
const PAGE_MODULE = /^react(?:-dom)?(?:\/|$)/;
const WEIGHT_RANGE = /^([1-9]\d{0,3}) ([1-9]\d{0,3})$/;
const TOKEN_THEMES = ['light', 'dark', 'base'] as const;

const isObject = (v: unknown): v is Record<string, unknown> =>
  v !== null && typeof v === 'object' && !Array.isArray(v);

/**
 * Checks a path from kit.json and returns it normalised (no leading `./`, no trailing `/`), or an error.
 * Paths must stay inside the kit folder: no absolute paths, URLs, `..`, backslashes or hidden names.
 */
export function checkKitPath(
  value: unknown,
  field: string,
  extension?: string,
): { path: string } | { error: string } {
  if (typeof value !== 'string' || value.trim() === '') {
    return { error: `${field} must be a path relative to kit.json.` };
  }
  if (value.includes('\\')) {
    return { error: `${field} uses a backslash. Write paths with forward slashes.` };
  }
  if (value.startsWith('/') || /^[a-z][a-z0-9+.-]*:/i.test(value)) {
    return {
      error: `${field} is an absolute path or a URL. Give a path relative to kit.json, such as "fonts/sans.woff2".`,
    };
  }
  let path = value.startsWith('./') ? value.slice(2) : value;
  if (extension === undefined) path = path.replace(/\/+$/, '');
  const segments = path.split('/');
  if (segments.some((s) => s === '..')) {
    return { error: `${field} points outside the kit folder. Keep every file inside it.` };
  }
  if (segments.some((s) => s === '')) {
    return { error: `${field} has an empty part. Check for doubled or trailing slashes.` };
  }
  if (segments.some((s) => s.startsWith('.'))) {
    return {
      error: `${field} points at a hidden file or folder. Use a name that does not start with a dot.`,
    };
  }
  if (extension !== undefined && !path.toLowerCase().endsWith(extension)) {
    return { error: `${field} should be a ${extension} file.` };
  }
  return { path };
}

/** Checks a parsed kit.json against format version 1. Errors are plain sentences for the person. */
export function validateKit(json: unknown): KitValidation {
  if (!isObject(json)) return { ok: false, errors: ['kit.json must be a JSON object.'] };
  const errors: string[] = [];
  // A slip in a part that only some canvases use costs the kit that part, never its colours and fonts.
  const warnings: string[] = [];
  const path = (
    value: unknown,
    field: string,
    extension?: string,
    problems = errors,
  ): string | undefined => {
    const result = checkKitPath(value, field, extension);
    if ('error' in result) {
      problems.push(result.error);
      return undefined;
    }
    return result.path;
  };

  const format = json.canvasKit;
  if (format === undefined) {
    errors.push('canvasKit is missing. Set it to 1.');
  } else if (!(KIT_FORMAT_VERSIONS as readonly unknown[]).includes(format)) {
    errors.push(
      `canvasKit ${JSON.stringify(format)} is not a format this canvas reads. It reads version 1; updating the canvas plugin may help.`,
    );
  }

  const { id, label, version } = json;
  if (typeof id !== 'string' || !ID.test(id)) {
    errors.push(
      'id must be lowercase letters, digits and hyphens, starting and ending with a letter or digit, such as "acme-brand".',
    );
  }
  if (typeof label !== 'string' || label.trim() === '' || label.length > 80) {
    errors.push('label must be a short name for the kit, up to 80 characters.');
  }
  if (typeof version !== 'string' || !SEMVER.test(version)) {
    errors.push(
      'version must be a version number such as "1.2.0", the same as the plugin version.',
    );
  }

  const tokens: Kit['tokens'] = {};
  if (!isObject(json.tokens)) {
    errors.push(
      'tokens must be an object naming the light, dark and base token files (each optional).',
    );
  } else {
    for (const [key, value] of Object.entries(json.tokens)) {
      if (!(TOKEN_THEMES as readonly string[]).includes(key)) {
        errors.push(
          `tokens.${key} is not a token file this canvas knows. Use light, dark or base.`,
        );
        continue;
      }
      const p = path(value, `tokens.${key}`, '.json');
      if (p !== undefined) tokens[key as (typeof TOKEN_THEMES)[number]] = p;
    }
  }

  const fonts: KitFont[] = [];
  if (json.fonts !== undefined) {
    if (!Array.isArray(json.fonts)) {
      errors.push('fonts must be a list of font faces.');
    } else {
      json.fonts.forEach((font: unknown, i) => {
        const field = `fonts[${i}]`;
        if (!isObject(font)) {
          errors.push(`${field} must be an object with family, file, weight and style.`);
          return;
        }
        const before = errors.length;
        const { family, weight, style } = font;
        if (typeof family !== 'string' || !FAMILY.test(family)) {
          errors.push(
            `${field}.family must be a font name of letters, digits, spaces, dots, hyphens or underscores.`,
          );
        }
        const file = path(font.file, `${field}.file`, '.woff2');
        let weightOk = false;
        if (typeof weight === 'number') {
          weightOk = Number.isInteger(weight) && weight >= 1 && weight <= 1000;
        } else if (typeof weight === 'string') {
          const m = WEIGHT_RANGE.exec(weight);
          weightOk = !!m && Number(m[1]) <= Number(m[2]) && Number(m[2]) <= 1000;
        }
        if (!weightOk) {
          errors.push(
            `${field}.weight must be a number from 1 to 1000, or a range such as "100 900" for a variable font.`,
          );
        }
        if (style !== 'normal' && style !== 'italic') {
          errors.push(`${field}.style must be "normal" or "italic".`);
        }
        if (errors.length === before) {
          fonts.push({
            family: family as string,
            file: file!,
            weight: weight as number | string,
            style: style as KitFont['style'],
          });
        }
      });
    }
  }

  const logo = json.logo === undefined ? undefined : path(json.logo, 'logo', '.svg');
  const icons = json.icons === undefined ? undefined : path(json.icons, 'icons');

  const canvases: Record<string, string> = {};
  if (json.canvases !== undefined) {
    if (!isObject(json.canvases)) {
      errors.push(
        'canvases must be an object of folders by canvas name, such as { "doc": "doc" }.',
      );
    } else {
      for (const [name, value] of Object.entries(json.canvases)) {
        if (!ID.test(name)) {
          errors.push(
            `canvases.${name} is not a canvas name. Use lowercase names such as doc or deck.`,
          );
          continue;
        }
        const p = path(value, `canvases.${name}`);
        if (p !== undefined) canvases[name] = p;
      }
    }
  }

  let description: string | undefined;
  if (json.description !== undefined) {
    if (typeof json.description !== 'string' || json.description.length > 300) {
      warnings.push('description must be a sentence or two on the look, up to 300 characters.');
    } else {
      description = json.description.trim() || undefined;
    }
  }

  let components: KitComponents | undefined;
  if (json.components !== undefined) {
    if (!isObject(json.components)) {
      warnings.push('components must be an object with import, catalog, module and styles.');
    } else {
      const { import: name } = json.components;
      const named = typeof name === 'string' && SPECIFIER.test(name) && !PAGE_MODULE.test(name);
      if (!named) {
        warnings.push('components.import must be the name a design imports from, such as "@kit".');
      }
      const catalog = path(json.components.catalog, 'components.catalog', '.json', warnings);
      const module = path(json.components.module, 'components.module', '.js', warnings);
      const styles = path(json.components.styles, 'components.styles', '.css', warnings);
      if (named && catalog !== undefined && module !== undefined && styles !== undefined) {
        components = { import: name, catalog, module, styles };
      }
    }
  }

  let importMap: Record<string, string> | undefined;
  if (json.importMap !== undefined) {
    if (!isObject(json.importMap)) {
      warnings.push(
        'importMap must be an object of .js files by module name, such as { "charts": "lib/charts.js" }.',
      );
    } else {
      importMap = {};
      for (const [name, value] of Object.entries(json.importMap)) {
        if (!SPECIFIER.test(name)) {
          warnings.push(
            `importMap.${name} is not a module name. Use lowercase names such as charts or @acme/charts.`,
          );
          continue;
        }
        if (PAGE_MODULE.test(name)) {
          warnings.push(`importMap.${name} is supplied by the page. Leave it out.`);
          continue;
        }
        if (isObject(json.components) && name === json.components.import) {
          warnings.push(`importMap.${name} is already the name of the kit's components.`);
          continue;
        }
        const p = path(value, `importMap.${name}`, '.js', warnings);
        if (p !== undefined) importMap[name] = p;
      }
    }
  }

  const rules = json.rules === undefined ? undefined : path(json.rules, 'rules', '.json', warnings);
  const guide = json.guide === undefined ? undefined : path(json.guide, 'guide', '.md', warnings);

  if (errors.length) return { ok: false, errors };
  const kit: Kit = {
    canvasKit: format as KitFormatVersion,
    id: id as string,
    label: (label as string).trim(),
    version: version as string,
    tokens,
    fonts,
    canvases,
  };
  if (logo !== undefined) kit.logo = logo;
  if (icons !== undefined) kit.icons = icons;
  if (description !== undefined) kit.description = description;
  if (components !== undefined) kit.components = components;
  if (importMap !== undefined) kit.importMap = importMap;
  if (rules !== undefined) kit.rules = rules;
  if (guide !== undefined) kit.guide = guide;
  return warnings.length ? { ok: true, kit, warnings } : { ok: true, kit };
}

/** The few facts a kit picker shows. */
export function summarizeKit(kit: Kit): KitSummary {
  return {
    id: kit.id,
    label: kit.label,
    version: kit.version,
    fonts: [...new Set(kit.fonts.map((f) => f.family))],
    hasLogo: kit.logo !== undefined,
    hasIcons: kit.icons !== undefined,
    canvases: Object.keys(kit.canvases),
  };
}
