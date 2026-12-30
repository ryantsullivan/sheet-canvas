import { useEffect } from 'react';
import { CopyForClaude, useAllFiles, THE_AI } from '@canvas/design';
import { describe } from './live/books';
import { useSlow } from './useSlow';
import type { WorkbookState } from './workbook';

/** What stands in the place of a workbook that is not open: it opens now, or it can't. */
export function Unopened({
  problem,
  offline,
}: {
  problem: WorkbookState['problem'];
  offline: boolean;
}) {
  const home = useAllFiles();
  const slow = useSlow(!problem && !offline);
  if (!problem && !offline)
    return (
      <p className="sc-empty" role="status">
        {slow
          ? 'Opening the workbook. A large one takes a little longer, as all of it is calculated.'
          : 'Opening the workbook'}
      </p>
    );
  return (
    <main className="sc-unopened">
      <h1>{problem ? 'This workbook cannot be opened' : 'The canvas has stopped'}</h1>
      <p role="status">
        {!problem
          ? `Ask ${THE_AI} to open the workbook again. This page then goes on by itself.`
          : problem.ask
            ? `${problem.why} Your files are left as they are. Once ${THE_AI} has repaired it, it opens here by itself.`
            : problem.why}
      </p>
      <div>
        {problem?.ask && <CopyForClaude text={problem.ask} word="workbook" />}
        {problem && <a href={home}>All files</a>}
      </div>
    </main>
  );
}

/** How often it is looked for again, in milliseconds. */
const AGAIN = 3000;

/** What a link shows when its workbook is gone. Once it is there, as when a delete is undone, it opens. */
export function NotHere({ path }: { path: string }) {
  const home = useAllFiles();
  useEffect(() => {
    document.title = 'This workbook is not here';
    const look = async () => {
      if (document.hidden) return;
      // With the place in it that the link leads to.
      if (await describe(path).catch(() => null)) location.reload();
    };
    const again = setInterval(() => void look(), AGAIN);
    return () => clearInterval(again);
  }, [path]);
  return (
    <main className="sc-unopened">
      <h1>This workbook is not here.</h1>
      <p>It may have been renamed, moved or deleted.</p>
      <p className="dc-file-path">{path}</p>
      <div>
        <a className="dc-button dc-button-primary dc-button-md" href={home}>
          All files
        </a>
      </div>
    </main>
  );
}
