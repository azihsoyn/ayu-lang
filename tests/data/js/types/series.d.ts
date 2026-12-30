import type { Kind } from "./plot.js";
export interface Point { x: number; y: number }
export type SeriesOf<K extends Kind> = K extends "pie"
  ? { label: string; share: number }
  : { label: string; data: ReadonlyArray<number | Point> };
