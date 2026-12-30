// The clipboard from a menu. With the keys, the browser hands it to the cells itself.

/** Puts cells on the clipboard. False when the browser does not let the page do so. */
export async function writeCells({ text, html }: { text: string; html: string }): Promise<boolean> {
  try {
    const as = (type: string, what: string) => ({ [type]: new Blob([what], { type }) });
    await navigator.clipboard.write([
      new ClipboardItem({ ...as('text/plain', text), ...as('text/html', html) }),
    ]);
    return true;
  } catch {
    return false;
  }
}

/** What the clipboard holds, or null when the browser or the person does not let the page read it. */
export async function readCells(): Promise<{ text: string; html: string } | null> {
  try {
    const items = await navigator.clipboard.read();
    const read = async (type: string) => {
      const item = items.find((one) => one.types.includes(type));
      return item ? (await item.getType(type)).text() : '';
    };
    return { text: await read('text/plain'), html: await read('text/html') };
  } catch {
    return null;
  }
}
