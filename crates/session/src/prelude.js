// The parts of the web platform that scripts see. Runs once per page, before
// any script of the page; `N` holds the functions of the browser and stays
// private to this file. Nodes are numbers there: `node[I]`.
(function (N, global) {
'use strict';
const I = Symbol('id');
const L = Symbol('listeners');
const def = (o, name, value) =>
  Object.defineProperty(o, name, { value, writable: true, enumerable: false, configurable: true });
const getters = (proto, table) => {
  for (const [name, get] of Object.entries(table)) {
    Object.defineProperty(proto, name, { get, configurable: true, enumerable: true });
  }
};
const expose = (table) => { for (const k of Object.keys(table)) def(global, k, table[k]); };
const str = (v) => (v === null || v === undefined ? '' : String(v));
const noop = () => {};

class DOMException extends Error {
  constructor(message = '', name = 'Error') { super(message); def(this, 'name', name); }
  get code() {
    return { IndexSizeError: 1, HierarchyRequestError: 3, NotFoundError: 8, NotSupportedError: 9,
      InvalidStateError: 11, SyntaxError: 12, SecurityError: 18, NetworkError: 19, AbortError: 20,
      QuotaExceededError: 22, TimeoutError: 23 }[this.name] || 0;
  }
}
const fail = (name, message) => { throw new DOMException(message || name, name); };

// ---- Errors and console

const show = (v, depth = 0) => {
  if (typeof v === 'string') return v;
  if (v instanceof Error) return `${v.name}: ${v.message}\n${String(v.stack || '').split('\n').slice(0, 8).join('\n')}`.trimEnd();
  if (typeof v === 'function') return `ƒ ${v.name}`;
  if (v === null || typeof v !== 'object') return typeof v === 'symbol' ? v.toString() : String(v);
  if (v instanceof Node) return `<${v.nodeName}>`;
  if (depth > 1) return Array.isArray(v) ? '[…]' : '{…}';
  try {
    if (Array.isArray(v)) return `[${v.slice(0, 50).map((x) => show(x, depth + 1)).join(', ')}]`;
    return `{${Object.keys(v).slice(0, 30).map((k) => `${k}: ${show(v[k], depth + 1)}`).join(', ')}}`;
  } catch { return '{…}'; }
};
const console = {};
for (const level of ['log', 'info', 'warn', 'error', 'debug', 'trace', 'dir', 'table', 'group', 'groupCollapsed']) {
  console[level] = (...a) => N.log(level, a.map((x) => show(x)).join(' '));
}
for (const k of ['groupEnd', 'time', 'timeEnd', 'timeLog', 'clear', 'count', 'countReset', 'dirxml', 'profile', 'profileEnd', 'timeStamp']) console[k] = noop;
console.assert = (ok, ...a) => { if (!ok) console.error('Assertion failed:', ...a); };

let reporting = false;
const report = (error) => {
  N.log('error', 'Uncaught ' + show(error));
  if (reporting) return;
  reporting = true;
  try {
    const e = new ErrorEvent('error', { cancelable: true, message: error && error.message ? 'Uncaught ' + error : String(error), error, filename: location.href, lineno: 0, colno: 0 });
    dispatch(global, e);
  } catch {}
  reporting = false;
};
const guarded = (f, self, args) => { try { return f.apply(self, args); } catch (e) { report(e); } };

// ---- Events

class Event {
  constructor(type, init) {
    if (arguments.length === 0) throw new TypeError('Event: 1 argument required');
    this.type = String(type);
    init = init || {};
    this.bubbles = !!init.bubbles;
    this.cancelable = !!init.cancelable;
    this.composed = !!init.composed;
    this.target = null;
    this.currentTarget = null;
    this.eventPhase = 0;
    this.defaultPrevented = false;
    this.timeStamp = N.now();
    this.isTrusted = false;
    def(this, '_rlb_path', null); def(this, '_rlb_stop', 0); def(this, '_rlb_passive', false);
  }
  preventDefault() { if (this.cancelable && !this._rlb_passive) this.defaultPrevented = true; }
  stopPropagation() { this._rlb_stop = Math.max(this._rlb_stop, 1); }
  stopImmediatePropagation() { this._rlb_stop = 2; }
  composedPath() { return this._rlb_path ? this._rlb_path.slice() : []; }
  initEvent(type, bubbles, cancelable) { this.type = String(type); this.bubbles = !!bubbles; this.cancelable = !!cancelable; }
  get srcElement() { return this.target; }
  get returnValue() { return !this.defaultPrevented; }
  set returnValue(v) { if (!v) this.preventDefault(); }
  get cancelBubble() { return this._rlb_stop > 0; }
  set cancelBubble(v) { if (v) this.stopPropagation(); }
}
Object.assign(Event, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });
Object.assign(Event.prototype, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });
const eventClass = (name, base, defaults) => {
  const c = { [name]: class extends base {
    constructor(type, init) {
      super(type, init);
      for (const k of Object.keys(defaults)) this[k] = init && init[k] !== undefined ? init[k] : defaults[k];
    }
  } }[name];
  def(global, name, c);
  return c;
};
expose({ Event, DOMException });
const CustomEvent = eventClass('CustomEvent', Event, { detail: null });
CustomEvent.prototype.initCustomEvent = function (t, b, c, d) { this.initEvent(t, b, c); this.detail = d; };
const UIEvent = eventClass('UIEvent', Event, { view: null, detail: 0 });
const keys = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
const MouseEvent = eventClass('MouseEvent', UIEvent, { ...keys, clientX: 0, clientY: 0, screenX: 0, screenY: 0, button: 0, buttons: 0, relatedTarget: null, movementX: 0, movementY: 0 });
getters(MouseEvent.prototype, {
  x() { return this.clientX; }, y() { return this.clientY; },
  pageX() { return this.clientX + global.scrollX; }, pageY() { return this.clientY + global.scrollY; },
  offsetX() { return this.target instanceof Element ? this.clientX - this.target.getBoundingClientRect().left : this.clientX; },
  offsetY() { return this.target instanceof Element ? this.clientY - this.target.getBoundingClientRect().top : this.clientY; },
  which() { return this.button + 1; },
});
const modifier = function (k) { return !!this[{ Control: 'ctrlKey', Shift: 'shiftKey', Alt: 'altKey', Meta: 'metaKey' }[k]]; };
MouseEvent.prototype.getModifierState = modifier;
const PointerEvent = eventClass('PointerEvent', MouseEvent, { pointerId: 1, width: 1, height: 1, pressure: 0, tiltX: 0, tiltY: 0, pointerType: 'mouse', isPrimary: true });
eventClass('DragEvent', MouseEvent, { dataTransfer: null });
eventClass('WheelEvent', MouseEvent, { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 });
const KeyboardEvent = eventClass('KeyboardEvent', UIEvent, { ...keys, key: '', code: '', location: 0, repeat: false, isComposing: false, keyCode: 0, charCode: 0 });
getters(KeyboardEvent.prototype, { which() { return this.keyCode || this.charCode; } });
KeyboardEvent.prototype.getModifierState = modifier;
const InputEvent = eventClass('InputEvent', UIEvent, { data: null, inputType: '', isComposing: false });
const FocusEvent = eventClass('FocusEvent', UIEvent, { relatedTarget: null });
const ErrorEvent = eventClass('ErrorEvent', Event, { message: '', filename: '', lineno: 0, colno: 0, error: null });
const ProgressEvent = eventClass('ProgressEvent', Event, { lengthComputable: false, loaded: 0, total: 0 });
const MessageEvent = eventClass('MessageEvent', Event, { data: null, origin: '', lastEventId: '', source: null, ports: [] });
const SubmitEvent = eventClass('SubmitEvent', Event, { submitter: null });
const PopStateEvent = eventClass('PopStateEvent', Event, { state: null });
const HashChangeEvent = eventClass('HashChangeEvent', Event, { oldURL: '', newURL: '' });
eventClass('CompositionEvent', UIEvent, { data: '' });
eventClass('TouchEvent', UIEvent, { ...keys, touches: [], targetTouches: [], changedTouches: [] });
eventClass('ClipboardEvent', Event, { clipboardData: null });
eventClass('AnimationEvent', Event, { animationName: '', elapsedTime: 0, pseudoElement: '' });
eventClass('TransitionEvent', Event, { propertyName: '', elapsedTime: 0, pseudoElement: '' });
eventClass('PageTransitionEvent', Event, { persisted: false });
eventClass('StorageEvent', Event, { key: null, oldValue: null, newValue: null, url: '', storageArea: null });
eventClass('CloseEvent', Event, { wasClean: false, code: 0, reason: '' });
eventClass('BeforeUnloadEvent', Event, {});
const PromiseRejectionEvent = eventClass('PromiseRejectionEvent', Event, { promise: null, reason: undefined });
eventClass('MediaQueryListEvent', Event, { media: '', matches: false });
const EVENTS = { mouse: MouseEvent, pointer: PointerEvent, key: KeyboardEvent, input: InputEvent, focus: FocusEvent, wheel: global.WheelEvent, submit: SubmitEvent, event: Event };

class EventTarget {
  addEventListener(type, f, options) {
    if (!f) return;
    const o = typeof options === 'object' && options ? options : { capture: !!options };
    const self = this === undefined || this === null ? global : this;
    if (!self[L]) def(self, L, new Map());
    const list = self[L].get(type) || [];
    const capture = !!o.capture;
    if (list.some((l) => l.f === f && l.capture === capture)) return;
    if (o.signal) {
      if (o.signal.aborted) return;
      o.signal.addEventListener('abort', () => self.removeEventListener(type, f, options));
    }
    // A new list: one being walked is not affected.
    self[L].set(type, [...list, { f, capture, once: !!o.once, passive: !!o.passive, gone: false }]);
    N.listening(String(type));
  }
  removeEventListener(type, f, options) {
    const self = this === undefined || this === null ? global : this;
    const list = self[L] && self[L].get(type);
    if (!list) return;
    const capture = typeof options === 'object' && options ? !!options.capture : !!options;
    self[L].set(type, list.filter((l) => {
      const same = l.f === f && l.capture === capture;
      if (same) l.gone = true;
      return !same;
    }));
  }
  dispatchEvent(event) {
    if (!(event instanceof Event)) throw new TypeError('dispatchEvent: not an Event');
    event.isTrusted = false;
    return dispatch(this === undefined || this === null ? global : this, event);
  }
}
const H = Symbol('handlers');
// `onclick="..."` and `node.onclick = f`.
const handler = (target, type) => {
  const own = target[H];
  if (own && type in own) return own[type];
  if (!(target instanceof Element)) return null;
  const code = target.getAttribute('on' + type);
  if (code === null) return null;
  let f = null;
  try {
    f = new Function('event', `with(document){with(this.form||{}){with(this){${code}\n}}}`);
  } catch (e) { report(e); }
  if (!own) def(target, H, {});
  target[H][type] = f;
  return f;
};
const invoke = (event, target, phase) => {
  event.currentTarget = target;
  event.eventPhase = phase;
  const list = target[L] && target[L].get(event.type);
  const run = (f, once) => {
    let r;
    try {
      r = typeof f === 'function' ? f.call(target, event) : f.handleEvent(event);
    } catch (e) { report(e); }
    return r;
  };
  if (phase !== 1) {
    const f = handler(target, event.type);
    if (typeof f === 'function') {
      if (event.type === 'error' && target === global) {
        try { if (f.call(global, event.message, event.filename, event.lineno, event.colno, event.error) === true) event.preventDefault(); } catch {}
      } else if (run(f) === false) event.preventDefault();
    }
  }
  if (event._rlb_stop === 2) return;
  if (list) for (const l of list) {
    if (l.gone || (phase === 1 && !l.capture) || (phase === 3 && l.capture)) continue;
    if (l.once) target.removeEventListener(event.type, l.f, l.capture);
    event._rlb_passive = l.passive;
    run(l.f);
    event._rlb_passive = false;
    if (event._rlb_stop === 2) return;
  }
};
const dispatch = (target, event) => {
  const path = [target], seen = [target];
  if (target instanceof Node) {
    // Pairs: a node, and what the target is for those who listen there.
    const ids = N.path(target[I], !!event.composed);
    for (let i = 2; i < ids.length; i += 2) { path.push(wrap(ids[i])); seen.push(wrap(ids[i + 1])); }
    if (path[path.length - 1] === document && event.type !== 'load') { path.push(global); seen.push(seen[seen.length - 1]); }
  } else if (target.parentTarget) { path.push(target.parentTarget); seen.push(target); }
  event._rlb_path = path;
  event._rlb_stop = 0;
  for (let i = path.length - 1; i >= 0 && !event._rlb_stop; i--) {
    event.target = seen[i];
    if (path[i] !== seen[i]) invoke(event, path[i], 1);
  }
  for (let i = 0; i < path.length && !event._rlb_stop; i++) {
    event.target = seen[i];
    if (path[i] === seen[i]) invoke(event, path[i], 2); else if (event.bubbles) invoke(event, path[i], 3);
  }
  event.target = seen[seen.length - 1];
  event.currentTarget = null;
  event.eventPhase = 0;
  return !event.defaultPrevented;
};
const onHandlers = (proto, names) => {
  for (const type of names.split(' ')) {
    Object.defineProperty(proto, 'on' + type, {
      configurable: true, enumerable: true,
      get() { return handler(this, type); },
      set(f) {
        if (!this[H]) def(this, H, {});
        this[H][type] = typeof f === 'function' || (f && typeof f === 'object') ? f : null;
        if (f) N.listening(type);
      },
    });
  }
};
const COMMON = 'click dblclick mousedown mouseup mousemove mouseover mouseout mouseenter mouseleave contextmenu wheel ' +
  'pointerdown pointerup pointermove pointerover pointerout pointerenter pointerleave pointercancel ' +
  'keydown keyup keypress input beforeinput change submit reset invalid select focus blur focusin focusout load error abort scroll resize ' +
  'touchstart touchend touchmove touchcancel drag dragstart dragend dragover dragenter dragleave drop copy cut paste ' +
  'toggle animationstart animationend animationiteration transitionend transitionstart loadstart loadend loadeddata loadedmetadata ' +
  'progress play playing pause ended timeupdate volumechange canplay canplaythrough waiting stalled seeking seeked ratechange durationchange close cancel';

// ---- Nodes

const wrappers = new Map();
const interfaces = { __proto__: null };
const idOf = (node, what) => {
  if (!(node instanceof Node)) throw new TypeError(`${what || 'argument'} is not a Node`);
  return node[I];
};
const wrap = (id) => {
  if (id < 0) return null;
  let w = wrappers.get(id);
  if (w) return w;
  const kind = N.kind(id);
  let proto;
  if (kind === 1) {
    const tag = N.tag(id);
    const custom = registry.get(tag);
    if (custom) return upgrade(id, custom);
    proto = N.svg(id) ? (tag === 'svg' ? SVGSVGElement : SVGElement).prototype
      : (interfaces[tag] || (tag.includes('-') ? HTMLElement : HTMLUnknownElement)).prototype;
  } else if (kind === 11 && N.host(id) >= 0) proto = ShadowRoot.prototype;
  else proto = { 3: Text, 8: Comment, 9: Document, 10: DocumentType, 11: DocumentFragment }[kind].prototype;
  w = Object.create(proto);
  def(w, I, id);
  wrappers.set(id, w);
  N.pin(id);
  return w;
};
// Lists that follow the document.
const list = (proto, ids) => Object.setPrototypeOf(ids.map(wrap), proto);
const live = (proto, find) => {
  let version = -1, now = [];
  const fresh = () => {
    const v = N.version();
    if (v !== version) { now = list(proto, find()); version = v; }
    return now;
  };
  return new Proxy(now, {
    get(_, k) { return Reflect.get(fresh(), k); },
    has(_, k) { return Reflect.has(fresh(), k); },
    ownKeys() { return Reflect.ownKeys(fresh()); },
    getPrototypeOf() { return proto; },
    getOwnPropertyDescriptor(t, k) {
      const d = Reflect.getOwnPropertyDescriptor(fresh(), k);
      if (d && k !== 'length') d.configurable = true;
      if (k === 'length') return Reflect.getOwnPropertyDescriptor(t, k);
      return d;
    },
  });
};
class NodeList { item(i) { return this[i] || null; } }
class HTMLCollection {
  item(i) { return this[i] || null; }
  namedItem(n) { for (const e of this) if (e.id === n || e.getAttribute('name') === n) return e; return null; }
}
for (const c of [NodeList, HTMLCollection]) def(c.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]);
for (const m of ['forEach', 'entries', 'keys', 'values']) def(NodeList.prototype, m, Array.prototype[m]);

// Insertion runs scripts and tells custom elements and observers.
const inserted = (id, parent, before) => {
  if (observers.size) record(parent, 'childList', { addedNodes: [id], removedNodes: [], previousSibling: N.previous(id), nextSibling: N.next(id) });
  if (registry.size && N.connected(parent)) for (const c of N.customs(id)) connected(c);
  if (shadows.any) slotsChanged(parent);
  N.started(id);
};
const removed = (id, parent, previous, next) => {
  if (observers.size) record(parent, 'childList', { addedNodes: [], removedNodes: [id], previousSibling: previous, nextSibling: next });
  if (registry.size) for (const c of N.customs(id)) disconnected(c);
  if (shadows.any) slotsChanged(parent);
};
// `slotchange`, when what a slot shows is not what it showed.
const shadows = { any: false, hosts: new Set() };
const slotsChanged = (parent) => {
  let host = N.shadow(parent) >= 0 ? parent : -1;
  if (host < 0) { let root = parent; for (let p; (p = N.parent(root)) >= 0;) root = p; host = N.host(root); }
  if (host < 0) return;
  if (!shadows.hosts.size) queueMicrotask(() => {
    const all = [...shadows.hosts];
    shadows.hosts.clear();
    for (const h of all) for (const s of N.byTag(N.shadow(h), 'slot')) {
      const now = N.assigned(s).join(), slot = wrap(s);
      if (now !== (slot._rlb_was || '')) { def(slot, '_rlb_was', now); dispatch(slot, new Event('slotchange', { bubbles: true })); }
    }
  });
  shadows.hosts.add(host);
};
const insert = (parent, node, before) => {
  const p = parent[I], n = idOf(node), b = before ? before[I] : -1;
  const all = N.kind(n) === 11 ? N.children(n) : [n];
  const from = N.parent(n);
  const [previous, next] = from >= 0 && observers.size ? [N.previous(n), N.next(n)] : [-1, -1];
  if (before && N.parent(b) !== p) fail('NotFoundError', 'The node before which the new node is to be inserted is not a child of this node.');
  if (!N.insert(p, n, b)) fail('HierarchyRequestError', 'The new child element contains the parent.');
  if (from >= 0) removed(n, from, previous, next);
  for (const id of all) inserted(id, p);
  return node;
};
const toNode = (items) => {
  if (items.length === 1) return items[0] instanceof Node ? items[0] : document.createTextNode(items[0]);
  const f = document.createDocumentFragment();
  for (const i of items) f.appendChild(i instanceof Node ? i : document.createTextNode(i));
  return f;
};

class Node extends EventTarget {
  get nodeType() { return N.kind(this[I]); }
  get parentNode() { return wrap(N.parent(this[I])); }
  get parentElement() { const p = N.parent(this[I]); return p >= 0 && N.kind(p) === 1 ? wrap(p) : null; }
  get firstChild() { return wrap(N.first(this[I])); }
  get lastChild() { return wrap(N.last(this[I])); }
  get nextSibling() { return wrap(N.next(this[I])); }
  get previousSibling() { return wrap(N.previous(this[I])); }
  get childNodes() { return this._rlb_nodes || (def(this, '_rlb_nodes', live(NodeList.prototype, () => N.children(this[I]))), this._rlb_nodes); }
  get ownerDocument() { return this === document ? null : document; }
  get isConnected() { return N.connected(this[I]); }
  get baseURI() { return document.baseURI; }
  get nodeValue() { return null; }
  set nodeValue(_) {}
  get textContent() { return N.text(this[I]); }
  set textContent(v) {
    const gone = observers.size || registry.size ? N.children(this[I]) : [];
    N.setText(this[I], str(v));
    for (const id of gone) removed(id, this[I], -1, -1);
    if (observers.size) { const c = N.first(this[I]); if (c >= 0) inserted(c, this[I]); }
  }
  hasChildNodes() { return N.first(this[I]) >= 0; }
  appendChild(n) { return insert(this, n, null); }
  insertBefore(n, before) { return insert(this, n, before || null); }
  removeChild(n) {
    const id = idOf(n), p = this[I];
    if (N.parent(id) !== p) fail('NotFoundError', 'The node to be removed is not a child of this node.');
    const [a, b] = observers.size ? [N.previous(id), N.next(id)] : [-1, -1];
    N.detach(id);
    removed(id, p, a, b);
    return n;
  }
  replaceChild(n, old) {
    if (n === old) return old;
    const next = old.nextSibling === n ? n.nextSibling : old.nextSibling;
    this.removeChild(old);
    insert(this, n, next);
    return old;
  }
  cloneNode(deep) { const id = N.clone(this[I], !!deep); return wrap(id); }
  contains(n) { return !!n && N.inside(idOf(n), this[I]); }
  getRootNode(o) {
    let n = this[I];
    for (;;) {
      for (let p; (p = N.parent(n)) >= 0;) n = p;
      const h = o && o.composed ? N.host(n) : -1;
      if (h < 0) return wrap(n);
      n = h;
    }
  }
  isSameNode(n) { return this === n; }
  isEqualNode(n) { return !!n && (this === n || (this.nodeType === n.nodeType && (this.outerHTML || this.nodeValue) === (n.outerHTML || n.nodeValue))); }
  compareDocumentPosition(n) { return N.compare(this[I], idOf(n)); }
  normalize() {
    let last = null;
    for (const c of N.children(this[I]).map(wrap)) {
      if (c.nodeType !== 3) { last = null; c.normalize(); } else if (last) { last.data += c.data; c.remove(); } else if (c.data === '') c.remove(); else last = c;
    }
  }
  lookupNamespaceURI() { return null; }
  get [Symbol.toStringTag]() { return this.constructor.name; }
}
const KINDS = { ELEMENT_NODE: 1, ATTRIBUTE_NODE: 2, TEXT_NODE: 3, CDATA_SECTION_NODE: 4, PROCESSING_INSTRUCTION_NODE: 7, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11,
  DOCUMENT_POSITION_DISCONNECTED: 1, DOCUMENT_POSITION_PRECEDING: 2, DOCUMENT_POSITION_FOLLOWING: 4, DOCUMENT_POSITION_CONTAINS: 8, DOCUMENT_POSITION_CONTAINED_BY: 16 };
Object.assign(Node, KINDS);
Object.assign(Node.prototype, KINDS);

const childNode = {
  remove() { const p = this.parentNode; if (p) p.removeChild(this); },
  before(...n) { const p = this.parentNode; if (p) insert(p, toNode(n), this); },
  after(...n) { const p = this.parentNode; if (p) { const next = this.nextSibling; insert(p, toNode(n), next && n.includes(next) ? next.nextSibling : next); } },
  replaceWith(...n) { const p = this.parentNode; if (p) { const next = this.nextSibling; p.removeChild(this); insert(p, toNode(n), next); } },
};
const mix = (proto, table) => { for (const k of Object.keys(table)) Object.defineProperty(proto, k, { ...Object.getOwnPropertyDescriptor(table, k), enumerable: true, configurable: true }); };
const select = (id, s, all) => N.query(id, String(s), all);
const elements = (id) => N.children(id).filter((c) => N.kind(c) === 1);
const parentNode = {
  append(...n) { insert(this, toNode(n), null); },
  prepend(...n) { insert(this, toNode(n), this.firstChild); },
  replaceChildren(...n) { while (this.firstChild) this.removeChild(this.firstChild); if (n.length) insert(this, toNode(n), null); },
  querySelector(s) { return wrap(select(this[I], s, false)); },
  querySelectorAll(s) { return list(NodeList.prototype, select(this[I], s, true)); },
  get children() { return this._rlb_children || (def(this, '_rlb_children', live(HTMLCollection.prototype, () => elements(this[I]))), this._rlb_children); },
  get firstElementChild() { let c = N.first(this[I]); while (c >= 0 && N.kind(c) !== 1) c = N.next(c); return wrap(c); },
  get lastElementChild() { let c = N.last(this[I]); while (c >= 0 && N.kind(c) !== 1) c = N.previous(c); return wrap(c); },
  get childElementCount() { return elements(this[I]).length; },
};
const siblings = {
  get nextElementSibling() { let c = N.next(this[I]); while (c >= 0 && N.kind(c) !== 1) c = N.next(c); return wrap(c); },
  get previousElementSibling() { let c = N.previous(this[I]); while (c >= 0 && N.kind(c) !== 1) c = N.previous(c); return wrap(c); },
};
const byTag = { 
  getElementsByTagName(t) { t = String(t); return live(HTMLCollection.prototype, () => (t === '*' ? select(this[I], '*', true) : N.byTag(this[I], t))); },
  getElementsByTagNameNS(_, t) { return this.getElementsByTagName(t); },
  getElementsByClassName(c) {
    const s = String(c).trim().split(/\s+/).filter(Boolean).map((x) => '.' + CSS.escape(x)).join('');
    return live(HTMLCollection.prototype, () => (s ? select(this[I], s, true) : []));
  },
};

class CharacterData extends Node {
  get data() { return N.data(this[I]); }
  set data(v) {
    const old = observers.size ? this.data : null;
    N.setData(this[I], str(v));
    if (observers.size) record(this[I], 'characterData', { oldValue: old });
  }
  get nodeValue() { return this.data; }
  set nodeValue(v) { this.data = v; }
  get textContent() { return this.data; }
  set textContent(v) { this.data = v; }
  get length() { return this.data.length; }
  appendData(s) { this.data += s; }
  deleteData(at, n) { this.replaceData(at, n, ''); }
  insertData(at, s) { this.replaceData(at, 0, s); }
  replaceData(at, n, s) { const d = this.data; this.data = d.slice(0, at) + s + d.slice(at + n); }
  substringData(at, n) { return this.data.substr(at, n); }
}
mix(CharacterData.prototype, childNode); mix(CharacterData.prototype, siblings);
const creating = (o, id) => { def(o, I, id); wrappers.set(id, o); N.pin(id); };
class Text extends CharacterData {
  constructor(s = '') { super(); creating(this, N.create(3, String(s))); }
  get nodeName() { return '#text'; }
  get wholeText() { return this.data; }
  splitText(at) { const t = new Text(this.data.slice(at)); this.data = this.data.slice(0, at); if (this.parentNode) this.after(t); return t; }
}
class Comment extends CharacterData {
  constructor(s = '') { super(); creating(this, N.create(8, String(s))); }
  get nodeName() { return '#comment'; }
}
class DocumentType extends Node {
  get nodeName() { return 'html'; } get name() { return 'html'; } get publicId() { return ''; } get systemId() { return ''; }
}
mix(DocumentType.prototype, childNode);
class DocumentFragment extends Node {
  constructor() { super(); creating(this, N.create(11, '')); }
  get nodeName() { return '#document-fragment'; }
  getElementById(id) { return this.querySelector('#' + CSS.escape(id)); }
}
mix(DocumentFragment.prototype, parentNode);

// ---- Attributes, classes and styles

class DOMTokenList {
  constructor(e, name) { def(this, '_rlb_e', e); def(this, '_rlb_n', name); }
  _rlb_all() { return [...new Set((this._rlb_e.getAttribute(this._rlb_n) || '').split(/[ \t\n\f\r]+/).filter(Boolean))]; }
  _rlb_put(l) { this._rlb_e.setAttribute(this._rlb_n, l.join(' ')); }
  get length() { return this._rlb_all().length; }
  get value() { return this._rlb_e.getAttribute(this._rlb_n) || ''; }
  set value(v) { this._rlb_e.setAttribute(this._rlb_n, v); }
  _rlb_check(t) { t = String(t); if (t === '') fail('SyntaxError', 'The token provided must not be empty.'); if (/\s/.test(t)) fail('InvalidCharacterError', 'The token contains whitespace.'); return t; }
  contains(t) { return N.hasWord(this._rlb_e[I], this._rlb_n, String(t)); }
  add(...t) { const l = this._rlb_all(); let n = l.length; for (const x of t) { this._rlb_check(x); if (!l.includes(String(x))) l.push(String(x)); } if (l.length !== n) this._rlb_put(l); }
  remove(...t) { t = t.map((x) => this._rlb_check(x)); const l = this._rlb_all(); const k = l.filter((x) => !t.includes(x)); if (k.length !== l.length) this._rlb_put(k); }
  toggle(t, force) {
    const has = this.contains(this._rlb_check(t));
    if (has && force !== true) { this.remove(t); return false; }
    if (!has && force !== false) { this.add(t); return true; }
    return has;
  }
  replace(a, b) { const l = this._rlb_all(); const i = l.indexOf(a); if (i < 0) return false; l[i] = String(b); this._rlb_put([...new Set(l)]); return true; }
  item(i) { return this._rlb_all()[i] ?? null; }
  supports() { return true; }
  forEach(f, self) { this._rlb_all().forEach((x, i) => f.call(self, x, i, this)); }
  entries() { return this._rlb_all().entries(); } keys() { return this._rlb_all().keys(); } values() { return this._rlb_all().values(); }
  [Symbol.iterator]() { return this._rlb_all()[Symbol.iterator](); }
  toString() { return this.value; }
}
for (let i = 0; i < 12; i++) Object.defineProperty(DOMTokenList.prototype, i, { get() { return this._rlb_all()[i]; } });

const dashed = (k) => (k === 'cssFloat' ? 'float' : k.startsWith('--') || k.includes('-') ? k : k.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase()).replace(/^(webkit|moz|ms)-/, '-$1-'));
// `a: b; c: url(x;y)` as [name, value, priority].
const declarations = (text) => {
  const out = [];
  let depth = 0, quote = '', start = 0;
  const add = (part) => {
    const at = part.indexOf(':');
    if (at < 1) return;
    let name = part.slice(0, at).trim(), value = part.slice(at + 1).trim(), priority = '';
    if (!name.startsWith('--')) name = name.toLowerCase();
    const m = /\s*!\s*important\s*$/i.exec(value);
    if (m) { value = value.slice(0, m.index); priority = 'important'; }
    if (value === '' && !name.startsWith('--')) return;
    const i = out.findIndex((d) => d[0] === name);
    if (i >= 0) out.splice(i, 1);
    out.push([name, value, priority]);
  };
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (quote) { if (c === '\\') i++; else if (c === quote) quote = ''; } else if (c === '"' || c === "'") quote = c;
    else if (c === '(') depth++; else if (c === ')') depth--;
    else if (c === ';' && depth <= 0) { add(text.slice(start, i)); start = i + 1; }
  }
  add(text.slice(start));
  return out;
};
class CSSStyleDeclaration {
  constructor(read, write) { def(this, '_rlb_read', read); def(this, '_rlb_write', write); def(this, '_rlb_text', null); def(this, '_rlb_parsed', []); }
  _rlb_list() { const t = this._rlb_read(); if (t !== this._rlb_text) { this._rlb_text = t; this._rlb_parsed = declarations(t); } return this._rlb_parsed; }
  _rlb_save(l) { this._rlb_write(l.map(([n, v, p]) => `${n}: ${v}${p ? ' !important' : ''};`).join(' ')); }
  get cssText() { return this._rlb_read(); }
  set cssText(v) { this._rlb_write(str(v)); }
  get length() { return this._rlb_list().length; }
  get parentRule() { return null; }
  item(i) { return (this._rlb_list()[i] || [''])[0]; }
  getPropertyValue(n) {
    n = dashed(String(n));
    const l = this._rlb_list();
    const d = l.find((x) => x[0] === n);
    if (d) return d[1];
    // One side of a shorthand.
    const m = /^(margin|padding)-(top|right|bottom|left)$/.exec(n);
    const s = m && l.find((x) => x[0] === m[1]);
    if (!s) return '';
    const v = s[1].split(/\s+/), i = ['top', 'right', 'bottom', 'left'].indexOf(m[2]);
    return v[i] ?? v[i - 2] ?? v[0];
  }
  getPropertyPriority(n) { const d = this._rlb_list().find((x) => x[0] === dashed(String(n))); return d ? d[2] : ''; }
  setProperty(n, v, p) {
    n = dashed(String(n)); v = str(v).trim();
    if (v === '') return void this.removeProperty(n);
    if (/^[^("']*[;{}]/.test(v)) return;
    const l = this._rlb_list().slice(), i = l.findIndex((x) => x[0] === n), d = [n, v, str(p).toLowerCase() === 'important' ? 'important' : ''];
    if (i >= 0) { if (l[i][1] === v && l[i][2] === d[2]) return; l[i] = d; } else l.push(d);
    this._rlb_save(l);
  }
  removeProperty(n) { n = dashed(String(n)); const l = this._rlb_list(), old = this.getPropertyValue(n); if (l.some((x) => x[0] === n)) this._rlb_save(l.filter((x) => x[0] !== n)); return old; }
  [Symbol.iterator]() { return this._rlb_list().map((x) => x[0])[Symbol.iterator](); }
}
const KNOWN = /^(-?-?[a-z][a-zA-Z0-9-]*)$/;
const styleTraps = {
  get(t, k, r) {
    if (typeof k === 'symbol' || k in t) return Reflect.get(t, k, t);
    if (/^\d+$/.test(k)) return t.item(+k) || undefined;
    return KNOWN.test(k) && k !== 'toJSON' && k !== 'then' ? t.getPropertyValue(k) : undefined;
  },
  set(t, k, v) { if (typeof k === 'symbol' || k === 'cssText' || k.startsWith('_')) t[k] = v; else t.setProperty(k, v); return true; },
  has(t, k) { return k in t || (typeof k === 'string' && N.supports(dashed(k))); },
  deleteProperty(t, k) { t.removeProperty(k); return true; },
  ownKeys(t) { return t._rlb_list().map((_, i) => String(i)); },
  getOwnPropertyDescriptor(t, k) { const v = styleTraps.get(t, k); return v === undefined ? undefined : { value: v, writable: true, enumerable: true, configurable: true }; },
};
const newStyle = (read, write) => new Proxy(new CSSStyleDeclaration(read, write), styleTraps);
const fixed = () => fail('NoModificationAllowedError', 'These styles are computed.');
const getComputedStyle = (e, pseudo) => {
  const id = idOf(e);
  const s = new CSSStyleDeclaration(() => '', fixed);
  s.getPropertyValue = (n) => N.computed(id, dashed(String(n)), pseudo ? String(pseudo) : '');
  return new Proxy(s, styleTraps);
};

class Attr {
  constructor(e, name, value) { this.ownerElement = e; this.name = name; def(this, '_rlb_v', value); }
  get value() { return this.ownerElement ? this.ownerElement.getAttribute(this.name) ?? this._rlb_v : this._rlb_v; }
  set value(v) { this._rlb_v = String(v); if (this.ownerElement) this.ownerElement.setAttribute(this.name, v); }
  get nodeName() { return this.name; } get localName() { return this.name; } get nodeValue() { return this.value; }
  get nodeType() { return 2; } get specified() { return true; } get namespaceURI() { return null; } get prefix() { return null; }
}
class NamedNodeMap {
  item(i) { return this[i] || null; }
  getNamedItem(n) { return Array.prototype.find.call(this, (a) => a.name === n) || null; }
  setNamedItem(a) { this._rlb_e.setAttribute(a.name, a.value); }
  removeNamedItem(n) { this._rlb_e.removeAttribute(n); }
}
def(NamedNodeMap.prototype, Symbol.iterator, Array.prototype[Symbol.iterator]);

class DOMRectReadOnly {
  constructor(x = 0, y = 0, width = 0, height = 0) { this.x = x; this.y = y; this.width = width; this.height = height; this.top = y; this.left = x; this.right = x + width; this.bottom = y + height; }
  toJSON() { return { ...this }; }
  static fromRect(r = {}) { return new this(r.x, r.y, r.width, r.height); }
}
class DOMRect extends DOMRectReadOnly {}

// ---- Elements

const HTML = 'http://www.w3.org/1999/xhtml', SVG = 'http://www.w3.org/2000/svg';
const attributeChanged = (e, name, old, value) => {
  if (observers.size) record(e[I], 'attributes', { attributeName: name, oldValue: old });
  const c = e._rlb_custom;
  if (c && c.observed.includes(name) && e.attributeChangedCallback) guarded(e.attributeChangedCallback, e, [name, old, value, null]);
};
const watched = (e) => observers.size > 0 || e._rlb_custom;
class Element extends Node {
  get tagName() { const t = N.tag(this[I]); return this.namespaceURI === HTML ? t.toUpperCase() : t; }
  get nodeName() { return this.tagName; }
  get localName() { return N.tag(this[I]); }
  get prefix() { return null; }
  get namespaceURI() { return N.svg(this[I]) ? SVG : HTML; }
  getAttribute(n) { return N.attr(this[I], this._rlb_name(n)); }
  _rlb_name(n) { n = String(n); return /[A-Z]/.test(n) && !N.svg(this[I]) ? n.toLowerCase() : n; }
  setAttribute(n, v) {
    if (arguments.length < 2) throw new TypeError('setAttribute: 2 arguments required');
    n = this._rlb_name(n); v = String(v);
    if (!n || /[\s"'>\/=]/.test(n)) fail('InvalidCharacterError', `'${n}' is not a valid attribute name.`);
    const old = watched(this) ? N.attr(this[I], n) : null;
    N.setAttr(this[I], n, v);
    if (n.startsWith('on') && this[H]) delete this[H][n.slice(2)];
    if (n.startsWith('on')) N.listening(n.slice(2));
    if (watched(this)) attributeChanged(this, n, old, v);
    if (n === 'src' || n === 'href') N.addressed(this[I]);
  }
  removeAttribute(n) {
    n = this._rlb_name(n);
    const old = N.attr(this[I], n);
    if (old === null) return;
    N.removeAttr(this[I], n);
    if (n.startsWith('on') && this[H]) delete this[H][n.slice(2)];
    if (watched(this)) attributeChanged(this, n, old, null);
  }
  hasAttribute(n) { return this.getAttribute(n) !== null; }
  hasAttributes() { return N.attrs(this[I]).length > 0; }
  toggleAttribute(n, force) {
    const has = this.hasAttribute(n);
    if (has && force !== true) { this.removeAttribute(n); return false; }
    if (!has && force !== false) { this.setAttribute(n, ''); return true; }
    return has;
  }
  getAttributeNames() { return N.attrs(this[I]); }
  getAttributeNS(ns, n) { return this.getAttribute(n) ?? this.getAttribute('xlink:' + n); }
  setAttributeNS(ns, n, v) { this.setAttribute(n, v); }
  removeAttributeNS(ns, n) { this.removeAttribute(n); }
  hasAttributeNS(ns, n) { return this.hasAttribute(n); }
  getAttributeNode(n) { const v = this.getAttribute(n); return v === null ? null : new Attr(this, this._rlb_name(n), v); }
  setAttributeNode(a) { this.setAttribute(a.name, a.value); a.ownerElement = this; return null; }
  removeAttributeNode(a) { this.removeAttribute(a.name); return a; }
  get attributes() {
    const l = Object.setPrototypeOf(N.attrs(this[I]).map((n) => new Attr(this, n, N.attr(this[I], n))), NamedNodeMap.prototype);
    def(l, '_rlb_e', this);
    for (const a of l) if (!(a.name in l)) def(l, a.name, a);
    return l;
  }
  get id() { return N.attr(this[I], 'id') || ''; }
  set id(v) { this.setAttribute('id', v); }
  get className() { return N.attr(this[I], 'class') || ''; }
  set className(v) { this.setAttribute('class', v); }
  get classList() { return this._rlb_classes || (def(this, '_rlb_classes', new DOMTokenList(this, 'class')), this._rlb_classes); }
  set classList(v) { this.className = v; }
  get part() { return new DOMTokenList(this, 'part'); }
  get slot() { return this.getAttribute('slot') || ''; }
  set slot(v) { this.setAttribute('slot', v); }
  get innerHTML() { return N.html(this[I], false); }
  set innerHTML(v) {
    const gone = observers.size || registry.size ? N.children(this[I]) : [];
    N.setHtml(this[I], str(v));
    for (const id of gone) removed(id, this[I], -1, -1);
    if (observers.size || registry.size) for (const id of N.children(this[I])) inserted(id, this[I]);
  }
  get outerHTML() { return N.html(this[I], true); }
  set outerHTML(v) { const p = this.parentNode; if (p) { const f = wrap(N.parse(p.localName || 'body', str(v))); this.replaceWith(f); } }
  setHTMLUnsafe(v) { this.innerHTML = v; }
  getHTML() { return this.innerHTML; }
  insertAdjacentHTML(where, html) { this._rlb_adjacent(where, () => wrap(N.parse(/^(beforeb|aftere)/i.test(where) ? (this.parentNode || this).localName || 'body' : this.localName, String(html)))); }
  insertAdjacentElement(where, e) { this._rlb_adjacent(where, () => e); return e; }
  insertAdjacentText(where, s) { this._rlb_adjacent(where, () => document.createTextNode(s)); }
  _rlb_adjacent(where, make) {
    switch (String(where).toLowerCase()) {
      case 'beforebegin': return void (this.parentNode && insert(this.parentNode, make(), this));
      case 'afterbegin': return void insert(this, make(), this.firstChild);
      case 'beforeend': return void insert(this, make(), null);
      case 'afterend': return void (this.parentNode && insert(this.parentNode, make(), this.nextSibling));
      default: fail('SyntaxError', `'${where}' is not a position.`);
    }
  }
  matches(s) { return N.matches(this[I], String(s)); }
  webkitMatchesSelector(s) { return this.matches(s); }
  closest(s) { return wrap(N.closest(this[I], String(s))); }
  getBoundingClientRect() { return new DOMRect(...N.rect(this[I])); }
  getClientRects() { const r = this.getBoundingClientRect(); return Object.assign(r.width || r.height ? [r] : [], { item(i) { return this[i] || null; } }); }
  get clientWidth() { return N.box(this[I])[0]; } get clientHeight() { return N.box(this[I])[1]; }
  get clientLeft() { return N.box(this[I])[2]; } get clientTop() { return N.box(this[I])[3]; }
  get scrollWidth() { return N.box(this[I])[4]; } get scrollHeight() { return N.box(this[I])[5]; }
  get scrollLeft() { return N.box(this[I])[6]; } get scrollTop() { return N.box(this[I])[7]; }
  set scrollLeft(v) { N.setScroll(this[I], +v || 0, this.scrollTop); }
  set scrollTop(v) { N.setScroll(this[I], this.scrollLeft, +v || 0); }
  scrollTo(x, y) { if (typeof x === 'object' && x) { y = x.top ?? this.scrollTop; x = x.left ?? this.scrollLeft; } N.setScroll(this[I], +x || 0, +y || 0); }
  scroll(x, y) { this.scrollTo(x, y); }
  scrollBy(x, y) { if (typeof x === 'object' && x) { y = x.top || 0; x = x.left || 0; } this.scrollTo(this.scrollLeft + (+x || 0), this.scrollTop + (+y || 0)); }
  scrollIntoView(o) { N.scrollIntoView(this[I], o === false ? 'end' : (o && o.block) || 'start'); }
  scrollIntoViewIfNeeded() { N.scrollIntoView(this[I], 'nearest'); }
  attachShadow(init) {
    if (!init || (init.mode !== 'open' && init.mode !== 'closed')) throw new TypeError("attachShadow: 'mode' must be 'open' or 'closed'");
    let id = N.attachShadow(this[I]);
    if (id < 0) {
      // The one that came in the HTML may be claimed once.
      id = N.shadow(this[I]);
      if (id < 0 || wrap(id)._rlb_made) fail('NotSupportedError', 'There is a shadow root already.');
      const old = wrap(id);
      while (old.firstChild) old.removeChild(old.firstChild);
    }
    shadows.any = true;
    const root = wrap(id);
    def(root, '_rlb_made', true);
    def(root, 'mode', init.mode);
    def(root, 'delegatesFocus', !!init.delegatesFocus);
    def(root, 'slotAssignment', init.slotAssignment || 'named');
    if (N.first(this[I]) >= 0) slotsChanged(this[I]);
    return root;
  }
  get shadowRoot() { const id = N.shadow(this[I]); if (id < 0) return null; shadows.any = true; const r = wrap(id); return r.mode === 'closed' ? null : r; }
  get assignedSlot() { const s = wrap(N.slot(this[I])); return s && s.getRootNode().mode !== 'closed' ? s : null; }
  animate() { return new Animation(); }
  getAnimations() { return []; }
  requestFullscreen() { return Promise.reject(new TypeError('Fullscreen is not available')); }
  setPointerCapture() {} releasePointerCapture() {} hasPointerCapture() { return false; }
  checkVisibility() { const r = this.getBoundingClientRect(); return this.isConnected && getComputedStyle(this).visibility !== 'hidden' && (r.width > 0 || r.height > 0); }
}
for (const t of [parentNode, childNode, siblings, byTag]) mix(Element.prototype, t);
class Animation extends EventTarget {
  constructor() { super(); this.playState = 'finished'; this.finished = Promise.resolve(this); this.ready = this.finished; this.currentTime = 0; this.effect = null; setTimeout(() => this.onfinish && this.onfinish(new Event('finish')), 0); }
  play() {} pause() {} cancel() {} finish() {} reverse() {} commitStyles() {} persist() {} updatePlaybackRate() {}
}
class HTMLElement extends Element {
  constructor() {
    super();
    // Called by the constructor of a custom element.
    const u = upgrading.pop();
    if (u) return Object.setPrototypeOf(u, new.target.prototype);
    const d = [...registry.values()].find((c) => c.constructor === new.target);
    if (!d) throw new TypeError('Illegal constructor');
    creating(this, N.create(1, d.name));
    def(this, '_rlb_custom', d); N.defined(this[I]);
  }
  get style() { return this._rlb_style || (def(this, '_rlb_style', newStyle(() => N.attr(this[I], 'style') || '', (v) => this.setAttribute('style', v))), this._rlb_style); }
  set style(v) { this.setAttribute('style', v); }
  get dataset() {
    const e = this, name = (k) => 'data-' + k.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase());
    const all = () => N.attrs(e[I]).filter((n) => n.startsWith('data-')).map((n) => n.slice(5).replace(/-([a-z])/g, (_, c) => c.toUpperCase()));
    return this._rlb_data || (def(this, '_rlb_data', new Proxy({}, {
      get: (t, k) => (typeof k === 'string' ? N.attr(e[I], name(k)) ?? undefined : t[k]),
      set: (_, k, v) => { e.setAttribute(name(k), v); return true; },
      has: (_, k) => typeof k === 'string' && N.attr(e[I], name(k)) !== null,
      deleteProperty: (_, k) => { e.removeAttribute(name(k)); return true; },
      ownKeys: all,
      getOwnPropertyDescriptor: (_, k) => { const v = typeof k === 'string' ? N.attr(e[I], name(k)) : null; return v === null ? undefined : { value: v, writable: true, enumerable: true, configurable: true }; },
    })), this._rlb_data);
  }
  get innerText() { return N.innerText(this[I]); }
  set innerText(v) { const lines = str(v).split('\n'); if (lines.length === 1) this.textContent = v; else { this.textContent = ''; lines.forEach((l, i) => { if (i) this.appendChild(document.createElement('br')); this.appendChild(document.createTextNode(l)); }); } }
  get outerText() { return this.innerText; }
  get offsetWidth() { return Math.round(N.rect(this[I])[2]); }
  get offsetHeight() { return Math.round(N.rect(this[I])[3]); }
  get offsetParent() { return wrap(N.offsetParent(this[I])); }
  get offsetLeft() { return Math.round(N.rect(this[I])[0] - this._rlb_origin()[0]); }
  get offsetTop() { return Math.round(N.rect(this[I])[1] - this._rlb_origin()[1]); }
  _rlb_origin() { const p = N.offsetParent(this[I]); if (p < 0 || N.tag(p) === 'body') return [-global.scrollX, -global.scrollY]; const r = N.rect(p), b = N.box(p); return [r[0] + b[2] - b[6], r[1] + b[3] - b[7]]; }
  get tabIndex() { const v = parseInt(this.getAttribute('tabindex'), 10); return Number.isNaN(v) ? (/^(a|button|input|select|textarea)$/.test(this.localName) ? 0 : -1) : v; }
  set tabIndex(v) { this.setAttribute('tabindex', v); }
  get hidden() { return this.hasAttribute('hidden'); }
  set hidden(v) { this.toggleAttribute('hidden', !!v); }
  get isContentEditable() { return !!this.closest('[contenteditable=""],[contenteditable="true"]'); }
  get contentEditable() { return this.getAttribute('contenteditable') || 'inherit'; }
  set contentEditable(v) { this.setAttribute('contenteditable', v); }
  get draggable() { return this.getAttribute('draggable') === 'true'; }
  set draggable(v) { this.setAttribute('draggable', !!v); }
  get inert() { return this.hasAttribute('inert'); }
  set inert(v) { this.toggleAttribute('inert', !!v); }
  focus() { N.focus(this[I]); }
  blur() { N.blur(this[I]); }
  click() { N.click(this[I]); }
  attachInternals() { return { setFormValue: noop, setValidity: noop, states: new Set(), form: null }; }
  showPopover() { this.setAttribute('open', ''); } hidePopover() { this.removeAttribute('open'); } togglePopover() { this.toggleAttribute('open'); }
}
onHandlers(HTMLElement.prototype, COMMON);
class HTMLUnknownElement extends HTMLElement {}
class ShadowRoot extends DocumentFragment {
  constructor() { throw new TypeError('Illegal constructor'); }
  get host() { return wrap(N.host(this[I])); }
  get activeElement() { const f = N.focused(); return f >= 0 ? wrap(N.seen(f, this[I])) : null; }
  get adoptedStyleSheets() { return adoptedOf(this); } set adoptedStyleSheets(l) { adopt(this, l); }
  get styleSheets() { return Object.assign([...this.querySelectorAll('style,link[rel~=stylesheet]')].map(sheetOf), { item(i) { return this[i] || null; } }); }
  elementFromPoint(x, y) { const e = N.at(+x, +y); return e < 0 ? null : wrap(N.seen(e, this[I])); }
  elementsFromPoint(x, y) { const e = this.elementFromPoint(x, y); return e ? [e] : []; }
  getSelection() { return global.getSelection(); }
  setHTMLUnsafe(v) { this.innerHTML = v; } getHTML() { return this.innerHTML; }
}
ShadowRoot.prototype.mode = 'open';
Object.defineProperty(ShadowRoot.prototype, 'innerHTML', Object.getOwnPropertyDescriptor(Element.prototype, 'innerHTML'));
onHandlers(ShadowRoot.prototype, 'slotchange');
class SVGElement extends Element {
  get ownerSVGElement() { return this.closest('svg'); }
  getBBox() { const r = this.getBoundingClientRect(); return new DOMRect(0, 0, r.width, r.height); }
  getTotalLength() { return 0; } getPointAtLength() { return { x: 0, y: 0 }; } getComputedTextLength() { return this.getBoundingClientRect().width; }
  getCTM() { return null; } getScreenCTM() { return null; }
}
for (const k of ['style', 'dataset', 'focus', 'blur', 'click', 'tabIndex']) Object.defineProperty(SVGElement.prototype, k, Object.getOwnPropertyDescriptor(HTMLElement.prototype, k));
onHandlers(SVGElement.prototype, COMMON);
Object.defineProperty(SVGElement.prototype, 'className', { get() { const e = this; return { get baseVal() { return e.getAttribute('class') || ''; }, set baseVal(v) { e.setAttribute('class', v); }, get animVal() { return this.baseVal; }, toString() { return this.baseVal; } }; }, set(v) { this.setAttribute('class', v); }, configurable: true });
class SVGSVGElement extends SVGElement { createSVGPoint() { return { x: 0, y: 0, matrixTransform() { return this; } }; } createSVGRect() { return new DOMRect(); } }

// Properties that show an attribute.
const reflect = (c, names) => {
  for (const item of names.split(' ')) {
    const [prop, attr = prop.toLowerCase(), type = 's'] = item.split(':');
    const name = attr || prop.toLowerCase();
    Object.defineProperty(c.prototype, prop, {
      configurable: true, enumerable: true,
      get() {
        const v = N.attr(this[I], name);
        if (type === 'b') return v !== null;
        if (type === 'n') return parseInt(v, 10) || 0;
        if (type === 'u') return v === null ? '' : N.resolve(v) || v;
        return v === null ? '' : v;
      },
      set(v) { if (type === 'b') this.toggleAttribute(name, !!v); else this.setAttribute(name, v); },
    });
  }
};
const element = (name, tags, base = HTMLElement, body = class {}) => {
  const c = { [name]: class extends base {} }[name];
  for (const k of Object.getOwnPropertyNames(body.prototype)) if (k !== 'constructor') Object.defineProperty(c.prototype, k, Object.getOwnPropertyDescriptor(body.prototype, k));
  for (const t of tags.split(' ')) if (t) interfaces[t] = c;
  def(global, name, c);
  return c;
};
reflect(HTMLElement, 'title lang dir accessKey role ariaLabel:aria-label ariaHidden:aria-hidden ariaExpanded:aria-expanded nonce popover enterKeyHint inputMode');
for (const t of 'section article nav aside header footer main address b i u s em strong small mark code kbd samp var sub sup cite dfn abbr figure figcaption noscript bdi bdo ruby rt rp wbr dd dt summary hgroup search center tt big strike nobr acronym'.split(' ')) interfaces[t] = HTMLElement;

const urlParts = class {
  get protocol() { return this._rlb_u('protocol') || ':'; } set protocol(v) { this._rlb_s('protocol', v); }
  get host() { return this._rlb_u('host'); } set host(v) { this._rlb_s('host', v); }
  get hostname() { return this._rlb_u('hostname'); } set hostname(v) { this._rlb_s('hostname', v); }
  get port() { return this._rlb_u('port'); } set port(v) { this._rlb_s('port', v); }
  get pathname() { return this._rlb_u('pathname'); } set pathname(v) { this._rlb_s('pathname', v); }
  get search() { return this._rlb_u('search'); } set search(v) { this._rlb_s('search', v); }
  get hash() { return this._rlb_u('hash'); } set hash(v) { this._rlb_s('hash', v); }
  get origin() { return this._rlb_u('origin'); }
  get text() { return this.textContent; } set text(v) { this.textContent = v; }
  get relList() { return new DOMTokenList(this, 'rel'); }
  toString() { return this.href; }
  _rlb_u(k) { try { return new URL(this.href)[k]; } catch { return ''; } }
  _rlb_s(k, v) { try { const u = new URL(this.href); u[k] = v; this.href = u.href; } catch {} }
};
reflect(element('HTMLAnchorElement', 'a', HTMLElement, urlParts), 'href::u target rel download hreflang type name ping referrerPolicy');
reflect(element('HTMLAreaElement', 'area', HTMLElement, urlParts), 'href::u target rel alt coords shape');
element('HTMLHtmlElement', 'html'); element('HTMLHeadElement', 'head');
const PageBody = element('HTMLBodyElement', 'body');
reflect(PageBody, 'bgColor');
// Handlers on `<body>` are handlers of the window.
for (const t of ['load', 'error', 'scroll', 'resize', 'focus', 'blur', 'unload', 'beforeunload', 'hashchange', 'popstate', 'message', 'storage', 'online', 'offline', 'pagehide', 'pageshow']) {
  Object.defineProperty(PageBody.prototype, 'on' + t, { get() { return global['on' + t]; }, set(f) { global['on' + t] = f; }, configurable: true });
}
element('HTMLDivElement', 'div'); element('HTMLSpanElement', 'span'); element('HTMLParagraphElement', 'p');
element('HTMLHeadingElement', 'h1 h2 h3 h4 h5 h6'); element('HTMLPreElement', 'pre listing xmp'); element('HTMLBRElement', 'br'); element('HTMLHRElement', 'hr');
element('HTMLUListElement', 'ul'); reflect(element('HTMLOListElement', 'ol'), 'start::n type reversed::b'); reflect(element('HTMLLIElement', 'li'), 'value::n'); element('HTMLDListElement', 'dl');
reflect(element('HTMLQuoteElement', 'blockquote q'), 'cite'); reflect(element('HTMLTimeElement', 'time'), 'dateTime'); reflect(element('HTMLDataElement', 'data'), 'value');
reflect(element('HTMLModElement', 'ins del'), 'cite dateTime'); reflect(element('HTMLMetaElement', 'meta'), 'name content httpEquiv:http-equiv media'); reflect(element('HTMLBaseElement', 'base'), 'href::u target');
element('HTMLTitleElement', 'title', HTMLElement, class { get text() { return this.textContent; } set text(v) { this.textContent = v; } });
reflect(element('HTMLPictureElement', 'picture'), 'title'); reflect(element('HTMLSourceElement', 'source'), 'src::u srcset media type sizes'); reflect(element('HTMLTrackElement', 'track'), 'src::u kind label srclang default::b');
reflect(element('HTMLFontElement', 'font'), 'color face size'); reflect(element('HTMLMapElement', 'map'), 'name'); element('HTMLSlotElement', 'slot', HTMLElement, class {
  get name() { return this.getAttribute('name') || ''; } set name(v) { this.setAttribute('name', v); }
  assignedNodes(o) {
    const own = N.assigned(this[I]).map(wrap);
    if (!o || !o.flatten) return own;
    const shown = own.length || N.host(this.getRootNode()[I]) < 0 ? own : [...this.childNodes];
    return shown.flatMap((n) => (n.localName === 'slot' && N.host(n.getRootNode()[I]) >= 0 ? n.assignedNodes(o) : [n]));
  }
  assignedElements(o) { return this.assignedNodes(o).filter((n) => n.nodeType === 1); }
  assign() {}
});
reflect(element('HTMLDetailsElement', 'details'), 'open::b name');
reflect(element('HTMLDialogElement', 'dialog', HTMLElement, class {
  show() { this.open = true; } showModal() { this.open = true; }
  close(v) { if (!this.open) return; this.open = false; if (v !== undefined) this.returnValue = v; setTimeout(() => dispatch(this, new Event('close')), 0); }
  requestClose(v) { this.close(v); }
}), 'open::b');
interfaces.dialog.prototype.returnValue = '';
element('HTMLTemplateElement', 'template', HTMLElement, class {
  get content() { return wrap(N.template(this[I])); }
  get innerHTML() { return N.html(this[I], false); }
  set innerHTML(v) { const c = this.content; while (c.firstChild) c.removeChild(c.firstChild); c.appendChild(wrap(N.parse('template', str(v)))); }
});
reflect(element('HTMLScriptElement', 'script', HTMLElement, class { get text() { return this.textContent; } set text(v) { this.textContent = v; } get async() { return this.hasAttribute('async') || !this._rlb_parsed; } set async(v) { N.ordered(this[I], !v); def(this, '_rlb_parsed', !v); this.toggleAttribute('async', !!v); } }), 'src::u type charset defer::b noModule::b crossOrigin integrity referrerPolicy fetchPriority');
def(interfaces.script, 'supports', (t) => t === 'classic' || t === 'module' || t === 'importmap');

// ---- Style sheets

class CSSRule { constructor(text, sheet) { this.cssText = text; this.parentStyleSheet = sheet; } }
class CSSStyleRule extends CSSRule {
  constructor(text, sheet) { super(text, sheet); this.type = 1; const i = text.indexOf('{'); this.selectorText = text.slice(0, i).trim(); let body = text.slice(i + 1, text.lastIndexOf('}')); this.style = newStyle(() => body, (v) => { body = v; this.cssText = `${this.selectorText} { ${v} }`; sheet._rlb_changed(); }); }
}
const splitRules = (css) => {
  const out = [];
  let depth = 0, start = 0, quote = '';
  css = css.replace(/\/\*[^]*?\*\//g, '');
  for (let i = 0; i < css.length; i++) {
    const c = css[i];
    if (quote) { if (c === '\\') i++; else if (c === quote) quote = ''; } else if (c === '"' || c === "'") quote = c;
    else if (c === '{') depth++;
    else if ((c === '}' && --depth === 0) || (c === ';' && depth === 0)) { const r = css.slice(start, i + 1).trim(); if (r) out.push(r); start = i + 1; }
  }
  return out;
};
const makeRule = (text, sheet) => (text.startsWith('@') ? Object.assign(new CSSRule(text, sheet), { type: { '@m': 4, '@f': 5, '@k': 7, '@i': 3 }[text.slice(0, 2)] || 0 }) : new CSSStyleRule(text, sheet));
let sheetIds = 0;
class CSSStyleSheet {
  constructor() { this.ownerNode = null; this.disabled = false; this.href = null; this.type = 'text/css'; this.media = Object.assign([], { mediaText: '' }); def(this, '_rlb_rules', []); def(this, '_rlb_own', ''); }
  _rlb_load() { const t = this.ownerNode && this.ownerNode.localName === 'style' ? this.ownerNode.textContent : ''; if (t !== this._rlb_own) { this._rlb_own = t; this._rlb_rules = splitRules(t).map((r) => makeRule(r, this)); } return this._rlb_rules; }
  get cssRules() { const l = this._rlb_load(); if (!l.item) def(l, 'item', (i) => l[i] || null); return l; }
  get rules() { return this.cssRules; }
  insertRule(text, at = 0) { this._rlb_load().splice(at, 0, makeRule(String(text), this)); this._rlb_changed(); return at; }
  addRule(s, d, at) { this.insertRule(`${s}{${d}}`, at ?? this._rlb_load().length); return -1; }
  deleteRule(at) { this._rlb_load().splice(at, 1); this._rlb_changed(); }
  removeRule(at) { this.deleteRule(at); }
  replaceSync(css) { this._rlb_rules = splitRules(String(css)).map((r) => makeRule(r, this)); this._rlb_changed(); }
  replace(css) { this.replaceSync(css); return Promise.resolve(this); }
  // The text of the element stays as it is: the rules take its place.
  _rlb_changed() { const css = this._rlb_rules.map((r) => r.cssText).join('\n'); if (this.ownerNode) N.setRules(this.ownerNode[I], css); else N.sheet(this._rlb_id || (def(this, '_rlb_id', ++sheetIds), sheetIds), css); }
}
// The list may be changed in place.
const adoptedOf = (root) => {
  if (root._rlb_sheets) return root._rlb_sheets;
  const tell = (l) => { N.adopt(root[I], l.map((s) => { if (!s._rlb_id) s._rlb_changed(); return s._rlb_id; }).join()); return true; };
  def(root, '_rlb_sheets', new Proxy([], {
    set(l, k, v) { l[k] = v; return tell(l.filter((s) => s instanceof CSSStyleSheet)); },
    deleteProperty(l, k) { delete l[k]; return tell(l.filter((s) => s instanceof CSSStyleSheet)); },
  }));
  return root._rlb_sheets;
};
const adopt = (root, l) => {
  l = [...l];
  if (!l.every((s) => s instanceof CSSStyleSheet)) throw new TypeError('adoptedStyleSheets: not a CSSStyleSheet');
  adoptedOf(root).splice(0, Infinity, ...l);
};
const sheetOf = (e) => { if (!e._rlb_sheet) { const s = new CSSStyleSheet(); s.ownerNode = e; if (e.localName === 'link') s.href = e.href; def(e, '_rlb_sheet', s); } return e._rlb_sheet; };
const withSheet = class { get sheet() { return this.isConnected ? sheetOf(this) : null; } };
reflect(element('HTMLStyleElement', 'style', HTMLElement, withSheet), 'media type');
element('HTMLLinkElement', 'link', HTMLElement, withSheet);
reflect(interfaces.link, 'href::u rel media type as crossOrigin disabled::b hreflang sizes integrity');
def(interfaces.link.prototype, 'relList', null);
Object.defineProperty(interfaces.link.prototype, 'relList', { get() { const l = new DOMTokenList(this, 'rel'); l.supports = (t) => t === 'stylesheet'; return l; } });

// ---- Images and media

const Img = element('HTMLImageElement', 'img', HTMLElement, class {
  get naturalWidth() { return N.imageSize(this[I])[0]; }
  get naturalHeight() { return N.imageSize(this[I])[1]; }
  get complete() { return !this.getAttribute('src') || N.imageSize(this[I])[2] > 0; }
  get currentSrc() { return this.src; }
  get width() { return this.isConnected ? Math.round(N.rect(this[I])[2]) : parseInt(this.getAttribute('width'), 10) || this.naturalWidth; } set width(v) { this.setAttribute('width', v); }
  get height() { return this.isConnected ? Math.round(N.rect(this[I])[3]) : parseInt(this.getAttribute('height'), 10) || this.naturalHeight; } set height(v) { this.setAttribute('height', v); }
  decode() { return new Promise((ok, no) => { if (this.complete) ok(); else { this.addEventListener('load', () => ok(), { once: true }); this.addEventListener('error', () => no(new DOMException('', 'EncodingError')), { once: true }); } }); }
});
reflect(Img, 'src::u alt srcset sizes loading decoding crossOrigin useMap referrerPolicy fetchPriority isMap::b');
const Media = class {
  play() { return Promise.reject(new DOMException('Media playback is not available.', 'NotSupportedError')); }
  pause() {} load() {} canPlayType() { return ''; } fastSeek() {} setSinkId() { return Promise.resolve(); } captureStream() { return null; }
  get paused() { return true; } get ended() { return false; } get duration() { return NaN; } get readyState() { return 0; } get networkState() { return 3; } get error() { return null; }
  get buffered() { return { length: 0, start: noop, end: noop }; } get seekable() { return this.buffered; } get played() { return this.buffered; } get textTracks() { return []; } get currentSrc() { return this.src; }
};
const MediaElement = element('HTMLMediaElement', '', HTMLElement, Media);
reflect(MediaElement, 'src::u autoplay::b loop::b controls::b muted::b preload crossOrigin poster::u playsInline::b width::n height::n');
Object.assign(MediaElement.prototype, { currentTime: 0, volume: 1, playbackRate: 1, defaultMuted: false });
element('HTMLVideoElement', 'video', MediaElement); element('HTMLAudioElement', 'audio', MediaElement);
interfaces.video.prototype.videoWidth = 0; interfaces.video.prototype.videoHeight = 0;
const Frame = element('HTMLIFrameElement', 'iframe', HTMLElement, class { get contentWindow() { return null; } get contentDocument() { return null; } });
reflect(Frame, 'src::u srcdoc name width height allow loading referrerPolicy allowFullscreen::b sandbox');
reflect(element('HTMLObjectElement', 'object'), 'data::u type'); reflect(element('HTMLEmbedElement', 'embed'), 'src::u type');
// Drawings are accepted and not shown.
const canvas2d = (canvas) => new Proxy({ canvas, measureText: (s) => ({ width: String(s).length * 7, actualBoundingBoxAscent: 8, actualBoundingBoxDescent: 2 }), getImageData: (x, y, w, h) => ({ width: w, height: h, data: new Uint8ClampedArray(w * h * 4) }), createImageData: (w, h) => ({ width: w, height: h, data: new Uint8ClampedArray(w * h * 4) }), isPointInPath: () => false, getContextAttributes: () => ({}), getLineDash: () => [] }, {
  get: (t, k) => (k in t ? t[k] : typeof k === 'string' && /^(create|get)/.test(k) ? () => ({ addColorStop: noop, setTransform: noop }) : typeof k === 'string' && /^(fill|stroke|clear|begin|close|move|line|arc|bezier|quad|rect|ellipse|round|save|restore|scale|rotate|translate|transform|set|reset|draw|put|clip)/.test(k) && !/Style$/.test(k) ? noop : undefined),
  set: (t, k, v) => { t[k] = v; return true; },
});
element('HTMLCanvasElement', 'canvas', HTMLElement, class {
  get width() { return parseInt(this.getAttribute('width'), 10) || 300; } set width(v) { this.setAttribute('width', v); }
  get height() { return parseInt(this.getAttribute('height'), 10) || 150; } set height(v) { this.setAttribute('height', v); }
  getContext(kind) { return kind === '2d' ? this._2d || (def(this, '_2d', canvas2d(this)), this._2d) : null; }
  toDataURL() { return 'data:,'; } toBlob(f) { setTimeout(() => f(null), 0); }
});

// ---- Forms

const validity = (e) => {
  const v = e.value || '', a = (n) => e.getAttribute(n), type = (a('type') || '').toLowerCase();
  const s = { valueMissing: false, typeMismatch: false, patternMismatch: false, tooLong: false, tooShort: false, rangeUnderflow: false, rangeOverflow: false, stepMismatch: false, badInput: false, customError: !!e._rlb_error };
  if (!e.disabled && !/^(hidden|submit|button|reset)$/.test(type)) {
    if (e.hasAttribute('required')) s.valueMissing = type === 'checkbox' ? !e.checked : type === 'radio' ? !(e.checked || [...document.getElementsByName(e.name)].some((r) => r.checked && r.form === e.form)) : v === '';
    if (v !== '' && e.localName === 'input') {
      if (type === 'email') s.typeMismatch = !/^[^\s@,]+@[^\s@,]+$/.test(v);
      if (type === 'url') s.typeMismatch = !URL.canParse(v);
      if (a('pattern') !== null) try { s.patternMismatch = !new RegExp(`^(?:${a('pattern')})$`, 'u').test(v); } catch {}
      if (type === 'number' || type === 'range') { s.badInput = Number.isNaN(+v); if (a('min')) s.rangeUnderflow = +v < +a('min'); if (a('max')) s.rangeOverflow = +v > +a('max'); }
    }
    if (v !== '' && a('minlength') !== null) s.tooShort = v.length < +a('minlength');
  }
  s.valid = !Object.values(s).some(Boolean);
  return s;
};
const control = class {
  get form() { return wrap(N.form(this[I])); }
  get validity() { return validity(this); }
  get willValidate() { return !this.disabled; }
  get validationMessage() { return this._rlb_error || (this.validity.valid ? '' : 'Preencha este campo corretamente.'); }
  setCustomValidity(m) { def(this, '_rlb_error', str(m)); }
  checkValidity() { const ok = this.validity.valid; if (!ok) dispatch(this, new Event('invalid', { cancelable: true })); return ok; }
  reportValidity() { const ok = this.checkValidity(); if (!ok) this.focus(); return ok; }
  get labels() { return list(NodeList.prototype, select(0, 'label', true).filter((l) => wrap(l).control === this)); }
};
const text = class {
  get value() { return N.value(this[I]); }
  set value(v) { N.setValue(this[I], str(v)); }
  get textLength() { return this.value.length; }
  get selectionStart() { return N.selection(this[I])[0]; } set selectionStart(v) { N.select(this[I], v, Math.max(v, this.selectionEnd)); }
  get selectionEnd() { return N.selection(this[I])[1]; } set selectionEnd(v) { N.select(this[I], Math.min(this.selectionStart, v), v); }
  get selectionDirection() { return 'none'; }
  select() { this.focus(); N.select(this[I], 0, this.value.length); }
  setSelectionRange(a, b) { N.select(this[I], a, b); }
  setRangeText(t, a = this.selectionStart, b = this.selectionEnd) { const v = this.value; this.value = v.slice(0, a) + t + v.slice(b); }
};
const Input = element('HTMLInputElement', 'input', HTMLElement, control);
const extend = (c, body) => { for (const k of Object.getOwnPropertyNames(body.prototype)) if (k !== 'constructor') Object.defineProperty(c.prototype, k, Object.getOwnPropertyDescriptor(body.prototype, k)); };
extend(Input, text);
extend(Input, class {
  get type() { const t = (this.getAttribute('type') || 'text').toLowerCase(); return /^(text|search|email|url|tel|password|number|range|date|time|datetime-local|month|week|color|checkbox|radio|file|submit|button|reset|hidden|image)$/.test(t) ? t : 'text'; }
  set type(v) { this.setAttribute('type', v); }
  get checked() { return N.checked(this[I]); } set checked(v) { N.setChecked(this[I], !!v); }
  get defaultValue() { return this.getAttribute('value') || ''; } set defaultValue(v) { this.setAttribute('value', v); }
  get valueAsNumber() { return this.value === '' ? NaN : +this.value; } set valueAsNumber(v) { this.value = String(v); }
  get valueAsDate() { const d = new Date(this.value); return Number.isNaN(+d) ? null : d; }
  get files() { return this.type === 'file' ? Object.assign([], { item: () => null }) : null; }
  get list() { return document.getElementById(this.getAttribute('list')); }
  stepUp(n = 1) { this.value = (+this.value || 0) + n * (+this.step || 1); } stepDown(n = 1) { this.stepUp(-n); }
  showPicker() {}
});
reflect(Input, 'name placeholder disabled::b readOnly::b required::b multiple::b autofocus::b defaultChecked:checked:b autocomplete min max step pattern accept src::u alt size::n formAction::u formMethod formTarget width height');
Input.prototype.indeterminate = false;
const lengths = (c) => { for (const k of ['maxLength', 'minLength']) Object.defineProperty(c.prototype, k, { configurable: true, get() { const v = parseInt(this.getAttribute(k), 10); return v >= 0 ? v : -1; }, set(v) { this.setAttribute(k, v); } }); };
lengths(Input);
const TextArea = element('HTMLTextAreaElement', 'textarea', HTMLElement, control);
extend(TextArea, text);
lengths(TextArea);
extend(TextArea, class { get type() { return 'textarea'; } get defaultValue() { return this.textContent; } set defaultValue(v) { this.textContent = v; } });
reflect(TextArea, 'name placeholder disabled::b readOnly::b required::b autofocus::b rows::n cols::n wrap autocomplete');
const Button = element('HTMLButtonElement', 'button', HTMLElement, control);
extend(Button, class { get type() { const t = (this.getAttribute('type') || '').toLowerCase(); return t === 'button' || t === 'reset' ? t : 'submit'; } set type(v) { this.setAttribute('type', v); } });
reflect(Button, 'name value disabled::b autofocus::b formAction::u formMethod formTarget');
const Select = element('HTMLSelectElement', 'select', HTMLElement, control);
extend(Select, class {
  get options() {
    const s = this;
    const l = list(HTMLCollection.prototype, N.options(this[I]));
    def(l, 'add', (o, b) => s.add(o, b)); def(l, 'remove', (i) => s.remove(i));
    Object.defineProperty(l, 'selectedIndex', { get: () => s.selectedIndex, set: (v) => { s.selectedIndex = v; } });
    return l;
  }
  get length() { return this.options.length; } set length(n) { const o = this.options; for (let i = o.length - 1; i >= n; i--) o[i].remove(); }
  get value() { return N.value(this[I]); } set value(v) { N.setValue(this[I], str(v)); }
  get type() { return this.multiple ? 'select-multiple' : 'select-one'; }
  get selectedIndex() { return N.selectedIndex(this[I]); } set selectedIndex(i) { N.selectIndex(this[I], i); }
  get selectedOptions() { const l = this.options; return Object.setPrototypeOf([...l].filter((o) => o.selected), HTMLCollection.prototype); }
  item(i) { return this.options[i] || null; }
  add(o, b) { if (typeof b === 'number') b = this.options[b]; insert(b ? b.parentNode : this, o, b || null); }
  remove(i) { if (i === undefined) childNode.remove.call(this); else { const o = this.options[i]; if (o) o.remove(); } }
  [Symbol.iterator]() { return this.options[Symbol.iterator](); }
});
reflect(Select, 'name disabled::b required::b multiple::b size::n autocomplete');
const OptionElement = element('HTMLOptionElement', 'option', HTMLElement, class {
  get value() { return N.value(this[I]); } set value(v) { this.setAttribute('value', v); }
  get text() { return this.textContent.trim().replace(/\s+/g, ' '); } set text(v) { this.textContent = v; }
  get index() { const s = this.closest('select'); return s ? N.options(s[I]).indexOf(this[I]) : 0; }
  get selected() { const s = this.closest('select'); return s && !s.multiple ? s.selectedIndex === this.index : this.hasAttribute('selected'); }
  set selected(v) { const s = this.closest('select'); if (s && !s.multiple) { if (v) s.selectedIndex = this.index; else if (this.selected) s.selectedIndex = 0; } else this.toggleAttribute('selected', !!v); }
  get form() { const s = this.closest('select'); return s && s.form; }
  get label() { return this.getAttribute('label') || this.text; } set label(v) { this.setAttribute('label', v); }
});
reflect(OptionElement, 'disabled::b defaultSelected:selected:b');
reflect(element('HTMLOptGroupElement', 'optgroup'), 'label disabled::b'); element('HTMLDataListElement', 'datalist', HTMLElement, class { get options() { return this.getElementsByTagName('option'); } });
element('HTMLLabelElement', 'label', HTMLElement, class { get htmlFor() { return this.getAttribute('for') || ''; } set htmlFor(v) { this.setAttribute('for', v); } get control() { return this.hasAttribute('for') ? document.getElementById(this.htmlFor) : this.querySelector('input,select,textarea,button'); } get form() { const c = this.control; return c && c.form; } });
reflect(element('HTMLFieldSetElement', 'fieldset', HTMLElement, control), 'name disabled::b'); element('HTMLLegendElement', 'legend');
reflect(element('HTMLOutputElement', 'output', HTMLElement, class { get value() { return this.textContent; } set value(v) { this.textContent = v; } }), 'name');
reflect(element('HTMLProgressElement', 'progress'), 'max'); reflect(element('HTMLMeterElement', 'meter'), 'min max low high optimum');
for (const t of ['progress', 'meter']) Object.defineProperty(interfaces[t].prototype, 'value', { get() { return +this.getAttribute('value') || 0; }, set(v) { this.setAttribute('value', v); }, configurable: true });
const Form = element('HTMLFormElement', 'form', HTMLElement, class {
  get elements() { const l = list(HTMLCollection.prototype, N.controls(this[I])); for (const e of [...l]) for (const n of [e.id, e.getAttribute('name')]) if (n && !(n in l)) def(l, n, e); return l; }
  get length() { return this.elements.length; }
  submit() { N.submit(this[I], -1); }
  requestSubmit(b) { N.requestSubmit(this[I], b ? b[I] : -1); }
  reset() { if (dispatch(this, new Event('reset', { bubbles: true, cancelable: true }))) N.reset(this[I]); }
  checkValidity() { return [...this.elements].every((e) => !e.checkValidity || e.checkValidity()); }
  reportValidity() { for (const e of this.elements) if (e.reportValidity && !e.reportValidity()) return false; return true; }
  [Symbol.iterator]() { return this.elements[Symbol.iterator](); }
});
reflect(Form, 'name method target enctype encoding:enctype noValidate::b autocomplete acceptCharset:accept-charset rel');
Object.defineProperty(Form.prototype, 'action', { get() { const a = this.getAttribute('action'); return a ? N.resolve(a) : location.href; }, set(v) { this.setAttribute('action', v); }, configurable: true });
Object.defineProperty(Form.prototype, 'method', { get() { return (this.getAttribute('method') || 'get').toLowerCase(); }, set(v) { this.setAttribute('method', v); }, configurable: true });

// ---- Tables

const cells = class { get cells() { return live(HTMLCollection.prototype, () => elements(this[I]).filter((c) => /^t[dh]$/.test(N.tag(c)))); } get rowIndex() { const t = this.closest('table'); return t ? [...t.rows].indexOf(this) : -1; } get sectionRowIndex() { return [...this.parentNode.children].indexOf(this); } insertCell(i = -1) { const c = document.createElement('td'); insert(this, c, i < 0 ? null : this.cells[i] || null); return c; } deleteCell(i) { const c = this.cells[i < 0 ? this.cells.length - 1 : i]; if (c) c.remove(); } };
element('HTMLTableRowElement', 'tr', HTMLElement, cells);
const rows = class { get rows() { return live(HTMLCollection.prototype, () => N.byTag(this[I], 'tr')); } insertRow(i = -1) { const r = document.createElement('tr'), l = this.rows; const b = i < 0 ? null : l[i] || null; const p = b ? b.parentNode : l.length ? l[l.length - 1].parentNode : this; insert(p, r, b); return r; } deleteRow(i) { const l = this.rows, r = l[i < 0 ? l.length - 1 : i]; if (r) r.remove(); } };
element('HTMLTableSectionElement', 'thead tbody tfoot', HTMLElement, rows);
element('HTMLTableElement', 'table', HTMLElement, rows);
extend(interfaces.table, class {
  get tBodies() { return live(HTMLCollection.prototype, () => elements(this[I]).filter((c) => N.tag(c) === 'tbody')); }
  get tHead() { return this.querySelector('thead'); } get tFoot() { return this.querySelector('tfoot'); } get caption() { return this.querySelector('caption'); }
  _rlb_part(t, first) { let e = this.querySelector(t); if (!e) { e = document.createElement(t); insert(this, e, first ? this.firstChild : null); } return e; }
  createTHead() { return this._rlb_part('thead', true); } createTFoot() { return this._rlb_part('tfoot'); } createCaption() { return this._rlb_part('caption', true); } createTBody() { const e = document.createElement('tbody'); insert(this, e, null); return e; }
  deleteTHead() { const e = this.tHead; if (e) e.remove(); }
});
reflect(element('HTMLTableCellElement', 'td th'), 'colSpan:colspan:n rowSpan:rowspan:n headers scope');
extend(interfaces.td, class { get cellIndex() { return [...this.parentNode.cells].indexOf(this); } });
element('HTMLTableCaptionElement', 'caption'); element('HTMLTableColElement', 'col colgroup'); element('HTMLMenuElement', 'menu');

// ---- Custom elements

const registry = new Map();
const upgrading = [];
const waiting = new Map();
const upgrade = (id, d) => {
  let w = wrappers.get(id);
  if (!w) { w = Object.create(HTMLElement.prototype); def(w, I, id); wrappers.set(id, w); N.pin(id); }
  if (w._rlb_custom) return w;
  def(w, '_rlb_custom', d); N.defined(id);
  upgrading.push(w);
  const depth = upgrading.length;
  try { new d.constructor(); } catch (e) { report(e); }
  upgrading.length = Math.min(upgrading.length, depth - 1);
  for (const n of d.observed) { const v = N.attr(id, n); if (v !== null && w.attributeChangedCallback) guarded(w.attributeChangedCallback, w, [n, null, v, null]); }
  return w;
};
const connected = (id) => {
  const d = registry.get(N.tag(id));
  if (!d || !N.connected(id)) return;
  const w = upgrade(id, d);
  if (!w._rlb_on) { def(w, '_rlb_on', true); if (w.connectedCallback) guarded(w.connectedCallback, w, []); }
};
const disconnected = (id) => { const w = wrappers.get(id); if (w && w._rlb_on && !N.connected(id)) { def(w, '_rlb_on', false); if (w.disconnectedCallback) guarded(w.disconnectedCallback, w, []); } };
const customElements = {
  define(name, constructor) {
    name = String(name);
    if (!/^[a-z][^A-Z\s]*-[^A-Z\s]*$/.test(name)) fail('SyntaxError', `"${name}" is not a valid custom element name`);
    if (registry.has(name)) fail('NotSupportedError', `"${name}" has already been defined`);
    registry.set(name, { name, constructor, observed: [...(constructor.observedAttributes || [])].map(String) });
    for (const id of N.byTag(0, name)) connected(id);
    const w = waiting.get(name);
    if (w) { waiting.delete(name); w.resolve(constructor); }
  },
  get(name) { const d = registry.get(name); return d && d.constructor; },
  getName(c) { for (const d of registry.values()) if (d.constructor === c) return d.name; return null; },
  whenDefined(name) { const d = registry.get(name); if (d) return Promise.resolve(d.constructor); if (!waiting.has(name)) { const w = {}; w.promise = new Promise((r) => { w.resolve = r; }); waiting.set(name, w); } return waiting.get(name).promise; },
  upgrade(root) { for (const id of N.customs(root[I])) connected(id); },
};
class CustomElementRegistry {}
Object.setPrototypeOf(customElements, CustomElementRegistry.prototype);

// ---- Document

class Document extends Node {
  constructor() { super(); return document; }
  get nodeName() { return '#document'; }
  get textContent() { return null; }
  get documentElement() { return this.firstElementChild; }
  get head() { return wrap(select(0, 'head', false)); }
  get body() { return wrap(select(0, 'body', false)); }
  set body(b) { const o = this.body; if (o) o.replaceWith(b); else this.documentElement.appendChild(b); }
  get doctype() { return [...this.childNodes].find((n) => n.nodeType === 10) || null; }
  get title() { return N.title(); }
  set title(v) { let t = this.querySelector('title'); if (!t) { t = this.createElement('title'); (this.head || this.documentElement).appendChild(t); } t.textContent = v; }
  get cookie() { return N.cookie(); }
  set cookie(v) { N.setCookie(String(v)); }
  get readyState() { return readyState; }
  get URL() { return location.href; } get documentURI() { return location.href; }
  get baseURI() { return N.resolve('') || location.href; }
  get location() { return location; } set location(v) { location.href = v; }
  get referrer() { return N.referrer(); }
  get domain() { return location.hostname; } set domain(_) {}
  get defaultView() { return global; }
  get activeElement() { const f = N.focused(); return (f >= 0 && wrap(N.seen(f, 0))) || this.body; }
  hasFocus() { return N.visible(); }
  get hidden() { return !N.visible(); }
  get visibilityState() { return N.visible() ? 'visible' : 'hidden'; }
  get compatMode() { return this.doctype ? 'CSS1Compat' : 'BackCompat'; }
  get characterSet() { return 'UTF-8'; } get charset() { return 'UTF-8'; } get inputEncoding() { return 'UTF-8'; }
  get contentType() { return 'text/html'; } get dir() { return this.documentElement.dir; } set dir(v) { this.documentElement.dir = v; }
  get designMode() { return 'off'; } set designMode(_) {}
  get lastModified() { return new Date().toLocaleString('en-US'); }
  get currentScript() { return wrap(N.current()); }
  get scripts() { return this.getElementsByTagName('script'); } get forms() { return this.getElementsByTagName('form'); }
  get images() { return this.getElementsByTagName('img'); } get links() { return this.querySelectorAll('a[href],area[href]'); }
  get embeds() { return this.getElementsByTagName('embed'); } get anchors() { return this.querySelectorAll('a[name]'); }
  get all() { return this.getElementsByTagName('*'); }
  get styleSheets() { return Object.assign([...this.querySelectorAll('style,link[rel~=stylesheet]')].map(sheetOf), { item(i) { return this[i] || null; } }); }
  get adoptedStyleSheets() { return adoptedOf(this); } set adoptedStyleSheets(l) { adopt(this, l); }
  get scrollingElement() { return this.documentElement; }
  get fullscreenElement() { return null; } get fullscreenEnabled() { return false; } exitFullscreen() { return Promise.resolve(); }
  get pointerLockElement() { return null; }
  get fonts() { const f = new Set(); f.ready = f.ready || Promise.resolve(f); return Object.assign(f, { status: 'loaded', load: () => Promise.resolve([]), check: () => true, addEventListener: noop, removeEventListener: noop }); }
  get timeline() { return { currentTime: N.now() }; }
  get implementation() { return { createHTMLDocument: (t = '') => parseHtml(`<title>${escapeHtml(t)}</title><body></body>`), hasFeature: () => true, createDocument: () => parseHtml('') }; }
  createElement(t) {
    t = String(t);
    if (!/^[A-Za-z_][^\s\/>]*$/.test(t)) fail('InvalidCharacterError', `'${t}' is not a valid name.`);
    t = t.toLowerCase();
    return wrap(N.create(1, t));
  }
  createElementNS(ns, t) { const id = N.create(1, String(t).replace(/^.*:/, '')); if (ns === SVG) N.setSvg(id); return wrap(id); }
  createTextNode(s) { return wrap(N.create(3, String(s))); }
  createComment(s) { return wrap(N.create(8, String(s))); }
  createCDATASection(s) { return this.createTextNode(s); }
  createDocumentFragment() { return wrap(N.create(11, '')); }
  createAttribute(n) { return new Attr(null, String(n).toLowerCase(), ''); }
  createEvent(kind) { const c = { mouseevent: MouseEvent, mouseevents: MouseEvent, customevent: CustomEvent, keyboardevent: KeyboardEvent, uievent: UIEvent, uievents: UIEvent, messageevent: MessageEvent, focusevent: FocusEvent }[String(kind).toLowerCase()] || Event; return new c(''); }
  createRange() { return new Range(); }
  createTreeWalker(root, what, filter) { return new TreeWalker(root, what, filter); }
  createNodeIterator(root, what, filter) { return new TreeWalker(root, what, filter, true); }
  getElementById(id) { return wrap(N.byId(String(id))); }
  getElementsByName(n) { return this.querySelectorAll(`[name="${CSS.escape(n)}"]`); }
  elementFromPoint(x, y) { const e = N.at(+x, +y); return e < 0 ? null : wrap(N.seen(e, 0)); }
  elementsFromPoint(x, y) { const out = []; for (let e = this.elementFromPoint(x, y); e; e = e.parentElement) out.push(e); return out; }
  adoptNode(n) { if (n.parentNode) n.parentNode.removeChild(n); return n; }
  importNode(n, deep) { return n.cloneNode(deep); }
  write(...s) { N.write(s.map(String).join('')); }
  writeln(...s) { this.write(...s, '\n'); }
  open() { return this; } close() {}
  execCommand() { return false; } queryCommandSupported() { return false; } queryCommandEnabled() { return false; }
  getSelection() { return selection; }
  evaluate() { return { iterateNext: () => null, snapshotLength: 0, snapshotItem: () => null, singleNodeValue: null }; }
  startViewTransition(f) { const p = Promise.resolve().then(() => f && f()); return { ready: p, finished: p, updateCallbackDone: p, skipTransition: noop }; }
}
mix(Document.prototype, parentNode); mix(Document.prototype, byTag);
onHandlers(Document.prototype, COMMON + ' readystatechange visibilitychange DOMContentLoaded selectionchange fullscreenchange');
class HTMLDocument extends Document {}
let readyState = 'loading';
const document = Object.create(HTMLDocument.prototype);
def(document, I, 0); wrappers.set(0, document);

const escapeHtml = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;');
// Another document: a tree outside of the page that answers like one.
const parseHtml = (html) => {
  const f = wrap(N.parseDocument(String(html)));
  const d = Object.create(HTMLDocument.prototype);
  def(d, I, f[I]);
  for (const k of ['head', 'body', 'title']) Object.defineProperty(d, k, { get() { const e = d.querySelector(k); return k === 'title' ? (e ? e.textContent : '') : e; }, configurable: true });
  def(d, 'getElementById', (id) => d.querySelector('#' + CSS.escape(id)));
  def(d, 'defaultView', null);
  return d;
};
class DOMParser { parseFromString(s, type) { if (/xml/.test(type)) { const d = parseHtml(''); const f = wrap(N.parse('svg', String(s).replace(/<\?xml[^]*?\?>|<!DOCTYPE[^>]*>/gi, ''))); d.replaceChildren(f); return d; } return parseHtml(s); } }
class XMLSerializer { serializeToString(n) { return n.outerHTML || (n.documentElement ? n.documentElement.outerHTML : n.textContent); } }

const NodeFilter = { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 0xffffffff, SHOW_ELEMENT: 1, SHOW_TEXT: 4, SHOW_COMMENT: 128, SHOW_DOCUMENT: 256, SHOW_DOCUMENT_FRAGMENT: 1024 };
class TreeWalker {
  constructor(root, what = 0xffffffff, filter = null, iterator = false) { this.root = root; this.currentNode = root; this.whatToShow = what >>> 0; this.filter = filter; def(this, '_rlb_first', iterator); }
  _rlb_ok(n) { if (!((this.whatToShow >>> (n.nodeType - 1)) & 1)) return 3; if (!this.filter) return 1; return typeof this.filter === 'function' ? this.filter(n) : this.filter.acceptNode(n); }
  nextNode() {
    if (this._rlb_first) { this._rlb_first = false; if (this._rlb_ok(this.root) === 1) return this.root; }
    let n = this.currentNode, skip = false;
    for (;;) {
      let next = skip ? null : n.firstChild;
      while (!next) { if (n === this.root) return null; next = n.nextSibling; if (!next) { n = n.parentNode; if (!n) return null; } }
      n = next;
      const r = this._rlb_ok(n);
      if (r === 1) return (this.currentNode = n);
      skip = r === 2;
    }
  }
  previousNode() { let n = this.currentNode; while (n !== this.root) { let p = n.previousSibling; if (p) { while (p.lastChild) p = p.lastChild; n = p; } else n = n.parentNode; if (!n) return null; if (this._rlb_ok(n) === 1) return (this.currentNode = n); } return null; }
  parentNode() { let n = this.currentNode; while (n && n !== this.root) { n = n.parentNode; if (n && this._rlb_ok(n) === 1) return (this.currentNode = n); } return null; }
  _rlb_child(a, b) { for (let n = this.currentNode[a]; n; n = n[b]) if (this._rlb_ok(n) === 1) return (this.currentNode = n); return null; }
  firstChild() { return this._rlb_child('firstChild', 'nextSibling'); } lastChild() { return this._rlb_child('lastChild', 'previousSibling'); }
  nextSibling() { return this._rlb_child('nextSibling', 'nextSibling'); } previousSibling() { return this._rlb_child('previousSibling', 'previousSibling'); }
  detach() {}
}
class Range {
  constructor() { this.startContainer = this.endContainer = document; this.startOffset = this.endOffset = 0; }
  get collapsed() { return this.startContainer === this.endContainer && this.startOffset === this.endOffset; }
  get commonAncestorContainer() { let n = this.startContainer; while (n && !n.contains(this.endContainer)) n = n.parentNode; return n || document; }
  setStart(n, o) { this.startContainer = n; this.startOffset = o; } setEnd(n, o) { this.endContainer = n; this.endOffset = o; }
  _rlb_index(n) { return N.children(n.parentNode[I]).indexOf(n[I]); }
  setStartBefore(n) { this.setStart(n.parentNode, this._rlb_index(n)); } setStartAfter(n) { this.setStart(n.parentNode, this._rlb_index(n) + 1); }
  setEndBefore(n) { this.setEnd(n.parentNode, this._rlb_index(n)); } setEndAfter(n) { this.setEnd(n.parentNode, this._rlb_index(n) + 1); }
  selectNode(n) { this.setStartBefore(n); this.setEndAfter(n); }
  selectNodeContents(n) { this.setStart(n, 0); this.setEnd(n, n.nodeType === 3 ? n.length : N.children(n[I]).length); }
  collapse(start) { if (start) this.setEnd(this.startContainer, this.startOffset); else this.setStart(this.endContainer, this.endOffset); }
  cloneRange() { return Object.assign(new Range(), { ...this }); }
  createContextualFragment(html) { const c = this.startContainer; return wrap(N.runnable(N.parse((c.nodeType === 1 ? c : c.parentElement || document.body).localName, String(html)))); }
  _rlb_nodes() { return this.startContainer === this.endContainer && this.startContainer.nodeType !== 3 ? [...this.startContainer.childNodes].slice(this.startOffset, this.endOffset) : []; }
  deleteContents() { if (this.startContainer === this.endContainer && this.startContainer.nodeType === 3) this.startContainer.deleteData(this.startOffset, this.endOffset - this.startOffset); else for (const n of this._rlb_nodes()) n.remove(); this.collapse(true); }
  extractContents() { const f = document.createDocumentFragment(); for (const n of this._rlb_nodes()) f.appendChild(n); return f; }
  cloneContents() { const f = document.createDocumentFragment(); for (const n of this._rlb_nodes()) f.appendChild(n.cloneNode(true)); return f; }
  insertNode(n) { const c = this.startContainer; if (c.nodeType === 3) insert(c.parentNode, n, this.startOffset ? c.splitText(this.startOffset) : c); else insert(c, n, c.childNodes[this.startOffset] || null); }
  surroundContents(n) { n.appendChild(this.extractContents()); this.insertNode(n); }
  getBoundingClientRect() { const n = this.startContainer; const e = n.nodeType === 1 ? n : n.parentElement; return e ? e.getBoundingClientRect() : new DOMRect(); }
  getClientRects() { return [this.getBoundingClientRect()]; }
  toString() { if (this.startContainer === this.endContainer && this.startContainer.nodeType === 3) return this.startContainer.data.slice(this.startOffset, this.endOffset); return this._rlb_nodes().map((n) => n.textContent).join(''); }
  detach() {}
}
class Selection {
  constructor() { def(this, '_rlb_r', []); }
  get rangeCount() { return this._rlb_r.length; } get isCollapsed() { return !this._rlb_r.length || this._rlb_r[0].collapsed; } get type() { return this._rlb_r.length ? (this.isCollapsed ? 'Caret' : 'Range') : 'None'; }
  get anchorNode() { return this._rlb_r.length ? this._rlb_r[0].startContainer : null; } get anchorOffset() { return this._rlb_r.length ? this._rlb_r[0].startOffset : 0; }
  get focusNode() { return this._rlb_r.length ? this._rlb_r[0].endContainer : null; } get focusOffset() { return this._rlb_r.length ? this._rlb_r[0].endOffset : 0; }
  getRangeAt(i) { return this._rlb_r[i] || fail('IndexSizeError'); }
  addRange(r) { this._rlb_r[0] = r; } removeAllRanges() { this._rlb_r.length = 0; } empty() { this.removeAllRanges(); } removeRange() { this.removeAllRanges(); }
  collapse(n, o = 0) { this.removeAllRanges(); if (n) { const r = new Range(); r.setStart(n, o); r.setEnd(n, o); this._rlb_r[0] = r; } }
  collapseToEnd() { if (this._rlb_r[0]) this._rlb_r[0].collapse(false); } collapseToStart() { if (this._rlb_r[0]) this._rlb_r[0].collapse(true); }
  selectAllChildren(n) { const r = new Range(); r.selectNodeContents(n); this._rlb_r[0] = r; }
  setBaseAndExtent(a, b, c, d) { const r = new Range(); r.setStart(a, b); r.setEnd(c, d); this._rlb_r[0] = r; }
  extend(n, o) { if (this._rlb_r[0]) this._rlb_r[0].setEnd(n, o); } containsNode() { return false; } deleteFromDocument() {} modify() {}
  toString() { return N.selected() || (this._rlb_r[0] ? this._rlb_r[0].toString() : ''); }
}
const selection = new Selection();

// ---- Observers

const observers = new Set();
let scheduled = false;
const record = (id, type, more) => {
  const wrapList = (l) => list(NodeList.prototype, l || []);
  for (const o of observers) for (const [target, opt] of o._rlb_targets) {
    if (!opt[type]) continue;
    if (target !== id && !(opt.subtree && N.inside(id, target))) continue;
    if (type === 'attributes' && opt.attributeFilter && !opt.attributeFilter.includes(more.attributeName)) continue;
    const keep = type === 'attributes' ? opt.attributeOldValue : opt.characterDataOldValue;
    o._rlb_records.push({ type, target: wrap(id), addedNodes: wrapList(more.addedNodes), removedNodes: wrapList(more.removedNodes), previousSibling: wrap(more.previousSibling ?? -1), nextSibling: wrap(more.nextSibling ?? -1), attributeName: more.attributeName ?? null, attributeNamespace: null, oldValue: keep ? more.oldValue ?? null : null });
    if (!scheduled) {
      scheduled = true;
      queueMicrotask(() => { scheduled = false; for (const x of [...observers]) { const r = x.takeRecords(); if (r.length) guarded(x._rlb_f, x, [r, x]); } });
    }
    break;
  }
};
class MutationObserver {
  constructor(f) { if (typeof f !== 'function') throw new TypeError('MutationObserver: a function is required'); def(this, '_rlb_f', f); def(this, '_rlb_targets', new Map()); def(this, '_rlb_records', []); }
  observe(n, o = {}) {
    o = { ...o };
    if (o.attributes === undefined && (o.attributeFilter || o.attributeOldValue)) o.attributes = true;
    if (o.characterData === undefined && o.characterDataOldValue) o.characterData = true;
    if (!o.childList && !o.attributes && !o.characterData) throw new TypeError('MutationObserver: nothing to observe');
    this._rlb_targets.set(idOf(n), o); observers.add(this);
  }
  disconnect() { this._rlb_targets.clear(); this._rlb_records.length = 0; observers.delete(this); }
  takeRecords() { return this._rlb_records.splice(0); }
}
// Told after each layout or scroll.
const watchers = new Set();
class IntersectionObserver {
  constructor(f, o = {}) { def(this, '_rlb_f', f); def(this, '_rlb_t', new Map()); this.root = o.root || null; this.rootMargin = o.rootMargin || '0px'; this.thresholds = [].concat(o.threshold ?? 0); }
  observe(e) { this._rlb_t.set(e, -1); watchers.add(this); N.watch(true); }
  unobserve(e) { this._rlb_t.delete(e); }
  disconnect() { this._rlb_t.clear(); watchers.delete(this); }
  takeRecords() { return []; }
  _rlb_check() {
    const out = [], m = this.rootMargin.trim().split(/\s+/), side = (i, size) => { const v = m[i] ?? m[i - 2] ?? m[0]; return v.endsWith('%') ? (parseFloat(v) / 100) * size : parseFloat(v) || 0; };
    const r = this.root instanceof Element ? this.root.getBoundingClientRect() : new DOMRect(0, 0, global.innerWidth, global.innerHeight);
    const top = r.top - side(0, r.height), right = r.right + side(1, r.width), bottom = r.bottom + side(2, r.height), left = r.left - side(3, r.width);
    for (const [e, old] of this._rlb_t) {
      const b = e.isConnected ? e.getBoundingClientRect() : new DOMRect();
      const w = Math.min(b.right, right) - Math.max(b.left, left), h = Math.min(b.bottom, bottom) - Math.max(b.top, top);
      const seen = w >= 0 && h >= 0 && e.isConnected && N.placed(e[I]), area = b.width * b.height;
      const ratio = seen ? (area ? (w * h) / area : 1) : 0;
      const step = seen ? 1 + this.thresholds.filter((t) => ratio >= t).length : 0;
      if (step === old) continue;
      this._rlb_t.set(e, step);
      const inside = seen && ratio >= Math.min(...this.thresholds);
      out.push({ target: e, isIntersecting: inside, intersectionRatio: ratio, boundingClientRect: b, intersectionRect: seen ? new DOMRect(Math.max(b.left, left), Math.max(b.top, top), w, h) : new DOMRect(), rootBounds: new DOMRect(left, top, right - left, bottom - top), time: N.now() });
    }
    if (out.length) guarded(this._rlb_f, this, [out, this]);
  }
}
class ResizeObserver {
  constructor(f) { def(this, '_rlb_f', f); def(this, '_rlb_t', new Map()); }
  observe(e) { this._rlb_t.set(e, ''); watchers.add(this); N.watch(true); }
  unobserve(e) { this._rlb_t.delete(e); }
  disconnect() { this._rlb_t.clear(); watchers.delete(this); }
  _rlb_check() {
    const out = [];
    for (const [e, old] of this._rlb_t) {
      const r = e.getBoundingClientRect(), now = r.width + 'x' + r.height;
      if (now === old) continue;
      this._rlb_t.set(e, now);
      const s = [{ inlineSize: r.width, blockSize: r.height }];
      out.push({ target: e, contentRect: new DOMRect(0, 0, r.width, r.height), borderBoxSize: s, contentBoxSize: s, devicePixelContentBoxSize: s });
    }
    if (out.length) guarded(this._rlb_f, this, [out, this]);
  }
}
class PerformanceObserver { constructor() {} observe() {} disconnect() {} takeRecords() { return []; } }
PerformanceObserver.supportedEntryTypes = [];

// ---- Timers

const timers = new Map();
const timer = (repeat) => (f, ms, ...args) => {
  const id = N.timer(Math.max(+ms || 0, 0), repeat);
  timers.set(id, { f: typeof f === 'function' ? f : () => (0, eval)(String(f)), args, repeat });
  return id;
};
const setTimeout = timer(false), setInterval = timer(true);
const clearTimeout = (id) => { if (timers.delete(id)) N.clearTimer(id); };
const frames = new Map();
let frame = 0, frameTimer = 0;
const requestAnimationFrame = (f) => {
  frames.set(++frame, f);
  if (!frameTimer) frameTimer = setTimeout(() => {
    frameTimer = 0;
    const now = N.now(), all = [...frames.values()];
    frames.clear();
    for (const g of all) guarded(g, global, [now]);
  }, 16);
  return frame;
};
const cancelAnimationFrame = (id) => { frames.delete(id); };
const idle = (f) => setTimeout(() => f({ didTimeout: false, timeRemaining: () => 20 }), 1);
const queueMicrotask = (f) => { Promise.resolve().then(() => guarded(f, undefined, [])); };

// ---- URL

const pairs = (s) => s.replace(/^\?/, '').split('&').filter(Boolean).map((p) => { const i = p.indexOf('='); return (i < 0 ? [p, ''] : [p.slice(0, i), p.slice(i + 1)]).map((x) => N.unescape(x)); });
const encode = (s) => encodeURIComponent(s).replace(/%20/g, '+').replace(/[!'()~]/g, (c) => '%' + c.charCodeAt(0).toString(16).toUpperCase());
class URLSearchParams {
  constructor(init = '') {
    def(this, '_rlb_l', []); def(this, '_rlb_u', null);
    if (typeof init === 'string') this._rlb_l = pairs(init);
    else if (init && typeof init[Symbol.iterator] === 'function') this._rlb_l = [...init].map(([a, b]) => [String(a), String(b)]);
    else if (init) this._rlb_l = Object.entries(init).map(([a, b]) => [a, String(b)]);
  }
  _rlb_did() { if (this._rlb_u) this._rlb_u._rlb_set('search', this.toString()); }
  append(n, v) { this._rlb_l.push([String(n), String(v)]); this._rlb_did(); }
  delete(n, v) { this._rlb_l = this._rlb_l.filter((p) => p[0] !== n || (v !== undefined && p[1] !== v)); this._rlb_did(); }
  get(n) { const p = this._rlb_l.find((x) => x[0] === String(n)); return p ? p[1] : null; }
  getAll(n) { return this._rlb_l.filter((p) => p[0] === n).map((p) => p[1]); }
  has(n, v) { return this._rlb_l.some((p) => p[0] === n && (v === undefined || p[1] === v)); }
  set(n, v) { n = String(n); const i = this._rlb_l.findIndex((p) => p[0] === n); if (i < 0) this._rlb_l.push([n, String(v)]); else { this._rlb_l[i] = [n, String(v)]; this._rlb_l = this._rlb_l.filter((p, j) => p[0] !== n || j === i); } this._rlb_did(); }
  sort() { this._rlb_l.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)); this._rlb_did(); }
  get size() { return this._rlb_l.length; }
  forEach(f, self) { for (const [n, v] of [...this._rlb_l]) f.call(self, v, n, this); }
  keys() { return this._rlb_l.map((p) => p[0])[Symbol.iterator](); } values() { return this._rlb_l.map((p) => p[1])[Symbol.iterator](); }
  entries() { return this._rlb_l.map((p) => [...p])[Symbol.iterator](); } [Symbol.iterator]() { return this.entries(); }
  toString() { return this._rlb_l.map(([n, v]) => encode(n) + '=' + encode(v)).join('&'); }
}
const PARTS = ['href', 'protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin'];
class URL {
  constructor(u, base) { const p = N.url(String(u), base === undefined ? '' : String(base)); if (!p) throw new TypeError(`Invalid URL: ${u}`); def(this, '_rlb_p', p); }
  _rlb_set(k, v) { const p = N.setUrl(this._rlb_p[0], k, String(v)); if (p) { this._rlb_p = p; } }
  get searchParams() { if (!this._rlb_q) { def(this, '_rlb_q', new URLSearchParams(this.search)); this._rlb_q._rlb_u = this; } return this._rlb_q; }
  toString() { return this._rlb_p[0]; } toJSON() { return this._rlb_p[0]; }
  static canParse(u, b) { return !!N.url(String(u), b === undefined ? '' : String(b)); }
  static parse(u, b) { try { return new URL(u, b); } catch { return null; } }
  static createObjectURL(b) { const id = `blob:${location.origin}/${crypto.randomUUID()}`; blobs.set(id, b); return id; }
  static revokeObjectURL(u) { blobs.delete(u); }
}
PARTS.forEach((k, i) => Object.defineProperty(URL.prototype, k, { configurable: true, enumerable: true, get() { return this._rlb_p[i]; }, set: k === 'origin' ? undefined : function (v) { this._rlb_set(k, v); if (this._rlb_q && (k === 'search' || k === 'href')) { this._rlb_q._rlb_l = pairs(this.search); } } }));
const blobs = new Map();

class Location {
  assign(u) { N.navigate(String(u), false); } replace(u) { N.navigate(String(u), true); } reload() { N.reload(); }
  toString() { return N.address(); } valueOf() { return this; }
  get ancestorOrigins() { return []; }
}
PARTS.forEach((k, i) => Object.defineProperty(Location.prototype, k, { configurable: true, enumerable: true, get() { return i === 0 ? N.address() : N.url(N.address(), '')?.[i] ?? ''; }, set: k === 'origin' ? undefined : function (v) { if (k === 'href') N.navigate(String(v), false); else { const p = N.setUrl(N.address(), k, String(v)); if (p) N.navigate(p[0], false); } } }));
const location = new Location();
class History {
  get length() { return N.historyLength(); } get state() { const s = N.state(); return s ? JSON.parse(s) : null; }
  get scrollRestoration() { return 'auto'; } set scrollRestoration(_) {}
  pushState(s, _, u) { this._rlb_put(s, u, false); } replaceState(s, _, u) { this._rlb_put(s, u, true); }
  _rlb_put(s, u, replace) { let text = 'null'; try { text = JSON.stringify(s === undefined ? null : s) ?? 'null'; } catch { fail('DataCloneError', 'The state could not be cloned.'); } if (!N.pushState(u === undefined || u === null ? '' : String(u), text, replace)) fail('SecurityError', 'A history state object with that URL cannot be created in this document.'); }
  back() { N.go(-1); } forward() { N.go(1); } go(n = 0) { N.go(n | 0); }
}
const history = new History();

// ---- Bytes and text

class TextEncoder { get encoding() { return 'utf-8'; } encode(s = '') { return new Uint8Array(N.encode(String(s))); } encodeInto(s, a) { const b = this.encode(s).subarray(0, a.length); a.set(b); return { read: s.length, written: b.length }; } }
const bytesOf = (b) => (b instanceof ArrayBuffer ? new Uint8Array(b) : ArrayBuffer.isView(b) ? new Uint8Array(b.buffer, b.byteOffset, b.byteLength) : new Uint8Array(0));
const exact = (b) => { const u = bytesOf(b); return u.byteLength === u.buffer.byteLength ? u.buffer : u.slice().buffer; };
class TextDecoder { constructor(label = 'utf-8') { this.encoding = String(label).toLowerCase(); this.fatal = false; this.ignoreBOM = false; } decode(b) { return b === undefined ? '' : N.decode(exact(b), this.encoding); } }
const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
const btoa = (s) => { s = String(s); let out = ''; for (let i = 0; i < s.length; i += 3) { const [a, b, c] = [s.charCodeAt(i), s.charCodeAt(i + 1), s.charCodeAt(i + 2)]; if (a > 255 || b > 255 || c > 255) fail('InvalidCharacterError', 'The string contains characters outside of the Latin1 range.'); out += B64[a >> 2] + B64[((a & 3) << 4) | (b >> 4)] + (i + 1 < s.length ? B64[((b & 15) << 2) | (c >> 6)] : '=') + (i + 2 < s.length ? B64[c & 63] : '='); } return out; };
const atob = (s) => { s = String(s).replace(/[\t\n\f\r ]/g, '').replace(/={1,2}$/, ''); if (/[^A-Za-z0-9+/]/.test(s) || s.length % 4 === 1) fail('InvalidCharacterError', 'The string is not correctly encoded.'); let out = '', bits = 0, n = 0; for (const c of s) { bits = (bits << 6) | B64.indexOf(c); n += 6; if (n >= 8) { n -= 8; out += String.fromCharCode((bits >> n) & 255); } } return out; };
class Blob {
  constructor(parts = [], o = {}) {
    const all = [...parts].map((p) => (p instanceof Blob ? p._rlb_b : p instanceof ArrayBuffer || ArrayBuffer.isView(p) ? bytesOf(p) : new Uint8Array(N.encode(String(p)))));
    const b = new Uint8Array(all.reduce((n, p) => n + p.length, 0)); let at = 0;
    for (const p of all) { b.set(p, at); at += p.length; }
    def(this, '_rlb_b', b); this.type = String(o.type || '').toLowerCase();
  }
  get size() { return this._rlb_b.length; }
  arrayBuffer() { return Promise.resolve(this._rlb_b.slice().buffer); } bytes() { return Promise.resolve(this._rlb_b.slice()); } text() { return Promise.resolve(new TextDecoder().decode(this._rlb_b)); }
  slice(a, b, type = '') { return new Blob([this._rlb_b.slice(a, b)], { type }); }
}
class File extends Blob { constructor(parts, name, o = {}) { super(parts, o); this.name = String(name); this.lastModified = o.lastModified ?? Date.now(); } }
class FileReader extends EventTarget {
  constructor() { super(); this.readyState = 0; this.result = null; this.error = null; }
  _rlb_read(b, f) { this.readyState = 1; setTimeout(() => { this.result = f(b); this.readyState = 2; for (const t of ['load', 'loadend']) dispatch(this, new ProgressEvent(t)); }, 0); }
  readAsText(b) { this._rlb_read(b, (x) => new TextDecoder().decode(x._rlb_b)); } readAsArrayBuffer(b) { this._rlb_read(b, (x) => x._rlb_b.slice().buffer); }
  readAsDataURL(b) { this._rlb_read(b, (x) => `data:${x.type || 'application/octet-stream'};base64,${btoa(latin(x._rlb_b))}`); } readAsBinaryString(b) { this._rlb_read(b, (x) => latin(x._rlb_b)); } abort() {}
}
const latin = (b) => { let s = ''; for (let i = 0; i < b.length; i += 4096) s += String.fromCharCode(...b.subarray(i, i + 4096)); return s; };
onHandlers(FileReader.prototype, 'load loadend error progress loadstart abort');
class FormData {
  constructor(form, by) { def(this, '_rlb_l', []); if (form) for (const [n, v] of N.formEntries(form[I], by ? by[I] : -1)) this._rlb_l.push([n, v]); }
  append(n, v, name) { this._rlb_l.push([String(n), v instanceof Blob ? (v instanceof File && !name ? v : new File([v], name || 'blob', { type: v.type })) : String(v)]); }
  set(n, v, name) { const i = this._rlb_l.findIndex((p) => p[0] === n); this.delete(n); this.append(n, v, name); if (i >= 0 && i < this._rlb_l.length) this._rlb_l.splice(i, 0, this._rlb_l.pop()); }
  delete(n) { this._rlb_l = this._rlb_l.filter((p) => p[0] !== n); }
  get(n) { const p = this._rlb_l.find((x) => x[0] === n); return p ? p[1] : null; } getAll(n) { return this._rlb_l.filter((p) => p[0] === n).map((p) => p[1]); } has(n) { return this._rlb_l.some((p) => p[0] === n); }
  forEach(f, self) { for (const [n, v] of this._rlb_l) f.call(self, v, n, this); }
  keys() { return this._rlb_l.map((p) => p[0])[Symbol.iterator](); } values() { return this._rlb_l.map((p) => p[1])[Symbol.iterator](); } entries() { return this._rlb_l[Symbol.iterator](); } [Symbol.iterator]() { return this.entries(); }
}

// ---- Requests

class AbortSignal extends EventTarget {
  constructor() { super(); this.aborted = false; this.reason = undefined; }
  throwIfAborted() { if (this.aborted) throw this.reason; }
  _rlb_abort(r) { if (this.aborted) return; this.aborted = true; this.reason = r === undefined ? new DOMException('The operation was aborted.', 'AbortError') : r; dispatch(this, new Event('abort')); }
  static abort(r) { const s = new AbortSignal(); s._rlb_abort(r); return s; }
  static timeout(ms) { const s = new AbortSignal(); setTimeout(() => s._rlb_abort(new DOMException('The operation timed out.', 'TimeoutError')), ms); return s; }
  static any(l) { const s = new AbortSignal(); for (const x of l) { if (x.aborted) { s._rlb_abort(x.reason); break; } x.addEventListener('abort', () => s._rlb_abort(x.reason)); } return s; }
}
onHandlers(AbortSignal.prototype, 'abort');
class AbortController { constructor() { this.signal = new AbortSignal(); } abort(r) { this.signal._rlb_abort(r); } }
class Headers {
  constructor(init) { def(this, '_rlb_l', new Map()); if (init) for (const [n, v] of init instanceof Headers || Array.isArray(init) || init[Symbol.iterator] ? init : Object.entries(init)) this.append(n, v); }
  _rlb_n(n) { n = String(n).toLowerCase(); if (!/^[!#$%&'*+.^_`|~0-9a-z-]+$/.test(n)) throw new TypeError(`Invalid header name: ${n}`); return n; }
  _rlb_v(v) { v = String(v).trim(); if (/[\r\n\0]/.test(v)) throw new TypeError('Invalid header value'); return v; }
  append(n, v) { n = this._rlb_n(n); const o = this._rlb_l.get(n); v = this._rlb_v(v); this._rlb_l.set(n, o === undefined ? v : `${o}, ${v}`); }
  set(n, v) { this._rlb_l.set(this._rlb_n(n), this._rlb_v(v)); } get(n) { return this._rlb_l.get(this._rlb_n(n)) ?? null; } has(n) { return this._rlb_l.has(this._rlb_n(n)); } delete(n) { this._rlb_l.delete(this._rlb_n(n)); }
  getSetCookie() { return []; }
  forEach(f, self) { for (const [n, v] of this) f.call(self, v, n, this); }
  entries() { return [...this._rlb_l].sort((a, b) => (a[0] < b[0] ? -1 : 1))[Symbol.iterator](); } keys() { return [...this.entries()].map((p) => p[0])[Symbol.iterator](); } values() { return [...this.entries()].map((p) => p[1])[Symbol.iterator](); } [Symbol.iterator]() { return this.entries(); }
}
// A body as [bytes or text, content type].
const bodyOf = (b) => {
  if (b === null || b === undefined) return [null, null];
  if (b instanceof URLSearchParams) return [b.toString(), 'application/x-www-form-urlencoded;charset=UTF-8'];
  if (b instanceof Blob) return [b._rlb_b.slice().buffer, b.type || null];
  if (b instanceof ArrayBuffer || ArrayBuffer.isView(b)) return [exact(b), null];
  if (b instanceof FormData) {
    const mark = '----LiteFormBoundary' + crypto.randomUUID().replace(/-/g, ''), q = (s) => String(s).replace(/\r?\n/g, '%0D%0A').replace(/"/g, '%22'), parts = [];
    for (const [n, v] of b) if (v instanceof File) parts.push(`--${mark}\r\nContent-Disposition: form-data; name="${q(n)}"; filename="${q(v.name)}"\r\nContent-Type: ${v.type || 'application/octet-stream'}\r\n\r\n`, v, '\r\n'); else parts.push(`--${mark}\r\nContent-Disposition: form-data; name="${q(n)}"\r\n\r\n${v}\r\n`);
    return [new Blob([...parts, `--${mark}--\r\n`])._rlb_b.buffer, `multipart/form-data; boundary=${mark}`];
  }
  if (b instanceof ReadableStream) return [exact(b._rlb_all()), null];
  return [String(b), 'text/plain;charset=UTF-8'];
};
class ReadableStream {
  constructor(source) { def(this, '_rlb_q', []); def(this, '_rlb_done', false); def(this, '_rlb_wait', []); this.locked = false; const s = this; def(this, '_rlb_c', { enqueue(x) { s._rlb_q.push(x); s._rlb_go(); }, close() { s._rlb_done = true; s._rlb_go(); }, error(e) { s._rlb_error = e; s._rlb_go(); }, desiredSize: 1 }); def(this, '_rlb_s', source || {}); if (this._rlb_s.start) this._rlb_s.start(this._rlb_c); }
  _rlb_go() { while (this._rlb_wait.length && (this._rlb_q.length || this._rlb_done || this._rlb_error)) { const w = this._rlb_wait.shift(); if (this._rlb_error) w[1](this._rlb_error); else if (this._rlb_q.length) w[0]({ value: this._rlb_q.shift(), done: false }); else w[0]({ value: undefined, done: true }); } }
  _rlb_all() { let out = new Uint8Array(0); for (const x of this._rlb_q.splice(0)) { const b = typeof x === 'string' ? new TextEncoder().encode(x) : bytesOf(x), n = new Uint8Array(out.length + b.length); n.set(out); n.set(b, out.length); out = n; } return out; }
  getReader() { this.locked = true; const s = this; return { read: () => new Promise((a, b) => { s._rlb_wait.push([a, b]); if (!s._rlb_q.length && !s._rlb_done && s._rlb_s.pull) s._rlb_s.pull(s._rlb_c); s._rlb_go(); }), cancel: () => { s._rlb_done = true; return Promise.resolve(); }, releaseLock() { s.locked = false; }, closed: Promise.resolve() }; }
  cancel() { this._rlb_done = true; return Promise.resolve(); }
  pipeThrough(t) { const r = this.getReader(), w = t.writable && t.writable.getWriter && t.writable.getWriter(); (async () => { for (;;) { const { value, done } = await r.read(); if (done) { if (w) w.close(); break; } if (w) w.write(value); } })(); return t.readable; }
  async *[Symbol.asyncIterator]() { const r = this.getReader(); for (;;) { const { value, done } = await r.read(); if (done) return; yield value; } }
}
class WritableStream { constructor(s = {}) { def(this, '_rlb_s', s); } getWriter() { const s = this._rlb_s; return { write: (x) => Promise.resolve(s.write && s.write(x)), close: () => Promise.resolve(s.close && s.close()), abort: () => Promise.resolve(), releaseLock: noop, ready: Promise.resolve(), closed: Promise.resolve() }; } }
class TransformStream { constructor(t = {}) { let c; this.readable = new ReadableStream({ start(x) { c = x; } }); const o = { enqueue: (x) => c.enqueue(x), terminate: () => c.close() }; this.writable = new WritableStream({ write: (x) => (t.transform ? t.transform(x, o) : c.enqueue(x)), close: () => { if (t.flush) t.flush(o); c.close(); } }); } }
class TextDecoderStream extends TransformStream { constructor() { super({ transform: (x, c) => c.enqueue(new TextDecoder().decode(x)) }); } }
class Body {
  _rlb_init(b) { const [data, type] = bodyOf(b); def(this, '_rlb_data', data); this.bodyUsed = false; return type; }
  _rlb_take() { if (this.bodyUsed) return Promise.reject(new TypeError('Body has already been consumed.')); if (this._rlb_data !== null) this.bodyUsed = true; return Promise.resolve(this._rlb_data); }
  text() { return this._rlb_take().then((d) => (d === null ? '' : typeof d === 'string' ? d : N.decode(d, 'utf-8'))); }
  json() { return this.text().then((t) => JSON.parse(t)); }
  arrayBuffer() { return this._rlb_take().then((d) => (d === null ? new ArrayBuffer(0) : typeof d === 'string' ? new TextEncoder().encode(d).buffer : d)); }
  bytes() { return this.arrayBuffer().then((b) => new Uint8Array(b)); }
  blob() { const type = this.headers.get('content-type') || ''; return this.arrayBuffer().then((b) => new Blob([b], { type })); }
  formData() { return this.text().then((t) => { const f = new FormData(); for (const [n, v] of pairs(t)) f.append(n, v); return f; }); }
  get body() { if (this._rlb_data === null) return null; const d = this._rlb_data; return this._rlb_stream || (def(this, '_rlb_stream', new ReadableStream({ start(c) { c.enqueue(typeof d === 'string' ? new TextEncoder().encode(d) : new Uint8Array(d)); c.close(); } })), this._rlb_stream); }
}
class Request extends Body {
  constructor(input, o = {}) {
    super();
    const from = input instanceof Request ? input : null;
    this.url = from ? from.url : N.resolveAny(String(input));
    if (!this.url) throw new TypeError(`Failed to parse URL from ${input}`);
    const m = String(o.method || (from ? from.method : 'GET'));
    this.method = /^(get|head|post|put|delete|options|patch)$/i.test(m) ? m.toUpperCase() : m;
    this.headers = new Headers(o.headers || (from ? from.headers : undefined));
    for (const k of ['mode', 'credentials', 'cache', 'redirect', 'referrer', 'integrity']) this[k] = o[k] ?? (from ? from[k] : { mode: 'cors', credentials: 'same-origin', cache: 'default', redirect: 'follow', referrer: 'about:client', integrity: '' }[k]);
    this.signal = o.signal || (from ? from.signal : null) || new AbortSignal();
    const b = o.body ?? (from ? from._rlb_data : null);
    if (b !== null && b !== undefined && /^(GET|HEAD)$/.test(this.method)) throw new TypeError('Request with GET/HEAD method cannot have body.');
    const type = this._rlb_init(b);
    if (type && !this.headers.has('content-type') && !(from && o.body === undefined)) this.headers.set('content-type', type);
  }
  clone() { return new Request(this); }
}
class Response extends Body {
  constructor(b = null, o = {}) { super(); this.status = o.status ?? 200; this.statusText = o.statusText ?? ''; this.headers = new Headers(o.headers); this.type = 'default'; this.url = ''; this.redirected = false; const t = this._rlb_init(b); if (t && !this.headers.has('content-type')) this.headers.set('content-type', t); }
  get ok() { return this.status >= 200 && this.status < 300; }
  clone() { const r = new Response(this._rlb_data, this); for (const k of ['url', 'type', 'redirected']) r[k] = this[k]; return r; }
  static json(d, o = {}) { const r = new Response(JSON.stringify(d), o); r.headers.set('content-type', 'application/json'); return r; }
  static error() { const r = new Response(null, { status: 200 }); r.status = 0; r.type = 'error'; return r; }
  static redirect(u, s = 302) { return new Response(null, { status: s, headers: { location: u } }); }
}
const STATUS = { 200: 'OK', 201: 'Created', 204: 'No Content', 304: 'Not Modified', 400: 'Bad Request', 401: 'Unauthorized', 403: 'Forbidden', 404: 'Not Found', 500: 'Internal Server Error' };
const pending = new Map();
let requests = 0;
// done(status, url, headers, bytes) or failed(message)
const send = (q, done, failed) => {
  if (q.url.startsWith('blob:')) { const b = blobs.get(q.url); return setTimeout(() => (b ? done(200, q.url, [['content-type', b.type]], b._rlb_b.slice().buffer) : failed('blob not found')), 0), 0; }
  const id = ++requests;
  pending.set(id, [done, failed]);
  N.fetch(id, q.method, q.url, [...q.headers].flat(), q._rlb_data, q.credentials, q.mode);
  return id;
};
const fetch = (input, o) => new Promise((ok, no) => {
  const q = new Request(input, o);
  if (q.signal.aborted) return no(q.signal.reason);
  const id = send(q, (status, url, headers, bytes) => {
    const r = new Response(/^(204|304)$/.test(status) ? null : bytes, { status, statusText: STATUS[status] || '', headers });
    r.url = url; r.type = 'basic'; r.redirected = url !== q.url.replace(/#.*/, '');
    ok(r);
  }, (m) => no(new TypeError('Failed to fetch: ' + m)));
  q.signal.addEventListener('abort', () => { pending.delete(id); no(q.signal.reason); });
});
class XMLHttpRequestEventTarget extends EventTarget {}
onHandlers(XMLHttpRequestEventTarget.prototype, 'loadstart progress abort error load timeout loadend');
class XMLHttpRequest extends XMLHttpRequestEventTarget {
  constructor() { super(); this.readyState = 0; this.status = 0; this.statusText = ''; this.responseURL = ''; this.responseType = ''; this.timeout = 0; this.withCredentials = false; this.upload = new XMLHttpRequestEventTarget(); def(this, '_rlb_h', new Headers()); def(this, '_rlb_r', new Headers()); def(this, '_rlb_b', null); }
  open(m, u, async = true) { this._rlb_m = String(m).toUpperCase(); this._rlb_u = N.resolveAny(String(u)); if (!this._rlb_u) fail('SyntaxError', `Invalid URL ${u}`); def(this, '_rlb_async', async !== false); this._rlb_h = new Headers(); this._rlb_b = null; this.status = 0; this._rlb_state(1); }
  setRequestHeader(n, v) { if (this.readyState !== 1) fail('InvalidStateError'); this._rlb_h.append(n, v); }
  overrideMimeType() {}
  _rlb_state(n) { this.readyState = n; dispatch(this, new Event('readystatechange')); }
  send(b) {
    if (this.readyState !== 1) fail('InvalidStateError');
    const [data, type] = /^(GET|HEAD)$/.test(this._rlb_m) ? [null, null] : bodyOf(b);
    if (type && !this._rlb_h.has('content-type')) this._rlb_h.set('content-type', type);
    const q = { method: this._rlb_m, url: this._rlb_u, headers: this._rlb_h, _rlb_data: data, credentials: this.withCredentials ? 'include' : 'same-origin', mode: 'cors' };
    const end = (t, n = 0) => { for (const x of [t, 'loadend']) dispatch(this, new ProgressEvent(x, { loaded: n, total: n, lengthComputable: n > 0 })); };
    const done = (status, url, headers, bytes) => {
      clearTimeout(this._rlb_t);
      this.status = status; this.statusText = STATUS[status] || ''; this.responseURL = url; this._rlb_r = new Headers(headers); this._rlb_b = bytes;
      this._rlb_state(2); this._rlb_state(3); dispatch(this, new ProgressEvent('progress', { loaded: bytes.byteLength, total: bytes.byteLength })); this._rlb_state(4); end('load', bytes.byteLength);
    };
    const failed = (t) => { clearTimeout(this._rlb_t); this.status = 0; this._rlb_state(4); end(t); };
    if (!this._rlb_async) { const r = N.fetchNow(q.method, q.url, [...q.headers].flat(), data, q.credentials, q.mode); if (!r) { this.readyState = 4; fail('NetworkError', 'Failed to load ' + q.url); } this.status = r[0]; this.statusText = STATUS[r[0]] || ''; this.responseURL = r[1]; this._rlb_r = new Headers(r[2]); this._rlb_b = r[3]; this._rlb_state(4); return end('load'); }
    dispatch(this, new ProgressEvent('loadstart'));
    this._rlb_id = send(q, done, () => failed('error'));
    if (this.timeout > 0) this._rlb_t = setTimeout(() => { pending.delete(this._rlb_id); failed('timeout'); }, this.timeout);
  }
  abort() { if (pending.delete(this._rlb_id)) { this.readyState = 4; this.status = 0; dispatch(this, new Event('readystatechange')); dispatch(this, new ProgressEvent('abort')); dispatch(this, new ProgressEvent('loadend')); } this.readyState = 0; }
  getResponseHeader(n) { return this._rlb_r.get(n); }
  getAllResponseHeaders() { return [...this._rlb_r].map(([n, v]) => `${n}: ${v}\r\n`).join(''); }
  get responseText() { if (this.responseType && this.responseType !== 'text') fail('InvalidStateError'); return this._rlb_b ? this._rlb_text ?? (this._rlb_text = N.decode(this._rlb_b, (/charset=([^;]+)/i.exec(this._rlb_r.get('content-type')) || [0, 'utf-8'])[1])) : ''; }
  set _rlb_text(v) { def(this, '_rlb_textv', v); } get _rlb_text() { return this.readyState === 4 ? this._rlb_textv : undefined; }
  get responseXML() { return this._rlb_b ? parseHtml(this.responseText) : null; }
  get response() {
    switch (this.responseType) {
      case '': case 'text': return this._rlb_b ? this.responseText : '';
      case 'json': try { return this._rlb_b ? this._rlb_json ?? def(this, '_rlb_json', JSON.parse(N.decode(this._rlb_b, 'utf-8')))._rlb_json : null; } catch { return null; }
      case 'arraybuffer': return this._rlb_b;
      case 'blob': return this._rlb_b && new Blob([this._rlb_b], { type: this._rlb_r.get('content-type') || '' });
      case 'document': return this._rlb_b && parseHtml(N.decode(this._rlb_b, 'utf-8'));
    }
    return null;
  }
}
onHandlers(XMLHttpRequest.prototype, 'readystatechange');
for (const c of [XMLHttpRequest, XMLHttpRequest.prototype]) Object.assign(c, { UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 });
// Not supported: they fail as they do without a network.
class WebSocket extends EventTarget { constructor(u) { super(); this.url = String(u); this.readyState = 0; this.bufferedAmount = 0; this.protocol = ''; this.binaryType = 'blob'; setTimeout(() => { this.readyState = 3; dispatch(this, new Event('error')); dispatch(this, new global.CloseEvent('close', { code: 1006 })); }, 0); } send() { fail('InvalidStateError'); } close() { this.readyState = 3; } }
Object.assign(WebSocket, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
onHandlers(WebSocket.prototype, 'open message error close');
class EventSource extends EventTarget { constructor(u) { super(); this.url = String(u); this.readyState = 2; setTimeout(() => dispatch(this, new Event('error')), 0); } close() {} }
onHandlers(EventSource.prototype, 'open message error');

// ---- Window

const storage = (kind) => new Proxy(Object.create(Storage.prototype, { _rlb_k: { value: kind, configurable: true } }), {
  get: (t, k) => (typeof k === 'symbol' || k in Storage.prototype || k === '_rlb_k' ? t[k] : N.storage(kind, 'get', k, '') ?? undefined),
  set: (t, k, v) => { t.setItem(k, v); return true; },
  has: (t, k) => k in Storage.prototype || N.storage(kind, 'get', String(k), '') !== null,
  deleteProperty: (t, k) => { t.removeItem(k); return true; },
  ownKeys: () => N.storage(kind, 'keys', '', ''),
  getOwnPropertyDescriptor: (t, k) => { const v = typeof k === 'string' ? N.storage(kind, 'get', k, '') : null; return v === null ? undefined : { value: v, writable: true, enumerable: true, configurable: true }; },
});
class Storage {
  getItem(k) { return N.storage(this._rlb_k, 'get', String(k), ''); }
  setItem(k, v) { if (!N.storage(this._rlb_k, 'set', String(k), String(v))) fail('QuotaExceededError', 'The quota has been exceeded.'); }
  removeItem(k) { N.storage(this._rlb_k, 'remove', String(k), ''); } clear() { N.storage(this._rlb_k, 'clear', '', ''); }
  key(i) { return N.storage(this._rlb_k, 'keys', '', '')[i] ?? null; } get length() { return N.storage(this._rlb_k, 'keys', '', '').length; }
}
const localStorage = storage('local'), sessionStorage = storage('session');
const CSS = {
  escape(s) { return String(s).replace(/[\0-\x1f\x7f]|^-?\d|^-$|[^\w\u0080-\uffff-]/g, (c, i) => (c === '\0' ? '\ufffd' : /[\0-\x1f\x7f]/.test(c) || /\d/.test(c) ? (c.length > 1 ? '-' : '') + '\\' + c.slice(-1).charCodeAt(0).toString(16) + ' ' : '\\' + c)); },
  supports(a, b) { return b === undefined ? N.supportsCondition(String(a)) : N.supports(String(a)); }, px: (v) => v + 'px', registerProperty: noop,
};
class MediaQueryList extends EventTarget {
  constructor(q) { super(); this.media = q; def(this, '_rlb_last', this.matches); }
  get matches() { return N.media(this.media); }
  addListener(f) { this.addEventListener('change', f); } removeListener(f) { this.removeEventListener('change', f); }
  _rlb_check() { const m = this.matches; if (m !== this._rlb_last) { this._rlb_last = m; dispatch(this, new global.MediaQueryListEvent('change', { media: this.media, matches: m })); } }
}
onHandlers(MediaQueryList.prototype, 'change');
const queries = [];
const matchMedia = (q) => { const m = new MediaQueryList(String(q)); queries.push(m); return m; };
const crypto = {
  getRandomValues(a) { const b = new Uint8Array(N.random(a.byteLength)); new Uint8Array(a.buffer, a.byteOffset, a.byteLength).set(b); return a; },
  randomUUID() { const b = [...new Uint8Array(N.random(16))]; b[6] = (b[6] & 15) | 64; b[8] = (b[8] & 63) | 128; const h = b.map((x) => x.toString(16).padStart(2, '0')).join(''); return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`; },
  subtle: { digest: (a, d) => { const r = N.digest(String(a.name || a), exact(d)); return r ? Promise.resolve(r) : Promise.reject(new DOMException('Unrecognized algorithm', 'NotSupportedError')); } },
};
const marks = [];
const performance = Object.assign(new EventTarget(), {
  now: () => N.now(), timeOrigin: Date.now() - N.now(),
  mark(name, o) { const m = { name, entryType: 'mark', startTime: (o && o.startTime) ?? N.now(), duration: 0, detail: (o && o.detail) ?? null }; if (marks.length < 1000) marks.push(m); return m; },
  measure(name, a) { const s = marks.find((m) => m.name === (typeof a === 'string' ? a : '')); const t = s ? s.startTime : 0; return { name, entryType: 'measure', startTime: t, duration: N.now() - t }; },
  clearMarks() { marks.length = 0; }, clearMeasures: noop, clearResourceTimings: noop, setResourceTimingBufferSize: noop,
  getEntries: () => marks.slice(), getEntriesByName: (n) => marks.filter((m) => m.name === n), getEntriesByType: (t) => (t === 'mark' ? marks.slice() : t === 'navigation' ? [{ type: 'navigate', entryType: 'navigation', startTime: 0, duration: 0, domContentLoadedEventEnd: 1, loadEventEnd: 1, responseStart: 1, requestStart: 0 }] : []),
  timing: { navigationStart: Date.now(), fetchStart: Date.now(), domainLookupStart: Date.now(), connectStart: Date.now(), requestStart: Date.now(), responseStart: Date.now(), responseEnd: Date.now(), domLoading: Date.now(), domInteractive: Date.now(), domContentLoadedEventStart: Date.now(), domContentLoadedEventEnd: Date.now(), domComplete: Date.now(), loadEventStart: Date.now(), loadEventEnd: Date.now() },
  navigation: { type: 0, redirectCount: 0 }, memory: { usedJSHeapSize: 1e7, totalJSHeapSize: 2e7, jsHeapSizeLimit: 1e9 },
});
const unavailable = () => Promise.reject(new DOMException('Not available', 'NotAllowedError'));
class Navigator {}
const navigator = Object.assign(Object.create(Navigator.prototype), {
  userAgent: N.agent(), appName: 'Netscape', appCodeName: 'Mozilla', appVersion: N.agent().replace('Mozilla/', ''), platform: 'Win32', product: 'Gecko', productSub: '20030107', vendor: 'Google Inc.', vendorSub: '',
  language: 'pt-BR', languages: Object.freeze(['pt-BR', 'pt', 'en']), onLine: true, cookieEnabled: true, doNotTrack: '1', hardwareConcurrency: 2, deviceMemory: 4, maxTouchPoints: 0, webdriver: false, pdfViewerEnabled: false, plugins: [], mimeTypes: [],
  javaEnabled: () => false, vibrate: () => false, sendBeacon: (u, b) => { fetch(u, { method: 'POST', body: b, credentials: 'include' }).catch(noop); return true; },
  clipboard: { writeText: (s) => { N.copy(String(s)); return Promise.resolve(); }, readText: unavailable, write: unavailable, read: unavailable },
  permissions: { query: ({ name }) => Promise.resolve(Object.assign(new EventTarget(), { name, state: 'denied', onchange: null })) },
  geolocation: { getCurrentPosition: (_, no) => no && setTimeout(() => no({ code: 1, message: 'denied' }), 0), watchPosition: () => 0, clearWatch: noop },
  mediaDevices: { getUserMedia: unavailable, enumerateDevices: () => Promise.resolve([]), addEventListener: noop }, storage: { estimate: () => Promise.resolve({ quota: 5e6, usage: 0 }), persist: () => Promise.resolve(false), persisted: () => Promise.resolve(false) },
  connection: Object.assign(new EventTarget(), { effectiveType: '4g', saveData: true, downlink: 10, rtt: 50 }),
});
const toGlobal = (names) => { for (const [k, get] of Object.entries(names)) Object.defineProperty(global, k, { get, set(v) { Object.defineProperty(global, k, { value: v, writable: true, configurable: true, enumerable: true }); }, configurable: true, enumerable: true }); };
class Window extends EventTarget {}
class MessagePort extends EventTarget { postMessage(d) { const o = this._rlb_other, c = structuredClone(d); setTimeout(() => o && dispatch(o, new MessageEvent('message', { data: c })), 0); } start() {} close() { this._rlb_other = null; } }
onHandlers(MessagePort.prototype, 'message messageerror');
class MessageChannel { constructor() { this.port1 = new MessagePort(); this.port2 = new MessagePort(); def(this.port1, '_rlb_other', this.port2); def(this.port2, '_rlb_other', this.port1); } }
class BroadcastChannel extends EventTarget { constructor(n) { super(); this.name = n; } postMessage() {} close() {} }
onHandlers(BroadcastChannel.prototype, 'message');
const structuredClone = (v, _, seen = new Map()) => {
  if (typeof v === 'function' || typeof v === 'symbol' || v instanceof Node) fail('DataCloneError', 'The object could not be cloned.');
  if (v === null || typeof v !== 'object') return v;
  if (seen.has(v)) return seen.get(v);
  const keep = (o) => { seen.set(v, o); return o; };
  if (v instanceof Date) return new Date(+v);
  if (v instanceof RegExp) return new RegExp(v.source, v.flags);
  if (v instanceof ArrayBuffer) return keep(v.slice(0));
  if (ArrayBuffer.isView(v)) return keep(v.slice ? v.slice() : v);
  if (v instanceof Map) { const m = keep(new Map()); for (const [a, b] of v) m.set(structuredClone(a, _, seen), structuredClone(b, _, seen)); return m; }
  if (v instanceof Set) { const s = keep(new Set()); for (const a of v) s.add(structuredClone(a, _, seen)); return s; }
  if (v instanceof Error) { const e = keep(new v.constructor(v.message)); return e; }
  if (v instanceof Blob) return v;
  const o = keep(Array.isArray(v) ? new Array(v.length) : {});
  for (const k of Object.keys(v)) o[k] = structuredClone(v[k], _, seen);
  return o;
};
const make = (tag, set) => function (...a) { const e = document.createElement(tag); set(e, ...a); return e; };
const Image = make('img', (e, w, h) => { if (w !== undefined) e.setAttribute('width', w); if (h !== undefined) e.setAttribute('height', h); }); Image.prototype = Img.prototype;
const Option = make('option', (e, t, v, d, s) => { if (t !== undefined) e.textContent = t; if (v !== undefined) e.value = v; if (d || s) e.setAttribute('selected', ''); }); Option.prototype = OptionElement.prototype;
const Audio = make('audio', (e, s) => { if (s) e.src = s; }); Audio.prototype = interfaces.audio.prototype;

// ---- Numbers and dates for people (the engine has no locale data)

const separators = (l) => (/^(pt|es|de|it|nl|tr|id|da|el)/i.test(l) ? ['.', ','] : /^(fr|ru|sv|nb|no|fi|pl|cs|uk|hu)/i.test(l) ? ['\u00a0', ','] : [',', '.']);
const localeOf = (l) => String((Array.isArray(l) ? l[0] : l) || 'pt-BR');
const SIGNS = { BRL: 'R$', USD: '$', EUR: '€', GBP: '£', JPY: '¥', CNY: 'CN¥', INR: '₹' };
class NumberFormat {
  constructor(l, o = {}) { this._rlb_l = localeOf(l); this._rlb_o = o; this.format = this.format.bind(this); }
  format(v) {
    const o = this._rlb_o, [group, point] = separators(this._rlb_l);
    if (typeof v === 'bigint') v = Number(v); v = +v;
    if (Number.isNaN(v)) return 'NaN';
    let n = Math.abs(v), end = '', money = o.style === 'currency';
    if (o.style === 'percent') { n *= 100; end = '%'; }
    if (o.notation === 'compact') { const u = /^pt/i.test(this._rlb_l) ? [[1e9, '\u00a0bi'], [1e6, '\u00a0mi'], [1e3, '\u00a0mil']] : [[1e9, 'B'], [1e6, 'M'], [1e3, 'K']]; const x = u.find((y) => n >= y[0]); if (x) { n /= x[0]; end = x[1]; } }
    const zero = o.currency === 'JPY' ? 0 : 2, min = o.minimumFractionDigits ?? (money ? zero : 0), max = Math.max(min, o.maximumFractionDigits ?? (money ? zero : o.style === 'percent' ? 0 : o.notation === 'compact' ? (n < 10 ? 1 : 0) : 3));
    if (n === Infinity) return (v < 0 ? '-' : '') + '∞' + end;
    let s = o.maximumSignificantDigits ? String(Number(n.toPrecision(o.maximumSignificantDigits))) : n.toFixed(Math.min(max, 20));
    let [a, b = ''] = s.split('.');
    while (b.length > min && b.endsWith('0')) b = b.slice(0, -1);
    a = a.padStart(o.minimumIntegerDigits || 1, '0');
    if (o.useGrouping !== false) a = a.replace(/\B(?=(\d{3})+(?!\d))/g, group);
    s = a + (b ? point + b : '') + end;
    if (money) { const c = o.currencyDisplay === 'code' ? o.currency : SIGNS[o.currency] || o.currency; s = point === ',' && !/^pt-BR/i.test(this._rlb_l) ? `${s}\u00a0${c}` : /^pt/i.test(this._rlb_l) || c.length > 2 ? `${c}\u00a0${s}` : c + s; }
    if (o.style === 'unit') s += ' ' + o.unit;
    return (v < 0 ? '-' : o.signDisplay === 'always' ? '+' : '') + s;
  }
  formatToParts(v) { return [{ type: 'literal', value: this.format(v) }]; }
  resolvedOptions() { return { locale: this._rlb_l, numberingSystem: 'latn', style: 'decimal', minimumFractionDigits: 0, maximumFractionDigits: 3, ...this._rlb_o }; }
}
const MONTHS = { pt: 'janeiro fevereiro março abril maio junho julho agosto setembro outubro novembro dezembro', en: 'January February March April May June July August September October November December', es: 'enero febrero marzo abril mayo junio julio agosto septiembre octubre noviembre diciembre' };
const DAYS = { pt: 'domingo segunda-feira terça-feira quarta-feira quinta-feira sexta-feira sábado', en: 'Sunday Monday Tuesday Wednesday Thursday Friday Saturday', es: 'domingo lunes martes miércoles jueves viernes sábado' };
class DateTimeFormat {
  constructor(l, o = {}) { this._rlb_l = localeOf(l); this._rlb_o = { ...o }; this.format = this.format.bind(this); }
  _rlb_parts(d) {
    d = d === undefined ? new Date() : new Date(d);
    if (Number.isNaN(+d)) throw new RangeError('Invalid time value');
    let o = this._rlb_o;
    const lang = this._rlb_l.slice(0, 2).toLowerCase(), k = MONTHS[lang] ? lang : 'en', en = k === 'en', us = /^en(-US)?$/i.test(this._rlb_l);
    if (o.dateStyle || o.timeStyle) o = { ...o, ...({ full: { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' }, long: { day: 'numeric', month: 'long', year: 'numeric' }, medium: { day: 'numeric', month: 'short', year: 'numeric' }, short: { day: '2-digit', month: '2-digit', year: 'numeric' } }[o.dateStyle] || {}), ...(o.timeStyle ? { hour: '2-digit', minute: '2-digit', ...(o.timeStyle === 'short' ? {} : { second: '2-digit' }) } : {}) };
    if (!['weekday', 'year', 'month', 'day', 'hour', 'minute', 'second', 'dayPeriod', 'fractionalSecondDigits'].some((x) => o[x])) o = { ...o, day: us ? 'numeric' : '2-digit', month: us ? 'numeric' : '2-digit', year: 'numeric' };
    const utc = /^(UTC|GMT|Etc\/UTC)$/i.test(o.timeZone || ''), g = (n) => d[(utc ? 'getUTC' : 'get') + n](), two = (n, s) => (s === '2-digit' ? String(n).padStart(2, '0') : String(n));
    const name = (t, i, s, cut) => { const w = t[k].split(' ')[i]; return s === 'long' ? w : s === 'narrow' ? w[0].toUpperCase() : w.slice(0, 3) + (en || cut ? '' : '.'); };
    const words = o.month && !/^(numeric|2-digit)$/.test(o.month), P = [], put = (type, value) => P.push({ type, value }), lit = (v) => { if (P.length) put('literal', v); };
    const day = () => o.day && put('day', two(g('Date'), o.day)), year = () => o.year && put('year', o.year === '2-digit' ? String(g('FullYear')).slice(-2) : String(g('FullYear')));
    if (o.weekday) { put('weekday', name(DAYS, g('Day'), o.weekday)); if (o.day || o.month) lit(', '); }
    if (words) {
      const m = name(MONTHS, g('Month'), o.month);
      if (en && us) { put('month', m); if (o.day) { lit(' '); day(); } if (o.year) { lit(o.day ? ', ' : ' '); year(); } } else { if (o.day) { day(); lit(en ? ' ' : ' de '); } put('month', m); if (o.year) { lit(en ? ' ' : ' de '); year(); } }
    } else {
      const m = () => o.month && put('month', two(g('Month') + 1, o.month)), order = us ? [m, day, year] : /^(sv|zh|ja|ko|lt|en-CA)/i.test(this._rlb_l) ? [year, m, day] : [day, m, year], sep = /^(de|ru|pl|cs|tr|nb|no|fi|uk)/i.test(this._rlb_l) ? '.' : /^(sv|en-CA|lt|nl)/i.test(this._rlb_l) ? '-' : '/';
      let first = true;
      for (const f of order) { const n = P.length; if (!first) put('literal', sep); const at = P.length; f(); if (P.length === at) P.length = n; else first = false; }
    }
    if (o.hour || o.minute || o.second) {
      if (P.length) lit(', ');
      const twelve = o.hour12 ?? (o.hourCycle ? /^h1[12]$/.test(o.hourCycle) : us), h = g('Hours'), t = [];
      if (o.hour) t.push(['hour', two(twelve ? h % 12 || 12 : h, twelve ? o.hour : '2-digit')]);
      if (o.minute) t.push(['minute', two(g('Minutes'), o.hour ? '2-digit' : o.minute)]);
      if (o.second) t.push(['second', two(g('Seconds'), o.minute ? '2-digit' : o.second)]);
      t.forEach(([a, b], i) => { if (i) put('literal', ':'); put(a, b); });
      if (twelve && o.hour) { put('literal', ' '); put('dayPeriod', h < 12 ? 'AM' : 'PM'); }
    }
    if (o.timeZoneName) { put('literal', ' '); put('timeZoneName', utc ? 'UTC' : zone()); }
    return P;
  }
  format(d) { return this._rlb_parts(d).map((p) => p.value).join(''); } formatToParts(d) { return this._rlb_parts(d); }
  formatRange(a, b) { return `${this.format(a)} – ${this.format(b)}`; }
  resolvedOptions() { return { locale: this._rlb_l, calendar: 'gregory', numberingSystem: 'latn', timeZone: 'America/Sao_Paulo', ...this._rlb_o }; }
}
const zone = () => { const m = -new Date().getTimezoneOffset(); return `GMT${m < 0 ? '-' : '+'}${Math.abs(m / 60)}`; };
const UNITS = { pt: { second: 'segundo', minute: 'minuto', hour: 'hora', day: 'dia', week: 'semana', month: 'mês', quarter: 'trimestre', year: 'ano' } };
const makeIntl = { NumberFormat, DateTimeFormat,
  Collator: class { constructor(l, o = {}) { this._rlb_o = o; this.compare = this.compare.bind(this); } compare(a, b) { return collate(String(a), String(b), this._rlb_o); } resolvedOptions() { return { locale: 'pt-BR' }; } },
  PluralRules: class { constructor(l, o = {}) { this._rlb_l = localeOf(l); this._rlb_o = o; } select(n) { if (this._rlb_o.type === 'ordinal' && /^en/i.test(this._rlb_l)) { const a = n % 10, b = n % 100; return a === 1 && b !== 11 ? 'one' : a === 2 && b !== 12 ? 'two' : a === 3 && b !== 13 ? 'few' : 'other'; } return n === 1 || (n === 0 && /^(pt|fr)/i.test(this._rlb_l)) ? 'one' : 'other'; } resolvedOptions() { return { locale: this._rlb_l, pluralCategories: ['one', 'other'] }; } },
  RelativeTimeFormat: class { constructor(l) { this._rlb_l = localeOf(l); } format(v, u) { u = String(u).replace(/s$/, ''); const n = Math.abs(v), pt = /^pt/i.test(this._rlb_l); const w = pt ? UNITS.pt[u] || u : u, s = n === 1 ? w : w === 'mês' ? 'meses' : w + 's'; return pt ? (v < 0 || Object.is(v, -0) ? `há ${n} ${s}` : `em ${n} ${s}`) : v < 0 || Object.is(v, -0) ? `${n} ${s} ago` : `in ${n} ${s}`; } formatToParts(v, u) { return [{ type: 'literal', value: this.format(v, u) }]; } resolvedOptions() { return { locale: this._rlb_l }; } },
  ListFormat: class { constructor(l, o = {}) { this._rlb_l = localeOf(l); this._rlb_o = o; } format(x) { x = [...x]; const w = this._rlb_o.type === 'disjunction' ? (/^pt/i.test(this._rlb_l) ? 'ou' : 'or') : /^pt/i.test(this._rlb_l) ? 'e' : 'and'; return x.length < 2 ? x.join('') : `${x.slice(0, -1).join(', ')} ${w} ${x[x.length - 1]}`; } },
  DisplayNames: class { constructor() {} of(c) { return c; } }, Segmenter: class { constructor() {} segment(s) { return [...s].map((segment, index) => ({ segment, index, input: s })); } },
  Locale: class { constructor(t) { this.baseName = String(t); [this.language, this.region] = String(t).split('-'); } toString() { return this.baseName; } },
  getCanonicalLocales: (l) => [].concat(l || []), supportedValuesOf: () => [],
};
for (const k of ['NumberFormat', 'DateTimeFormat', 'Collator', 'PluralRules', 'RelativeTimeFormat', 'ListFormat', 'DisplayNames', 'Segmenter']) makeIntl[k].supportedLocalesOf = (l) => [].concat(l || []);
const fold = (s) => s.normalize('NFD').replace(/[\u0300-\u036f]/g, '');
const collate = (a, b, o = {}) => {
  const x = fold(a).toLowerCase(), y = fold(b).toLowerCase();
  if (o.numeric) { const p = x.split(/(\d+)/), q = y.split(/(\d+)/); for (let i = 0; i < Math.min(p.length, q.length); i++) { if (p[i] === q[i]) continue; const d = i % 2 ? p[i] - q[i] : p[i] < q[i] ? -1 : 1; if (d) return d < 0 ? -1 : 1; } if (p.length !== q.length) return p.length < q.length ? -1 : 1; }
  if (x !== y) return x < y ? -1 : 1;
  if (o.sensitivity === 'base' || a === b) return 0;
  const c = a.toLowerCase(), d = b.toLowerCase();
  return c !== d ? (c < d ? -1 : 1) : o.sensitivity === 'accent' ? 0 : a > b ? -1 : 1;
};
if (typeof global.Intl === 'undefined') def(global, 'Intl', makeIntl);
def(Number.prototype, 'toLocaleString', function (l, o) { return new NumberFormat(l, o).format(this); });
def(String.prototype, 'localeCompare', function (b, _, o) { return collate(String(this), String(b), o); });
const DATE = { day: '2-digit', month: '2-digit', year: 'numeric' }, TIME = { hour: '2-digit', minute: '2-digit', second: '2-digit' };
const dates = (base, keys) => function (l, o) { if (Number.isNaN(+this)) return 'Invalid Date'; const us = /^en/i.test(localeOf(l)); if (!o || !(keys.concat('dateStyle', 'timeStyle').some((k) => o[k]))) o = { ...(us && base.day ? { ...base, day: 'numeric', month: 'numeric' } : base), ...o }; return new DateTimeFormat(l, o).format(this); };
def(Date.prototype, 'toLocaleDateString', dates(DATE, ['weekday', 'year', 'month', 'day']));
def(Date.prototype, 'toLocaleTimeString', dates(TIME, ['hour', 'minute', 'second']));
def(Date.prototype, 'toLocaleString', dates({ ...DATE, ...TIME }, ['weekday', 'year', 'month', 'day', 'hour', 'minute', 'second']));

// ---- Global names

class CDATASection extends Text {}
class ProcessingInstruction extends CharacterData {}
expose({ CDATASection, ProcessingInstruction, console, EventTarget, Node, NodeList, HTMLCollection, CharacterData, Text, Comment, DocumentType, DocumentFragment, DOMTokenList, CSSStyleDeclaration, Attr, NamedNodeMap, DOMRect, DOMRectReadOnly, Element, HTMLElement, HTMLUnknownElement, SVGElement, SVGSVGElement, ShadowRoot, Animation, Document, HTMLDocument, DOMParser, XMLSerializer, NodeFilter, TreeWalker, NodeIterator: TreeWalker, Range, Selection,
  CSSRule, CSSStyleRule, CSSStyleSheet, StyleSheet: CSSStyleSheet, CustomElementRegistry, customElements, MutationObserver, IntersectionObserver, ResizeObserver, PerformanceObserver, URL, URLSearchParams, Location, History, history, TextEncoder, TextDecoder, btoa, atob, Blob, File, FileReader, FormData, AbortSignal, AbortController, Headers, ReadableStream, WritableStream, TransformStream, TextDecoderStream, Request, Response, fetch, XMLHttpRequest, XMLHttpRequestEventTarget, XMLHttpRequestUpload: XMLHttpRequestEventTarget, WebSocket, EventSource,
  Storage, CSS, MediaQueryList, matchMedia, crypto, performance, Navigator, navigator, clientInformation: navigator, Window, MessagePort, MessageChannel, BroadcastChannel, structuredClone, Image, Option, Audio, getComputedStyle, setTimeout, setInterval, clearTimeout, clearInterval: clearTimeout, requestAnimationFrame, cancelAnimationFrame, requestIdleCallback: idle, cancelIdleCallback: clearTimeout, queueMicrotask, reportError: report,
  webkitRequestAnimationFrame: requestAnimationFrame, WebKitMutationObserver: MutationObserver, document,
  setImmediate: undefined, getSelection: () => selection, alert: (m = '') => { N.dialog('alert', String(m), ''); }, confirm: (m = '') => N.dialog('confirm', String(m), '') !== null, prompt: (m = '', d = '') => N.dialog('prompt', String(m), String(d)),
  open: (u, name) => { if (u) { const a = N.resolve(String(u)); if (name === '_self') N.navigate(a, false); else N.open(a); } return null; }, close: noop, focus: noop, blur: noop, print: noop, stop: noop, moveTo: noop, resizeTo: noop,
  postMessage: (d, o) => { const c = structuredClone(d); setTimeout(() => dispatch(global, new MessageEvent('message', { data: c, origin: location.origin, source: global })), 0); },
  scrollTo: (x, y) => { if (typeof x === 'object' && x) y = x.top; if (y !== undefined) N.scrollTo(+y || 0); }, scrollBy: (x, y) => { if (typeof x === 'object' && x) y = x.top; N.scrollTo(global.scrollY + (+y || 0)); },
  isSecureContext: location.protocol === 'https:' || location.hostname === 'localhost', crossOriginIsolated: false, origin: location.origin, name: '', status: '', closed: false, length: 0, opener: null, frameElement: null, devicePixelRatio: 1, screenX: 0, screenY: 0, screenLeft: 0, screenTop: 0, external: {}, visualViewport: null, chrome: {},
  Notification: Object.assign(class { constructor() {} close() {} }, { permission: 'denied', requestPermission: () => Promise.resolve('denied') }),
  Worker: class { constructor() { fail('NotSupportedError', 'Workers are not supported.'); } } });
delete global.setImmediate;
def(global, 'scroll', global.scrollTo);
Object.defineProperty(global, 'location', { get: () => location, set(v) { location.href = v; }, configurable: false, enumerable: true });
toGlobal({ window: () => global, self: () => global, top: () => global, parent: () => global, frames: () => global,
  innerWidth: () => N.viewport()[0], innerHeight: () => N.viewport()[1], outerWidth: () => N.viewport()[0], outerHeight: () => N.viewport()[1] + 80, scrollX: () => 0, scrollY: () => N.viewport()[2], pageXOffset: () => 0, pageYOffset: () => N.viewport()[2],
  screen: () => ({ width: 1920, height: 1080, availWidth: 1920, availHeight: 1040, colorDepth: 24, pixelDepth: 24, orientation: { type: 'landscape-primary', angle: 0, addEventListener: noop } }), localStorage: () => localStorage, sessionStorage: () => sessionStorage });
class VisualViewport extends EventTarget { get width() { return global.innerWidth; } get height() { return global.innerHeight; } get scale() { return 1; } get offsetTop() { return 0; } get offsetLeft() { return 0; } get pageTop() { return global.scrollY; } get pageLeft() { return 0; } }
def(global, 'visualViewport', new VisualViewport());
// An element with an id is also a global variable, unless the name is taken.
const named = (k) => (typeof k === 'string' && k !== '' ? N.byId(k) : -1);
Object.setPrototypeOf(Window.prototype, new Proxy(Object.create(EventTarget.prototype), {
  has: (t, k) => k in t || named(k) >= 0,
  get(t, k, r) { if (k in t) return Reflect.get(t, k, r); const id = named(k); return id < 0 ? undefined : wrap(id); },
}));
Object.setPrototypeOf(global, Window.prototype);
for (const k of ['addEventListener', 'removeEventListener', 'dispatchEvent']) def(global, k, EventTarget.prototype[k]);
onHandlers(global, COMMON + ' unload beforeunload hashchange popstate message messageerror storage online offline pagehide pageshow DOMContentLoaded unhandledrejection rejectionhandled languagechange orientationchange');
// Elements with an id are names of the window, unless something else is.
def(global, Symbol.toStringTag, 'Window');

// ---- Called by the browser

return {
  // Returns whether the default action goes ahead.
  event(id, type, kind, init) {
    const target = id === -1 ? global : wrap(id);
    if (!target) return true;
    init = init ? JSON.parse(init) : {};
    for (const k of ['relatedTarget', 'submitter']) if (typeof init[k] === 'number') init[k] = wrap(init[k]);
    if (kind === 'mouse' || kind === 'pointer' || kind === 'key') init.view = global;
    if (init.composed === undefined) init.composed = kind !== 'event' && kind !== 'submit' && type !== 'change';
    const e = new (EVENTS[kind] || Event)(type, init);
    e.isTrusted = true;
    return dispatch(target, e);
  },
  timer(id) {
    const t = timers.get(id);
    if (!t) return;
    if (!t.repeat) timers.delete(id);
    guarded(t.f, global, t.args);
  },
  fetched(id, status, url, headers, bytes, error) {
    const p = pending.get(id);
    if (!p) return;
    pending.delete(id);
    if (error) guarded(p[1], undefined, [error]);
    else { const h = []; for (let i = 0; i < headers.length; i += 2) h.push([headers[i], headers[i + 1]]); guarded(p[0], undefined, [status, url, h, bytes]); }
  },
  ready(state) {
    readyState = state;
    dispatch(document, new Event('readystatechange'));
    if (state === 'interactive') dispatch(document, new Event('DOMContentLoaded', { bubbles: true }));
    if (state === 'complete') { dispatch(global, new Event('load')); dispatch(global, new global.PageTransitionEvent('pageshow')); }
  },
  popstate(old, now, moved) {
    const e = new PopStateEvent('popstate', { state: history.state });
    if (moved) dispatch(global, e);
    if (old.replace(/^[^#]*/, '') !== now.replace(/^[^#]*/, '')) dispatch(global, new HashChangeEvent('hashchange', { oldURL: old, newURL: now }));
  },
  laidOut() { for (const w of [...watchers]) w._rlb_check(); if (!watchers.size) N.watch(false); },
  resized() { for (const q of queries) q._rlb_check(); dispatch(global, new Event('resize')); },
  rejected(reason, promise) { const e = new PromiseRejectionEvent('unhandledrejection', { cancelable: true, reason, promise }); if (dispatch(global, e)) N.log('error', 'Uncaught (in promise) ' + show(reason)); },
  error: report,
  importMap(text) {
    let out = [];
    try { for (const [k, v] of Object.entries(JSON.parse(text).imports || {})) if (typeof v === 'string') out.push(/^(\/|\.\.?\/)/.test(k) ? N.resolve(k) : k, v); } catch (e) { report(e); }
    N.importMap(out);
  },
  parsed(ids) { for (const id of ids) { const s = wrap(id); if (s) def(s, '_rlb_parsed', true); } },
};
})
