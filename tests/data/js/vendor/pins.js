import { said } from "./said.js";
export { said as log };
export class Board {
  constructor(el, options) {
    said.push(`new ${el.tagName} ${JSON.stringify(options)}`);
    this.options = options;
    Board.last = this;
  }
  moveTo(at) { said.push(`moveTo ${JSON.stringify(at)}`); return this; }
  remove() { said.push("remove"); }
  press(index) { this.options.onPress({ index, half: 0.5, isOn: true, name: "p", none: null }, 7); }
}
// What kind of value each of `xs` is, and what is in it.
export const kinds = (xs) => {
  said.push(xs.map((x) => `${Object.prototype.toString.call(x).slice(8, -1)} ${Array.from(x, (n) => (Object.is(n, -0) ? "-0" : n)).join(" ")}`).join(" | "));
};
// A pin, and how many of those made are still somewhere.
const made = [];
export class Pin {
  constructor(name) {
    if (name === "bad") throw new Error("a bad pin");
    this.name = name;
    made.push(new WeakRef(this));
  }
  on(f) { Pin.last = f; return this; }
  remove() { said.push(`remove ${this.name}`); }
}
export const left = () => made.filter((r) => r.deref()).length;
