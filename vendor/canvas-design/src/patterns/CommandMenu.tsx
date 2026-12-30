import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Command as Cmdk } from 'cmdk';
import { Dialog } from 'radix-ui';
import { offer, type Command } from '../commands';
import { Kbd } from '../components/Button';
import { cameFromBeforePress, giveBack, leaveGoneOn } from '../components/focus';
import { Check, Search } from '../icons';
import { inName, matching } from '../matching';
import { fitOf, isHere, Marked, openedLast, useInside, type FileFinder } from './finder';
import { capital, keyOf, type HomeFile } from './homeFiles';

/** How many files there are under each heading. */
const RECENT = 5;
const BY_TITLE = 8;
const INSIDE = 8;
/** How long to wait before asking again where titles are still being read, and where nobody answered. */
const AGAIN = 1000;
const RETRY = 5000;

type Files = Awaited<ReturnType<FileFinder['list']>>;
const NO_FILES: Files = { files: [], kinds: [] };

const canOpen = (file: HomeFile) => !!file.href && !file.problem;

/**
 * Every action, found by typing part of its name, with the key that runs it. `more` are found by typing
 * only, such as each kind of a thing, or a field in a panel: too many to list, and without a key. With
 * `files` it finds every file of the project as well: by its title and by what is written in it. In the
 * page of a canvas that is `projectFiles`.
 */
export function CommandMenu({
  commands,
  more = [],
  files: finder,
  open,
  onOpenChange,
  otherwise,
}: {
  commands: Command[];
  more?: Command[];
  files?: FileFinder;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** What is offered when no command has a name like what was typed, such as asking Claude for it. */
  otherwise?: (typed: string) => Command | null;
}) {
  // Runs once the menu has closed and given focus back, so a command can move focus itself.
  const chosen = useRef<Command | null>(null);
  const [typed, setTyped] = useState('');
  // It opens by a key too, so it is told where focus goes back to.
  const from = useRef<ReturnType<typeof cameFromBeforePress>>(null);
  const run = () => {
    const command = chosen.current;
    chosen.current = null;
    if (command) setTimeout(command.run);
  };
  useLayoutEffect(() => {
    if (!open) return;
    // Opened again before the last closing was over: what was chosen then still runs.
    run();
    from.current = cameFromBeforePress();
    setTyped('');
  }, [open]);
  const [{ files, kinds }, setFiles] = useState(NO_FILES);
  /** Whether the files were listed since the menu opened. */
  const [known, setKnown] = useState(false);
  /** Nobody answered when the files were asked for. */
  const [away, setAway] = useState(false);
  /** The line that Enter chooses, and whether the person went to it. */
  const [line, setLine] = useState('');
  const moved = useRef(false);
  const latest = useRef(finder);
  latest.current = finder;
  useEffect(() => {
    if (!open) return;
    moved.current = false;
    setLine('');
    if (!latest.current) return;
    let closed = false;
    setKnown(false);
    setAway(false);
    let timer: ReturnType<typeof setTimeout>;
    /** What was listed since the menu opened stays when a later answer does not come. */
    let listed = false;
    const look = async () => {
      // Without an answer the menu has its commands all the same.
      const all = await latest.current!.list().catch(() => null);
      if (closed) return;
      if (all || !listed) setFiles(all ?? NO_FILES);
      listed ||= !!all;
      setKnown(true);
      setAway(!all);
      if (!all || all.unfinished) timer = setTimeout(() => void look(), all ? AGAIN : RETRY);
    };
    void look();
    return () => {
      closed = true;
      clearTimeout(timer);
    };
  }, [open]);
  const text = typed.trim();
  const { found: inside, stale, busy, failed } = useInside(open ? finder?.inside : undefined, text);
  const kindOf = (id?: string) => kinds.find((k) => k.id === id);
  const go = (href: string) => () => (finder?.open ? finder.open(href) : location.assign(href));
  const fileItem = (file: HomeFile) => (
    <Item
      key={keyOf(file)}
      command={offer(`file-${keyOf(file)}`, file.title || file.path, go(file.href!), {
        icon: kindOf(file.kind)?.icon,
        enabled: canOpen(file),
      })}
      about={
        file.problem
          ? 'Cannot be opened'
          : file.href
            ? file.path
            : `${capital(kindOf(file.kind)?.one ?? 'file')} that is not open here. See All files.`
      }
      onChoose={choose}
    />
  );
  // As they were while the menu closes. The page of the canvas draws again often, with this in it.
  const shown = useRef<HomeFile[]>([]);
  const byTitle = useMemo(() => {
    if (!open) return shown.current;
    const fits = text
      ? files.map((file) => ({ file, fit: fitOf(file, text, kindOf(file.kind)) }))
      : [];
    return (shown.current = fits
      .filter(({ fit }) => fit > 0)
      .sort((a, b) => Number(!!b.file.href) - Number(!!a.file.href) || b.fit - a.fit)
      .slice(0, BY_TITLE)
      .map(({ file }) => file));
  }, [open, text, files, kinds]); // eslint-disable-line react-hooks/exhaustive-deps
  const recent = openedLast(files, RECENT + 1).filter((f) => !isHere(f.href!));
  // What can be done now comes first, so that the menu does not open on dimmed lines.
  const first = recent[0] && `file-${keyOf(recent[0])}`;
  useEffect(() => {
    // The files opened last came above the line that was the first until then.
    if (known && !text && first && !moved.current) setLine(first);
  }, [known, text, first]);
  const groups = [
    ...new Set([...commands.filter((c) => c.enabled), ...commands].map((c) => c.group)),
  ];
  const inGroup = (group: string) => {
    const all = commands.filter((c) => c.group === group);
    return [...all.filter((c) => c.enabled), ...all.filter((c) => !c.enabled)];
  };
  // The best match comes first, whichever group it is in, and one that can run before one that cannot. What has
  // the words in its name comes before the files that have, and what is found by another word after those.
  const found = typed.trim()
    ? [...commands, ...more]
        .map((c) => ({ c, fit: matching(c.title, typed, c.keywords) }))
        .filter(({ fit }) => fit > 0)
        .sort((a, b) => Number(b.c.enabled) - Number(a.c.enabled) || b.fit - a.fit)
        .map(({ c }) => c)
    : null;
  const named = found?.filter((c) => c.enabled && inName(c.title, typed));
  const others = found?.filter((c) => !named!.includes(c));
  // Once it is known that no file is called that either.
  const looking = !!finder && (!known || stale || busy);
  const nothing = found?.length === 0 && !byTitle.length && !looking && !inside?.files.length;
  /** What is in files was not looked for, which is not the same as nothing there. */
  const unread = !!finder && !!text && !looking && (away || failed);
  const instead = nothing ? otherwise?.(text) : null;
  const choose = (c: Command) => {
    c.chosen?.();
    chosen.current = c;
    onOpenChange(false);
  };
  // Enter came before there was anything to choose: it chooses the first that comes for the same words.
  const [pressed, setPressed] = useState<string | null>(null);
  const now = !!found?.some((c) => c.enabled) || byTitle.some(canOpen);
  useEffect(() => {
    if (pressed === null) return;
    if (!open || pressed !== text) return setPressed(null);
    if (!known) return;
    const file = byTitle.find(canOpen);
    const place = stale ? undefined : inside?.files[0]?.places[0];
    if (!file && !place && busy) return;
    setPressed(null);
    const href = file?.href ?? place?.href;
    if (href) choose(offer('pressed', '', go(href)));
    else if (instead?.enabled) choose(instead);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `go` and `choose` are new functions each time
  }, [pressed, open, text, known, byTitle, inside, stale, busy]);
  /** Two files with one title are told apart by their paths. */
  const isAlone = ({ title }: { title: string }) =>
    files.filter((f) => f.title === title).length < 2;
  const item = (c: Command) => <Item key={c.id} command={c} about={c.about} onChoose={choose} />;
  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dc-dialog-overlay" />
        <Dialog.Content
          className="dc-command"
          aria-describedby={undefined}
          onCloseAutoFocus={(e) => {
            e.preventDefault();
            if (!leaveGoneOn(e)) giveBack(from.current);
            run();
          }}
        >
          <Dialog.Title className="dc-sr-only">Command menu</Dialog.Title>
          <Cmdk
            label="Commands"
            loop
            shouldFilter={false}
            value={line}
            onValueChange={setLine}
            onKeyDown={(e) => {
              if (e.key.startsWith('Arrow')) moved.current = true;
            }}
            onPointerMove={() => (moved.current = true)}
          >
            <div className="dc-command-search">
              <Search size={16} aria-hidden="true" />
              <Cmdk.Input
                placeholder={finder ? 'Search commands and files' : 'Search commands'}
                className="dc-command-input"
                value={typed}
                onValueChange={setTyped}
                onKeyDown={(e) => {
                  const nothing = !now && (!known || stale || (busy && !inside?.files.length));
                  if (e.key !== 'Enter' || e.nativeEvent.isComposing || !finder) return;
                  if (text && nothing) setPressed(text);
                }}
              />
            </div>
            <Cmdk.List className="dc-command-list">
              {instead ? (
                <p className="dc-command-empty">No commands match.</p>
              ) : (
                <Cmdk.Empty className="dc-command-empty">
                  {!finder || unread
                    ? 'No commands match.'
                    : looking
                      ? 'Searching…'
                      : 'Nothing matches.'}
                </Cmdk.Empty>
              )}
              {instead && item(instead)}
              {unread && (
                <p className="dc-command-empty" role="status">
                  Files cannot be searched while the canvas does not answer.
                </p>
              )}
              {!found && recent.length > 0 && (
                <Cmdk.Group heading="Files opened last" className="dc-command-group">
                  {recent.slice(0, RECENT).map(fileItem)}
                </Cmdk.Group>
              )}
              {named
                ? named.map(item)
                : groups.map((group) => (
                    <Cmdk.Group key={group} heading={group} className="dc-command-group">
                      {inGroup(group).map(item)}
                    </Cmdk.Group>
                  ))}
              {byTitle.length > 0 && (
                <Cmdk.Group heading="Files" className="dc-command-group">
                  {byTitle.map(fileItem)}
                </Cmdk.Group>
              )}
              {others &&
                others.length > 0 &&
                (byTitle.length > 0 ? (
                  <Cmdk.Group heading="Commands" className="dc-command-group">
                    {others.map(item)}
                  </Cmdk.Group>
                ) : (
                  others.map(item)
                ))}
              {inside && inside.files.length > 0 && (
                // What was found for the letters before stays in sight, and Enter does not go there. Its
                // lines are new ones after that, as the menu picks its first line when one comes.
                <Cmdk.Group
                  key={String(stale)}
                  heading="Inside files"
                  className="dc-command-group"
                  data-stale={stale || undefined}
                >
                  {inside.files.slice(0, INSIDE).map((file) => {
                    const place = file.places[0]!;
                    const at = [file.title, place.words].filter(Boolean).join(', ');
                    return (
                      <Item
                        key={keyOf(file)}
                        command={offer(`inside-${keyOf(file)}`, at, go(place.href), {
                          icon: kindOf(file.kind)?.icon,
                          enabled: !stale,
                        })}
                        about={
                          <>
                            {!isAlone(file) && `${file.path}: `}
                            <Marked parts={place.parts} />
                          </>
                        }
                        onChoose={choose}
                      />
                    );
                  })}
                </Cmdk.Group>
              )}
            </Cmdk.List>
          </Cmdk>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function Item({
  command: c,
  about,
  onChoose,
}: {
  command: Command;
  /** More about it, under its name. */
  about?: ReactNode;
  onChoose: (command: Command) => void;
}) {
  return (
    <Cmdk.Item
      value={c.id}
      disabled={!c.enabled}
      className="dc-command-item"
      onSelect={() => onChoose(c)}
    >
      <span className="dc-menu-icon">
        {c.checked ? <Check size={16} aria-hidden="true" /> : c.checked === undefined && c.icon}
      </span>
      <span className="dc-menu-label">
        {c.title}
        {c.checked !== undefined && (
          <span className="dc-sr-only">{c.checked ? ', on' : ', off'}</span>
        )}
        {about && <span className="dc-command-about">{about}</span>}
      </span>
      {c.keys && <Kbd keys={c.keys} />}
    </Cmdk.Item>
  );
}
