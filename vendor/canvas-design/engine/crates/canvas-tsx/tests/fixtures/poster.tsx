import * as React from "react";
import { Icon } from "@kit";

const layers = [1, 2, 3];

export default () => (
	<div
		className="poster"
		style={{
			position: "relative",
			width: 1080, // the social tile size
			height: 1080,
			["--accent" as string]: "tomato",
		} as React.CSSProperties}
	>
		<svg viewBox="0 0 100 100" xmlns:xlink="http://www.w3.org/1999/xlink">
			<use xlink:href="#mark" />
			<path d="M0 0 L10 10" stroke="currentColor" />
		</svg>
		<h1 style={{ position: "absolute", left: 80, top: -12.5 }}>Fish &amp; chips — “Friday”</h1>
		<pre>{`
	kept
		as is
`}</pre>
		<Icon name="star" label={"5 \u2605"} />
		{layers.map((n) => <i key={n} style={{ left: n * 10 }} />)}
		<React.Fragment>
			<em>One</em>
			<em>Two</em>
		</React.Fragment>
	</div>
);
