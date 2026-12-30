// The free check of an eval suite: a small one passes, and each kind of mistake is found.
import { describe, it, expect, afterAll, vi } from 'vitest';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {
  checkEvals,
  checkExpectPattern,
  parseFrontmatter,
  parseYaml,
  runEvalCheck,
  skillNamesFrom,
} from '../plugin/evals.mjs';

const P = 'mcp__plugin_fleet-canvas_engine__';

const tempRoots: string[] = [];
afterAll(() => {
  for (const dir of tempRoots) fs.rmSync(dir, { recursive: true, force: true });
});

const TOOLS = JSON.stringify({
  tools: [
    {
      name: 'read_doc',
      description: 'Read a doc.',
      inputSchema: {
        type: 'object',
        properties: { path: { type: 'string' }, range: { type: 'string' } },
        required: ['path'],
      },
    },
    {
      name: 'propose_edit',
      description: 'Propose a change.',
      inputSchema: {
        type: 'object',
        properties: {
          path: { type: 'string' },
          find: { type: 'string' },
          replace: { type: 'string' },
          reason: { type: 'string' },
          mode: { type: 'string', enum: ['suggest', 'direct'] },
        },
        required: ['path', 'replace', 'reason'],
      },
    },
  ],
});

/** A small suite that passes; each test overrides or removes files from it. */
function baseSuite(): Record<string, string | null> {
  return {
    '.claude-plugin/plugin.json': JSON.stringify({ name: 'fleet-canvas' }),
    'skills/fleet-canvas/SKILL.md':
      '---\nname: fleet-canvas\ndescription: Core skill.\n---\n\nBody.\n',
    'evals/mocks/engine/_tools.json': TOOLS,
    'evals/mocks/engine/read_doc.md':
      '---\nexpect:\n  path: string\n---\n\n[b1 paragraph] Hello.\n',
    'evals/mocks/engine/propose_edit.md':
      '---\nexpect:\n  reason: /^\\S/\n---\n\nSuggestion added: {{input.reason}}\n',
    'evals/edit-case/prompt.md': `---\ntags: [smoke]\nmax_turns: 20\nallowed_tools: [Skill, Read, ${P}read_doc, ${P}propose_edit]\n---\n\nTighten the intro of docs/a.md.\n`,
    'evals/edit-case/graders/steps.md': `---\ntype: tool_order\nbefore: ${P}read_doc\nafter: ${P}propose_edit\n---\n`,
    'evals/edit-case/graders/result.md':
      '---\ntype: llm\nfocus: mock_calls\n---\n\nPASS if the edit is shorter.\nFAIL if it is not.\n',
    'evals/edit-case/graders/skill.md':
      '---\ntype: tool_used\ntool: Skill\ninput_match: \'"skill"\\s*:\\s*"(?:[\\w-]+:)?fleet-canvas"\'\n---\n',
  };
}

function writeSuite(overrides: Record<string, string | null> = {}): string {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'check-evals-'));
  tempRoots.push(root);
  const files = { ...baseSuite(), ...overrides };
  for (const [rel, content] of Object.entries(files)) {
    if (content === null) continue;
    const file = path.join(root, rel);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, content);
  }
  return root;
}

function problemsOf(overrides: Record<string, string | null>): string[] {
  return checkEvals(writeSuite(overrides)).problems;
}

describe('a small valid suite', () => {
  it('has no problems and no warnings', () => {
    const result = checkEvals(writeSuite());
    expect(result.problems).toEqual([]);
    expect(result.warnings).toEqual([]);
    expect(result.stats).toMatchObject({ cases: 1, graders: 3, mocks: 2, tools: 2 });
  });
});

describe('what skills and agents name', () => {
  const skill = (body: string) => ({
    'skills/fleet-canvas/SKILL.md': `---\nname: fleet-canvas\ndescription: Core skill.\n---\n\n${body}\n`,
  });

  it('is there: tools, commands and files', () => {
    const body =
      'Use `propose_edit {path}`, then /fleet-canvas:fleet-canvas and `${CLAUDE_PLUGIN_ROOT}/skills/`.';
    expect(problemsOf(skill(body))).toEqual([]);
  });

  it('is reported when it is not', () => {
    expect(problemsOf(skill('Use `make_posters {path}`.'))).toEqual([
      expect.stringMatching(/names the tool "make_posters", which the engine does not have/),
    ]);
    expect(problemsOf(skill('Try /fleet-canvas:posters.'))).toEqual([
      expect.stringMatching(/offers \/fleet-canvas:posters, which is not a skill/),
    ]);
    expect(problemsOf(skill('See ${CLAUDE_PLUGIN_ROOT}/posters/a.md.'))).toEqual([
      expect.stringMatching(/points at posters\/a\.md, which the plugin does not have/),
    ]);
  });

  it('may be a name that the canvas says is no tool', () => {
    const root = writeSuite(skill('Pass `share_anyway`.'));
    expect(checkEvals(root).problems).toHaveLength(1);
    expect(checkEvals(root, { notTools: ['share_anyway'] }).problems).toEqual([]);
  });
});

it('takes the name of the server from the canvas', () => {
  expect(checkEvals(writeSuite(), { server: 'studio' }).problems).toContainEqual(
    expect.stringMatching(/mocks\/studio\/_tools\.json: missing/),
  );
});

describe('broken suites', () => {
  it('reports an unknown grader type', () => {
    const problems = problemsOf({
      'evals/edit-case/graders/steps.md': '---\ntype: tool_called\ntool: Read\n---\n',
    });
    expect(problems).toEqual([
      expect.stringMatching(/steps\.md: grader has unknown type "tool_called"/),
    ]);
  });

  it('reports a regex pattern that does not compile', () => {
    const problems = problemsOf({
      'evals/edit-case/graders/link.md': "---\ntype: regex\npattern: 'token=([a-f'\n---\n",
    });
    expect(problems).toEqual([expect.stringMatching(/link\.md: grader pattern does not compile/)]);
  });

  it('reports an input_match that does not compile', () => {
    const problems = problemsOf({
      'evals/edit-case/graders/steps.md': `---\ntype: tool_used\ntool: ${P}propose_edit\ninput_match: '"reason"\\s*:\\s*"(['\n---\n`,
    });
    expect(problems).toEqual([expect.stringMatching(/input_match does not compile/)]);
  });

  it('reports an inline flag group and bad flags', () => {
    const problems = problemsOf({
      'evals/edit-case/graders/a.md': "---\ntype: regex\npattern: '(?i)done'\n---\n",
      'evals/edit-case/graders/b.md': '---\ntype: regex\npattern: done\nflags: iq\n---\n',
    });
    expect(problems).toEqual([
      expect.stringMatching(/a\.md: .*inline flag group/),
      expect.stringMatching(/b\.md: .*flags "iq"/),
    ]);
  });

  it('reports an unknown tool of the plugin in a grader, allowed_tools and the prompt text', () => {
    const problems = problemsOf({
      'evals/edit-case/prompt.md': `---\nallowed_tools: [Read, ${P}rewrite_doc]\n---\n\nUse ${P}summarise if you can.\n`,
      'evals/edit-case/graders/steps.md': `---\ntype: tool_used\ntool: ${P}apply_edit\n---\n`,
    });
    expect(
      problems.some((p) =>
        /prompt\.md: allowed_tools entry .*rewrite_doc.*no tool "rewrite_doc"/.test(p),
      ),
    ).toBe(true);
    expect(problems.some((p) => /prompt\.md: names .*summarise/.test(p))).toBe(true);
    expect(problems.some((p) => /steps\.md: grader tool .*no tool "apply_edit"/.test(p))).toBe(
      true,
    );
  });

  it('reports a tool of the plugin given by its short name', () => {
    const problems = problemsOf({
      'evals/edit-case/graders/steps.md': '---\ntype: tool_used\ntool: propose_edit\n---\n',
    });
    expect(problems).toEqual([
      expect.stringMatching(/needs its full name, mcp__plugin_fleet-canvas_engine__propose_edit/),
    ]);
  });

  it('reports a mock file for a tool that is not in the tool list', () => {
    const problems = problemsOf({
      'evals/mocks/engine/delete_doc.md': 'Deleted.\n',
      'evals/edit-case/mocks/engine/rename_doc.md': 'Renamed.\n',
    });
    expect(problems).toEqual([
      expect.stringMatching(/mocks\/engine\/delete_doc\.md: mocks a tool "delete_doc"/),
      expect.stringMatching(/edit-case\/mocks\/engine\/rename_doc\.md: mocks a tool "rename_doc"/),
    ]);
  });

  it('reports a case with no graders', () => {
    const problems = problemsOf({
      'evals/edit-case/graders/steps.md': null,
      'evals/edit-case/graders/result.md': null,
      'evals/edit-case/graders/skill.md': null,
    });
    expect(problems).toEqual([expect.stringMatching(/evals\/edit-case: has no graders/)]);
  });

  it('reports unknown keys and out-of-range run fields', () => {
    const problems = problemsOf({
      'evals/edit-case/prompt.md': '---\nmax_turn: 20\nruns: 80\nenv:\n  TOKEN: x\n---\n\nDo it.\n',
    });
    expect(problems).toEqual(
      expect.arrayContaining([
        expect.stringMatching(/unknown key "max_turn"/),
        expect.stringMatching(/runs must be a whole number from 1 to 50/),
        expect.stringMatching(/env key "TOKEN"/),
      ]),
    );
  });

  it('reports missing required grader options and an llm grader without criteria', () => {
    const problems = problemsOf({
      'evals/edit-case/graders/steps.md': `---\ntype: tool_order\nbefore: ${P}read_doc\n---\n`,
      'evals/edit-case/graders/result.md': '---\ntype: llm\n---\n',
    });
    expect(problems).toEqual([
      expect.stringMatching(/result\.md: grader \(llm\) needs criteria/),
      expect.stringMatching(/steps\.md: grader \(tool_order\) needs after/),
    ]);
  });

  it('reports frontmatter that does not parse', () => {
    const problems = problemsOf({
      'evals/edit-case/prompt.md': '---\ntags: [smoke\n---\n\nDo it.\n',
    });
    expect(problems).toEqual([expect.stringMatching(/prompt\.md: frontmatter does not parse/)]);
  });

  it('reports a skill that a Skill grader names but skills/ lacks', () => {
    const problems = problemsOf({
      'evals/edit-case/graders/skill.md':
        '---\ntype: tool_used\ntool: Skill\ninput_match: \'"skill"\\s*:\\s*"(?:[\\w-]+:)?(?:fleet-canvas|polish)"\'\n---\n',
    });
    expect(problems).toEqual([
      expect.stringMatching(/skills\/polish\/SKILL\.md: named by a Skill grader but missing/),
    ]);
  });

  it('warns but does not fail when skills/ is missing', () => {
    const result = checkEvals(writeSuite({ 'skills/fleet-canvas/SKILL.md': null }));
    expect(result.problems).toEqual([]);
    expect(result.warnings).toEqual([expect.stringMatching(/skills: not found/)]);
  });

  it('reports mock expect rules outside the dialect or naming unknown arguments', () => {
    const problems = problemsOf({
      'evals/mocks/engine/propose_edit.md':
        '---\nexpect:\n  reason: /^(fix|tighten)/\n  severity: string\n---\n\nOk {{input.why}}\n',
    });
    expect(problems).toEqual([
      expect.stringMatching(/expect reason: .*group or alternation/),
      expect.stringMatching(/expect key "severity" is not an argument of propose_edit/),
      expect.stringMatching(/\{\{input\.why\}\} is not an argument of propose_edit/),
    ]);
  });

  it('reports expect rules that would abort a valid call', () => {
    const problems = problemsOf({
      'evals/mocks/engine/read_doc.md':
        '---\nexpect:\n  path: string\n  range.0: string\n---\n\n[b1 paragraph] Hello.\n',
      'evals/mocks/engine/propose_edit.md':
        '---\nexpect:\n  reason: /^\\S/\n  mode: [suggest]\n---\n\nSuggestion added.\n',
    });
    expect(problems).toEqual(
      expect.arrayContaining([
        expect.stringMatching(/expect key "range.0" is optional for read_doc/),
        expect.stringMatching(/expect key "mode" is optional for propose_edit/),
        expect.stringMatching(/expect mode leaves out values propose_edit accepts: direct/),
      ]),
    );
  });

  it('reports a missing scaffold script and a case.yaml without schema_version', () => {
    const problems = problemsOf({
      'evals/edit-case/case.yaml': 'name: edit-case\ncontext:\n  scaffold_script: fixture.sh\n',
    });
    expect(problems).toEqual([
      expect.stringMatching(/case\.yaml: needs schema_version: "1\.1"/),
      expect.stringMatching(/case\.yaml: context\.scaffold_script "fixture\.sh" does not exist/),
    ]);
  });

  it('fails the command and lists the problems', () => {
    const root = writeSuite({ 'evals/edit-case/graders/steps.md': '---\ntype: nope\n---\n' });
    const said = vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(runEvalCheck(root)).toBe(false);
    expect(said.mock.calls.join('\n')).toMatch(/unknown type "nope"/);
    said.mockRestore();
  });
});

describe('the YAML subset', () => {
  it('reads nested maps, lists of maps, inline collections and quoted strings', () => {
    const doc = parseYaml(
      [
        'type: tool_order',
        'after:',
        '  tool: Read',
        '  input_match: \'"path"\\s*:\\s*"a\'\'b"\'',
        'tags: [smoke, "full, slow"]',
        'graders:',
        '  - name: one',
        '    min: 0',
        '  - two # comment',
        'criteria: |',
        '  PASS if yes.',
        '  FAIL if no.',
      ].join('\n'),
    );
    expect(doc).toEqual({
      type: 'tool_order',
      after: { tool: 'Read', input_match: '"path"\\s*:\\s*"a\'b"' },
      tags: ['smoke', 'full, slow'],
      graders: [{ name: 'one', min: 0 }, 'two'],
      criteria: 'PASS if yes.\nFAIL if no.\n',
    });
  });

  it('keeps a # inside quotes and cuts a trailing comment', () => {
    expect(
      parseYaml(`pattern: 'issue #12'\ndescription: "see #3" # note\nplain: a # gone`),
    ).toEqual({ pattern: 'issue #12', description: 'see #3', plain: 'a' });
  });

  it('reads a flow list that Prettier wrapped over several lines', () => {
    expect(
      parseYaml('allowed_tools:\n  [\n    Read,\n    "a]b",\n    Grep,\n  ]\nmax_turns: 3'),
    ).toEqual({
      allowed_tools: ['Read', 'a]b', 'Grep'],
      max_turns: 3,
    });
  });

  it('rejects a plain value with ": " in it, as YAML does', () => {
    expect(() => parseYaml('description: Note: this breaks')).toThrow(/quote it/);
  });

  it('splits frontmatter from the body', () => {
    expect(parseFrontmatter('---\ntype: llm\n---\n\nPASS if x.\n')).toEqual({
      data: { type: 'llm' },
      body: '\nPASS if x.\n',
    });
    expect(parseFrontmatter('Just a body.\n')).toEqual({ data: {}, body: 'Just a body.\n' });
  });
});

describe('helpers', () => {
  it('reads skill names from Skill input_match patterns', () => {
    expect(skillNamesFrom('"skill"\\s*:\\s*"(?:[\\w-]+:)?(?:fleet-canvas|review)"')).toEqual([
      'fleet-canvas',
      'review',
    ]);
    expect(skillNamesFrom('"skill"\\s*:\\s*"(?:[\\w-]+:)?watch"')).toEqual(['watch']);
  });

  it('accepts the expect dialect and rejects what it leaves out', () => {
    expect(checkExpectPattern('/^\\S/')).toBeNull();
    expect(checkExpectPattern('/^[a-z]{2,8}$/i')).toBeNull();
    expect(checkExpectPattern('/a|b/')).toMatch(/alternation/);
    expect(checkExpectPattern('/x/g')).toMatch(/flags i and s/);
  });
});
