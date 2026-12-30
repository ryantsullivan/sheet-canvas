const steps = ['Offer', 'Order', 'Set up', 'Day one', 'Week two'];

export default function Flow() {
  return (
    <g fontFamily="Inter" fill="#1c1b19">
      <defs>
        <marker
          id="arrow"
          viewBox="0 0 10 10"
          refX={8}
          refY={5}
          markerWidth={5}
          markerHeight={5}
          orient="auto"
        >
          <path d="M0 0L10 5L0 10z" fill="#5c5953" />
        </marker>
      </defs>
      <rect width={1920} height={1080} fill="#f7f5f0" />
      {steps.map((step, i) => (
        <g key={step} data-dc-id="step" transform={`translate(${120 + i * 350} 460)`}>
          <rect width={260} height={140} rx={16} fill="#fff" stroke="#1c1b19" strokeWidth={3} />
          <text x={130} y={84} fontSize={40} fontWeight={600} textAnchor="middle">
            {step}
          </text>
        </g>
      ))}
      <g fill="none" stroke="#5c5953" strokeWidth={5}>
        {steps.slice(1).map((step, i) => (
          <path
            key={step}
            data-dc-id="link"
            d={`M${384 + i * 350} 530h78`}
            markerEnd="url(#arrow)"
          />
        ))}
        <path
          data-dc-id="loop"
          d="M1650 610C1650 860 600 860 600 616"
          strokeDasharray="none"
          stroke="#b4531f"
          strokeLinecap="round"
        />
      </g>
      <circle data-dc-id="dot" cx={1650} cy={740} r={22} fill="#b4531f" />
    </g>
  );
}
