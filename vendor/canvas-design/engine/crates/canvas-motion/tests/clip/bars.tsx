import { useValue } from '@motion';

const rows = [
  ['Laptop', 6, 1],
  ['Access', 15, 4],
  ['Training', 9, 7],
  ['First task', 21, 12],
  ['Team meeting', 5, 3],
  ['Mentor', 11, 2],
] as const;

function Days() {
  const days = useValue('days', '--days', 0);
  return (
    <text data-dc-id="days" x={1760} y={250} fontSize={120} fontWeight={700} textAnchor="end">
      {Math.round(days)} days
    </text>
  );
}

export default function Bars() {
  return (
    <g fontFamily="Inter" fill="#1c1b19">
      <rect width={1920} height={1080} fill="#f7f5f0" data-fixed />
      <text x={160} y={200} fontSize={64} fontWeight={600}>
        Days until each thing is ready
      </text>
      {rows.map(([name, before, after], i) => (
        <g key={name} transform={`translate(520 ${330 + i * 110})`}>
          <text x={-40} y={52} fontSize={36} textAnchor="end">
            {name}
          </text>
          <rect data-dc-id="before" width={before * 50} height={34} rx={4} fill="#c9c4b8" />
          <rect data-dc-id="after" y={38} width={after * 50} height={34} rx={4} fill="#0b5d4b" />
        </g>
      ))}
      <Days />
    </g>
  );
}
