// A stand-in for the DOM, for a page started without an element:
// `start(source, null)` of ayu.js, as a test under Node does (SPEC §10.4).
//
// A page whose updates are compiled changes its elements directly, so it
// needs elements to change. ayu.js loads this file only when it is started
// without one; a browser drawing the page never fetches it. It has what
// ayu.js asks of elements, and turns them back into the description a page
// drawn by `view` has (`app.tree`), with its events numbered in the order
// they come, as `view` numbers them.

class Node {
  constructor(tag, text, namespaceURI) {
    this.tag = tag;
    this.data = text;
    this.namespaceURI = namespaceURI;
    this.childNodes = [];
    this.parentNode = null;
    this.attrs = new Map();
  }
  get tagName() {
    return this.tag?.toUpperCase();
  }
  get localName() {
    return this.tag;
  }
  get firstChild() {
    return this.childNodes[0] ?? null;
  }
  get nextSibling() {
    const siblings = this.parentNode?.childNodes;
    return siblings ? (siblings[siblings.indexOf(this) + 1] ?? null) : null;
  }
  appendChild(c) {
    return this.insertBefore(c, null);
  }
  insertBefore(c, ref) {
    if (c.parentNode) c.parentNode.removeChild(c);
    const i = ref ? this.childNodes.indexOf(ref) : this.childNodes.length;
    this.childNodes.splice(i, 0, c);
    c.parentNode = this;
    return c;
  }
  removeChild(c) {
    this.childNodes.splice(this.childNodes.indexOf(c), 1);
    c.parentNode = null;
    return c;
  }
  replaceChild(c, old) {
    this.insertBefore(c, old);
    return this.removeChild(old);
  }
  replaceWith(c) {
    this.parentNode.replaceChild(c, this);
  }
  after(c) {
    this.parentNode.insertBefore(c, this.nextSibling);
  }
  set textContent(t) {
    for (const c of [...this.childNodes]) this.removeChild(c);
    if (t) this.appendChild(new Node(undefined, t));
  }
  cloneNode(deep) {
    const c = new Node(this.tag, this.data, this.namespaceURI);
    c.attrs = new Map(this.attrs);
    if (deep) for (const k of this.childNodes) c.appendChild(k.cloneNode(true));
    return c;
  }
  setAttribute(name, value) {
    this.attrs.set(name, String(value));
  }
  removeAttribute(name) {
    this.attrs.delete(name);
  }
  getAttribute(name) {
    return this.attrs.get(name) ?? null;
  }
  // Events are sent by `app.dispatch`, not fired on elements.
  addEventListener() {}
  removeEventListener() {}
}

/** What ayu.js makes elements with. */
export const document = {
  createElement: (tag) => new Node(tag),
  createElementNS: (ns, tag) => new Node(tag, undefined, ns),
  createTextNode: (text) => new Node(undefined, text),
};

/** An element to draw a page into. */
export function mount() {
  return new Node("div");
}

/**
 * The page drawn into `mount`, as `view` describes it, and its events in
 * order: the n-th is what `app.dispatch(n, value)` sends. `shapeEvents`
 * (ayu.js) finds the events of an element made from a list's shape.
 */
export function describe(mount, shapeEvents) {
  const events = [];
  const of = (n) => {
    if (n.tag === undefined) return { text: n.data };
    const attrs = Object.fromEntries(n.attrs);
    // What the user edits is a property, as a browser keeps it.
    if (n.value !== undefined) attrs.value = n.value;
    if (n.checked !== undefined) attrs.checked = String(n.checked);
    const on = {};
    const kinds = n.__ayuOn ?? (n.__ayuAt === undefined ? shapeEvents(n)?.events : undefined);
    for (const kind of Object.keys(kinds ?? {})) {
      on[kind] = events.length;
      events.push([n, kind]);
    }
    return { tag: n.tag, attrs, events: on, children: n.childNodes.map(of) };
  };
  return { tree: mount.childNodes.map(of), events };
}
