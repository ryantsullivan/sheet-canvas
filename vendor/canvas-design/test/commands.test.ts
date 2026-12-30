import { describe, expect, it } from 'vitest';
import { commandFor, pressesKeys, typesSign, type Command } from '../src/commands';

const key = (key: string, code: string, held: Partial<KeyboardEvent> = {}) =>
  ({
    key,
    code,
    altKey: false,
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    ...held,
  }) as KeyboardEvent;

describe('pressesKeys', () => {
  it('takes Mod as Command on a Mac and Control elsewhere', () => {
    expect(pressesKeys(key('z', 'KeyZ', { ctrlKey: true }), 'Mod-Z', false)).toBe(true);
    expect(pressesKeys(key('z', 'KeyZ', { ctrlKey: true }), 'Mod-Z', true)).toBe(false);
    expect(pressesKeys(key('z', 'KeyZ', { metaKey: true }), 'Mod-Z', true)).toBe(true);
  });

  it('goes by the place of the key where Alt changes what it types', () => {
    expect(pressesKeys(key('µ', 'KeyM', { altKey: true }), 'Alt-M', true)).toBe(true);
  });

  it('never moves a Latin letter to where another layout has it', () => {
    expect(pressesKeys(key('w', 'KeyZ', { ctrlKey: true }), 'Mod-Z', false)).toBe(false);
    // Typed with the third signs of a layout, on a system that reports only Control and Alt.
    const third = key('ń', 'KeyN', { ctrlKey: true, altKey: true });
    expect(pressesKeys(third, 'Mod-Alt-N', false)).toBe(false);
    expect(pressesKeys(key('т', 'KeyN', { ctrlKey: true }), 'Mod-N', false)).toBe(true);
  });

  it('never matches a command without keys', () => {
    expect(pressesKeys(key('Unidentified', ''), '', false)).toBe(false);
  });

  it('takes a sign by what is typed, whatever the layout needs held for it', () => {
    const slash = key('/', 'Digit7', { ctrlKey: true, shiftKey: true });
    expect(pressesKeys(slash, 'Mod-/', false)).toBe(true);
    // Where that layout has minus, the first layout has the slash.
    const minus = key('-', 'Slash', { ctrlKey: true });
    expect(pressesKeys(minus, 'Mod-/', false)).toBe(false);
    expect(pressesKeys(minus, 'Mod-Minus', false)).toBe(true);
    expect(pressesKeys(key('?', 'Slash', { shiftKey: true }), '?', false)).toBe(true);
    expect(pressesKeys(key('ß', 'Minus', { ctrlKey: true }), 'Mod-Minus', false)).toBe(false);
    expect(pressesKeys(key('ü', 'BracketLeft', { ctrlKey: true }), 'Mod-[', false)).toBe(true);
  });

  it('takes a sign typed with AltGr, and not the letters it types', () => {
    const altGr = { ctrlKey: true, altKey: true, getModifierState: () => true };
    expect(pressesKeys(key('[', 'Digit8', altGr), '[', false)).toBe(true);
    expect(pressesKeys(key('ż', 'KeyZ', altGr), 'Mod-Alt-Z', false)).toBe(false);
    expect(pressesKeys(key('ż', 'KeyZ', altGr), 'Z', false)).toBe(false);
  });

  it('takes a sign with Alt', () => {
    expect(pressesKeys(key('-', 'Minus', { altKey: true }), 'Alt-Minus', false)).toBe(true);
    expect(pressesKeys(key('–', 'Minus', { altKey: true }), 'Alt-Minus', true)).toBe(true);
    expect(pressesKeys(key('-', 'Minus'), 'Alt-Minus', false)).toBe(false);
  });
});

describe('commandFor', () => {
  const command = (id: string, keys: string, alsoKeys?: string[]): Command => ({
    id,
    title: id,
    group: 'View',
    keys,
    alsoKeys,
    enabled: true,
    run: () => {},
  });

  it('prefers the command that names what is held', () => {
    const both = [command('in', 'Mod-='), command('most', 'Mod-Shift-=')];
    const plus = key('+', 'Equal', { ctrlKey: true, shiftKey: true });
    expect(commandFor(plus, both, false)?.id).toBe('most');
    expect(commandFor(plus, both.slice(0, 1), false)?.id).toBe('in');
    expect(commandFor(key('=', 'Equal', { ctrlKey: true }), both, false)?.id).toBe('in');
  });

  it('takes the one that can be done now where two share a key', () => {
    const [accept, add] = [command('accept', 'Mod-Enter'), command('add', 'Mod-Enter')];
    const enter = key('Enter', 'Enter', { ctrlKey: true });
    const off = (c: Command) => ({ ...c, enabled: false });
    expect(commandFor(enter, [accept, add], false)?.id).toBe('accept');
    expect(commandFor(enter, [off(accept), add], false)?.id).toBe('add');
    expect(commandFor(enter, [off(accept), off(add)], false)?.id).toBe('accept');
  });

  it('does not turn to a looser fit when the exact one is off', () => {
    const plus = key('+', 'Equal', { ctrlKey: true, shiftKey: true });
    const most = { ...command('most', 'Mod-Shift-='), enabled: false };
    expect(commandFor(plus, [command('in', 'Mod-='), most], false)?.id).toBe('most');
  });

  it('runs a command by any of its keys', () => {
    const redo = [command('redo', 'Mod-Shift-Z', ['Mod-Y'])];
    expect(commandFor(key('y', 'KeyY', { ctrlKey: true }), redo, false)?.id).toBe('redo');
  });
});

describe('typesSign', () => {
  it('leaves signs typed with Alt or AltGr to the field', () => {
    expect(typesSign(key('@', 'KeyL', { altKey: true }), true)).toBe(true);
    expect(typesSign(key('Dead', 'KeyN', { altKey: true }), true)).toBe(true);
    const altGr = { ctrlKey: true, altKey: true, getModifierState: () => true };
    expect(typesSign(key('ż', 'KeyZ', altGr), false)).toBe(true);
    expect(typesSign(key('m', 'KeyM', { altKey: true }), false)).toBe(false);
  });
});
