import { useEffect, useState } from 'react';

/** How long a person waits before it helps to say that more is to come. */
const LONG = 3_000;

/** Whether something has been going on for a while. */
export function useSlow(going: boolean): boolean {
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    if (!going) return setSlow(false);
    const timer = setTimeout(() => setSlow(true), LONG);
    return () => clearTimeout(timer);
  }, [going]);
  return slow;
}
