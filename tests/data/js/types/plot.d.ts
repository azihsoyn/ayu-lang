// The definitions of a library that is not real, in the ways real ones are written.
import { SeriesOf, Point } from "./series.js";
import type { Missing } from "a-package-that-is-not-there";

/* What each kind of plot has. */
export interface Kinds {
  bar: { look: { stacked?: boolean } };
  line: { look: { tension?: number } };
  pie: { look: { hole?: number | `${number}%` } };
}
export type Kind = keyof Kinds;

type Deep<T> = T extends Function ? T : { [K in keyof T]?: Deep<T[K]> };

export interface Common {
  animate?: boolean;
  colors: string[];
  onPress(event: PressEvent, plot: Plot): void;
}

export interface Options<K extends Kind = Kind> {
  kind: K;
  series: SeriesOf<K>[];
  look?: Deep<Common & Kinds[K]["look"]>;
  extra?: Missing;
}

export interface PressEvent {
  readonly point: Point;
}

declare abstract class Drawn {
  remove(): void;
  protected secret(): void;
}

export declare class Plot<K extends Kind = Kind> extends Drawn {
  static readonly version: string;
  constructor(at: HTMLCanvasElement | string, options: Options<K>);
  options: Options<K>;
  resize(width: number, height: number): void;
  draw(when: "now" | "later"): this;
  draw(when?: number): this;
  update(): void;
}

export declare class Mark extends Drawn {
  constructor(x: number);
  move(x: number): this;
  plot(): Plot;
}
