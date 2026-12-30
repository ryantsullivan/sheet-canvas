export default function Ask() {
  return (
    <g fontFamily="Inter">
      <defs>
        <linearGradient id="deep" x2="1" y2="1">
          <stop stopColor="#0b5d4b" />
          <stop offset="1" stopColor="#06382d" />
        </linearGradient>
      </defs>
      <rect width={1920} height={1080} fill="url(#deep)" />
      <g data-dc-id="card">
        <rect x={360} y={330} width={1200} height={420} rx={32} fill="#fff" fillOpacity={0.1} />
        <text x={960} y={510} fontSize={84} fontWeight={700} textAnchor="middle" fill="#fff">
          Order laptops at the offer
        </text>
        <text x={960} y={620} fontSize={44} textAnchor="middle" fill="#cfe5de">
          It takes one form, and saves five days.
        </text>
      </g>
    </g>
  );
}
