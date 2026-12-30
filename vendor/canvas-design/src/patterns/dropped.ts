import { useEffect, useEffectEvent, useState } from 'react';

/** Where files are held or dropped: over the form that gives them to Claude, or anywhere else. */
export type DropPlace = 'form' | 'page';

/** On an element, says that files dropped in it are for Claude. */
export const TAKES_FILES = { 'data-takes-files': '' };

const hasFiles = (e: DragEvent) => !!e.dataTransfer?.types.includes('Files');
const placeOf = (e: DragEvent): DropPlace =>
  e.target instanceof Element && e.target.closest('[data-takes-files]') ? 'form' : 'page';

/** The files, and the names of what are folders, which a page cannot read as files. */
function sorted({ items, files }: DataTransfer): { files: File[]; folders: string[] } {
  const folders = [...items].flatMap((item) => {
    const entry = item.kind === 'file' ? item.webkitGetAsEntry() : null;
    return entry?.isDirectory ? [entry.name] : [];
  });
  return { files: [...files].filter((f) => !folders.includes(f.name)), folders };
}

/**
 * Takes the files that are dropped anywhere on the page, which the browser would else open in its place.
 * Answers where some are held over it now.
 */
export function useDropped(
  takes: boolean,
  onDrop: (files: File[], place: DropPlace, folders: string[]) => void,
): DropPlace | null {
  const [over, setOver] = useState<DropPlace | null>(null);
  const dropped = useEffectEvent(onDrop);
  useEffect(() => {
    if (!takes) return;
    const hold = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      e.dataTransfer!.dropEffect = 'copy';
      setOver(placeOf(e));
    };
    // Between two elements it goes on to the next one, and to none as it leaves the page.
    const leave = (e: DragEvent) => !e.relatedTarget && setOver(null);
    const drop = (e: DragEvent) => {
      setOver(null);
      if (!hasFiles(e)) return;
      e.preventDefault();
      const { files, folders } = sorted(e.dataTransfer!);
      dropped(files, placeOf(e), folders);
    };
    addEventListener('dragenter', hold);
    addEventListener('dragover', hold);
    addEventListener('dragleave', leave);
    addEventListener('drop', drop);
    return () => {
      removeEventListener('dragenter', hold);
      removeEventListener('dragover', hold);
      removeEventListener('dragleave', leave);
      removeEventListener('drop', drop);
      setOver(null);
    };
  }, [takes]);
  return over;
}
