import { describe, expect, it } from 'vitest';
import { inName, matching } from '../src/matching';
import sameWords from './fixtures/same-words.json';

describe('matching', () => {
  it('finds by whole words and by how they begin', () => {
    expect(matching('New slide', 'new sl')).toBeGreaterThan(0);
    expect(matching('Zoom to 100%', '100')).toBeGreaterThan(0);
    expect(matching('Text', 'textbox', ['words', 'box'])).toBeGreaterThan(0);
    for (const typed of ['undo ai', 'undo the ai', "undo ai's", 'ai change'])
      expect(matching('Undo the AI’s last change', typed)).toBeGreaterThan(0.5);
  });

  it('makes no difference between letters with an accent and without, or 1,150 and 1150', () => {
    // The engine has the same pairs in the tests of its `found.rs`.
    for (const [one, other] of sameWords) {
      expect(matching(one!, other!), one).toBeGreaterThan(0.5);
      expect(matching(other!, one!), other).toBeGreaterThan(0.5);
    }
    expect(matching('がいこく', 'かい')).toBe(0);
  });

  it('does not take letters that only come in the same order', () => {
    const present = ['play', 'full screen', 'slideshow', 'talk', 'notes'];
    expect(matching('Present from the start', 'storyline', present)).toBe(0);
    expect(matching('Speaker notes', 'the')).toBe(0);
    expect(matching('Undo', '?')).toBe(0);
  });

  it('puts the nearest name first', () => {
    expect(matching('Speaker notes', 'notes', ['talk'])).toBeGreaterThan(
      matching('Present', 'notes', ['notes']),
    );
    expect(matching('Zoom to fit', 'zoom to')).toBeGreaterThan(matching('Zoom in', 'zoom to'));
  });
});

it('has every word in its name, or not', () => {
  expect(inName('Launch poster', 'poster la')).toBe(true);
  expect(inName('Zoom to fit', 'zoom to')).toBe(true);
  expect(inName('Show saved directions', 'save as')).toBe(false);
});
