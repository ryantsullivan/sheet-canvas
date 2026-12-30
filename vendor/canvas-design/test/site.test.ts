import { describe, expect, it } from 'vitest';
import { band, sections } from '../plugin/site.mjs';
import { markdown } from '../plugin/site-markdown.mjs';

describe('the documentation site', () => {
  it('leaves out what only developers need, and takes no heading from code', () => {
    const found = sections(
      '# a\n\n<!-- source-only -->\n## Develop\n<!-- /source-only -->\n## Install\n\n```sh\n# a note\n```\n',
    );
    expect(found.map((s) => s.title)).toEqual(['a', 'Install']);
  });

  it('puts readable words on the ground of each icon', () => {
    expect(band('#1f7b5a')).toEqual({ ground: '#1e7656', ink: '#fffaf0' });
    expect(band('#efa325').ink).toBe('#160c20');
    expect(band('#dd5232').ground).not.toBe('#dd5232');
  });

  it('keeps code inside a numbered step', () => {
    const html = markdown('1. Say it:\n\n   ```\n   /a <b>\n   ```\n\n2. Open **it**.');
    expect(html).toContain('<pre tabindex="0"><code>/a &lt;b&gt;</code></pre>');
    expect(html.match(/<li>/g)).toHaveLength(2);
    expect(html).toContain('<strong>it</strong>');
  });

  it('sets keys as words, and commands as code', () => {
    expect(markdown('Press `Ctrl K` or `/new`.')).toBe(
      '<p>Press <kbd>Ctrl K</kbd> or <code>/new</code>.</p>',
    );
  });

  it('leaves stars in code alone, and bold around code', () => {
    expect(markdown('`__bold__` is `**bold**`, **and `a` too**.')).toBe(
      '<p><code>__bold__</code> is <code>**bold**</code>, <strong>and <code>a</code> too</strong>.</p>',
    );
  });

  it('keeps the words of a link to a file, without the link', () => {
    expect(markdown('See [the format](docs/FORMAT.md) and [a site](https://a.example).')).toBe(
      '<p>See the format and <a href="https://a.example">a site</a>.</p>',
    );
  });
});
