import { random, useTime } from '@motion';

const next = random('weeks');
const points = Array.from({ length: 26 }, (_, i) => [
  200 + i * 60,
  820 - i * 17 - Math.round(next() * 90),
]);

function Clock() {
  const time = useTime();
  return (
    <text x={1720} y={960} fontSize={32} textAnchor="end" fill="#5c5953">
      Week {Math.min(26, 1 + Math.floor(time * 5))}
    </text>
  );
}

export default function Line() {
  return (
    <g fontFamily="Inter" fill="#1c1b19">
      <rect width={1920} height={1080} fill="#f7f5f0" />
      <text x={200} y={200} fontSize={64} fontWeight={600}>
        More people finish their first task in week one
      </text>
      {[0, 25, 50, 75, 100].map((part, i) => (
        <g key={part} transform={`translate(0 ${860 - i * 140})`}>
          <path d="M200 0H1720" stroke="#ddd8cc" strokeWidth={2} />
          <text x={170} y={12} fontSize={30} textAnchor="end" fill="#5c5953">
            {part}%
          </text>
        </g>
      ))}
      <polyline
        data-dc-id="line"
        points={points.map((point) => point.join(',')).join(' ')}
        fill="none"
        stroke="#0b5d4b"
        strokeWidth={8}
        strokeLinejoin="round"
      />
      {points.map(([x, y]) => (
        <circle key={x} data-dc-id="point" cx={x} cy={y} r={9} fill="#0b5d4b" />
      ))}
      <Clock />
    </g>
  );
}
