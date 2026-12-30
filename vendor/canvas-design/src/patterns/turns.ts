/**
 * Lets only a few things run at once, in the order they were asked for. `take(start)` calls `start` once
 * there is room, and gives what ends the turn, or the wait for it.
 */
export function turns(room: number) {
  let running = 0;
  const waiting: (() => void)[] = [];
  const next = () => {
    while (running < room && waiting.length > 0) waiting.shift()!();
  };
  return (start: () => void): (() => void) => {
    let state: 'waiting' | 'running' | 'over' = 'waiting';
    const go = () => {
      running += 1;
      state = 'running';
      start();
    };
    waiting.push(go);
    next();
    return () => {
      if (state === 'waiting') waiting.splice(waiting.indexOf(go), 1);
      else if (state === 'running') running -= 1;
      state = 'over';
      next();
    };
  };
}
