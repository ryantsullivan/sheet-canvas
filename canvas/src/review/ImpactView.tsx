import type { Impact, Moved, Named } from './source';
import { many, quiet } from './words';

/** The watched outputs before and after, and what would break. */
export function ImpactView({ impact, now }: { impact: Impact | null; now: boolean }) {
  if (!impact) return <p className="sc-impact-quiet">Working out what this changes</p>;
  if (impact.problem)
    return <p className="sc-impact-bad">The effect could not be calculated: {impact.problem}</p>;
  if (!impact.takes) return <Staying why={impact.stay} />;
  const { of, watched, outputs, results } = impact;
  const moved = of ? watched : outputs.length ? outputs : results.first;
  const more = moved === results.first ? results.count - moved.length : 0;
  return (
    <div className="sc-impact" aria-busy={!now} data-old={now ? undefined : ''}>
      {moved.length ? (
        <Outputs moved={moved} />
      ) : (
        <p className="sc-impact-quiet">{quiet(impact)}</p>
      )}
      {more > 0 && (
        <p className="sc-impact-quiet">
          {many(more, 'more result changes', 'more results change')}
        </p>
      )}
      <Broken cells={impact.checks} one="check would fail" more="checks would fail" />
      <Broken
        cells={impact.errors}
        one="cell would show an error"
        more="cells would show an error"
      />
      <Staying why={impact.stay} />
    </div>
  );
}

/** The changes that cannot be taken yet, such as those that use what another suggestion adds. */
function Staying({ why }: { why: string[] }) {
  if (!why.length) return null;
  return (
    <p className="sc-impact-bad">
      {many(why.length, 'change')} cannot be accepted yet: {[...new Set(why)].join('. ')}
    </p>
  );
}

function Outputs({ moved }: { moved: Moved[] }) {
  return (
    <table className="sc-impact-outputs">
      <caption className="dc-sr-only">What it does to the outputs</caption>
      <thead className="dc-sr-only">
        <tr>
          <th scope="col">Output</th>
          <th scope="col">Now</th>
          <th scope="col">After</th>
        </tr>
      </thead>
      <tbody>
        {moved.map((m) => (
          <tr key={m.name}>
            <th scope="row">{m.name}</th>
            <td>{m.before || 'Empty'}</td>
            <td>{m.after || 'Empty'}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Broken({ cells, one, more }: { cells: Named; one: string; more: string }) {
  if (!cells.count) return null;
  const rest = cells.count - cells.first.length;
  return (
    <p className="sc-impact-bad">
      {many(cells.count, one, more)}: {cells.first.join(', ')}
      {rest > 0 && ` and ${rest.toLocaleString()} more`}
    </p>
  );
}
