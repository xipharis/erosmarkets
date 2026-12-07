// The price chart's series: INDEX and perp samples and trades, each with the slot it was read at.
export type Point = { t: number; v: number; block: bigint; valid?: boolean };
export type Trade = { t: number; tick: number; size: bigint; block: bigint; tx: string };
export type LiveSeries = { index: Point[]; perp: Point[]; trades: Trade[]; since?: bigint; cursor?: bigint; cursorHash?: string; error?: string };
