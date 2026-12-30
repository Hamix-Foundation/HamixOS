(function (native) {
  const global = globalThis;
  const Compile = Function;
  const LISTENERS = Symbol();
  const HANDLERS = Symbol();
  const STATE = Symbol();
  const TOKEN = Symbol();
  let building = null;

  const hidden = (on, values) => {
    for (const key of Reflect.ownKeys(values)) {
      const found = Object.getOwnPropertyDescriptor(values, key);
      found.enumerable = false;
      Object.defineProperty(on, key, found);
    }
  };
  const mix = (type, values) => {
    for (const key of Reflect.ownKeys(values)) {
      Object.defineProperty(type.prototype, key, Object.getOwnPropertyDescriptor(values, key));
    }
  };
  const report = (error) => {
    const text = error instanceof Error ? error.name + ": " + error.message + "\n" + (error.stack || "") : String(error);
    native.log("Uncaught " + text);
  };
  const illegal = () => {
    throw new TypeError("Illegal constructor");
  };

  class DOMException extends Error {
    constructor(message = "", name = "Error") {
      super(message);
      Object.defineProperty(this, "name", { value: name, configurable: true });
      this.code = { AbortError: 20, NotFoundError: 8, SyntaxError: 12, QuotaExceededError: 22, SecurityError: 18 }[name] || 0;
    }
  }

  class Event {
    constructor(type, init = {}) {
      if (arguments.length === 0) throw new TypeError("An event needs a type");
      init = init || {};
      this[STATE] = { stopped: false, ended: false, prevented: false, passive: false, busy: false };
      this.type = String(type);
      this.bubbles = !!init.bubbles;
      this.cancelable = !!init.cancelable;
      this.composed = !!init.composed;
      this.target = null;
      this.currentTarget = null;
      this.eventPhase = 0;
      this.isTrusted = false;
      this.timeStamp = native.clock();
    }
    get srcElement() { return this.target; }
    get defaultPrevented() { return this[STATE].prevented; }
    get returnValue() { return !this[STATE].prevented; }
    set returnValue(value) { if (!value) this.preventDefault(); }
    get cancelBubble() { return this[STATE].stopped; }
    set cancelBubble(value) { if (value) this[STATE].stopped = true; }
    preventDefault() { if (this.cancelable && !this[STATE].passive) this[STATE].prevented = true; }
    stopPropagation() { this[STATE].stopped = true; }
    stopImmediatePropagation() { this[STATE].stopped = this[STATE].ended = true; }
    composedPath() { return this[STATE].path ? this[STATE].path.map(([node]) => node) : []; }
    initEvent(type, bubbles, cancelable) {
      this.type = String(type);
      this.bubbles = !!bubbles;
      this.cancelable = !!cancelable;
    }
  }
  Object.assign(Event, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });
  const eventType = (parent, fields) =>
    class extends parent {
      constructor(type, init) {
        super(type, init);
        for (const name in fields) this[name] = init && init[name] !== undefined ? init[name] : fields[name];
      }
    };
  const modifiers = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
  const CustomEvent = class CustomEvent extends eventType(Event, { detail: null }) {
    initCustomEvent(type, bubbles, cancelable, detail) {
      this.initEvent(type, bubbles, cancelable);
      this.detail = detail;
    }
  };
  const UIEvent = class UIEvent extends eventType(Event, { view: null, detail: 0 }) {};
  const MouseEvent = class MouseEvent extends eventType(UIEvent, {
    ...modifiers, clientX: 0, clientY: 0, pageX: 0, pageY: 0, screenX: 0, screenY: 0, offsetX: 0, offsetY: 0,
    button: 0, buttons: 0, relatedTarget: null, which: 1,
  }) {
    get x() { return this.clientX; }
    get y() { return this.clientY; }
    getModifierState(name) { return !!this[{ Control: "ctrlKey", Shift: "shiftKey", Alt: "altKey", Meta: "metaKey" }[name]]; }
  };
  const PointerEvent = class PointerEvent extends eventType(MouseEvent, { pointerId: 1, pointerType: "mouse", isPrimary: true }) {};
  const WheelEvent = class WheelEvent extends eventType(MouseEvent, { deltaX: 0, deltaY: 0, deltaMode: 0 }) {};
  const KeyboardEvent = class KeyboardEvent extends eventType(UIEvent, {
    ...modifiers, key: "", code: "", keyCode: 0, which: 0, charCode: 0, repeat: false, isComposing: false, location: 0,
  }) {};
  const FocusEvent = class FocusEvent extends eventType(UIEvent, { relatedTarget: null }) {};
  const InputEvent = class InputEvent extends eventType(UIEvent, { data: null, inputType: "", isComposing: false }) {};
  const MessageEvent = class MessageEvent extends eventType(Event, { data: null, origin: "", lastEventId: "", source: null, ports: [] }) {};
  const PopStateEvent = class PopStateEvent extends eventType(Event, { state: null }) {};
  const HashChangeEvent = class HashChangeEvent extends eventType(Event, { oldURL: "", newURL: "" }) {};
  const AnimationEvent = class AnimationEvent extends eventType(Event, { animationName: "", elapsedTime: 0, pseudoElement: "" }) {};
  const TransitionEvent = class TransitionEvent extends eventType(Event, { propertyName: "", elapsedTime: 0, pseudoElement: "" }) {};
  const PageTransitionEvent = class PageTransitionEvent extends eventType(Event, { persisted: false }) {};
  const ProgressEvent = class ProgressEvent extends eventType(Event, { lengthComputable: false, loaded: 0, total: 0 }) {};
  const ErrorEvent = class ErrorEvent extends eventType(Event, { message: "", filename: "", lineno: 0, colno: 0, error: null }) {};
  const SubmitEvent = class SubmitEvent extends eventType(Event, { submitter: null }) {};
  const StorageEvent = class StorageEvent extends eventType(Event, { key: null, oldValue: null, newValue: null, url: "" }) {};
  const PromiseRejectionEvent = class PromiseRejectionEvent extends eventType(Event, { promise: null, reason: undefined }) {};
  const placeInside = (event, target) => {
    let box;
    const inside = (at, side) => ({ configurable: true, get: () => event[at] - (box ||= target.getBoundingClientRect())[side] });
    Object.defineProperties(event, { offsetX: inside("clientX", "left"), offsetY: inside("clientY", "top") });
  };
  const kinds = {
    click: PointerEvent, dblclick: MouseEvent, auxclick: PointerEvent, contextmenu: PointerEvent, keydown: KeyboardEvent,
    keyup: KeyboardEvent, keypress: KeyboardEvent, focus: FocusEvent, blur: FocusEvent, focusin: FocusEvent, focusout: FocusEvent,
    ...Object.fromEntries(["run", "start", "end", "cancel"].map((kind) => ["transition" + kind, TransitionEvent])),
    ...Object.fromEntries(["start", "iteration", "end", "cancel"].map((kind) => ["animation" + kind, AnimationEvent])),
    input: InputEvent, submit: SubmitEvent, pageshow: PageTransitionEvent, wheel: WheelEvent,
  };

  const pathOf = (target, composed) => {
    if (!(target instanceof Node)) return [[target, target]];
    let path = native.path(target, composed);
    if (!path) {
      path = [];
      for (let at = target; at; at = at.parentNode) path.push([at, target]);
    }
    const [last, shown] = path[path.length - 1];
    if (last === document) path.push([global, shown]);
    return path;
  };
  const handlerOf = (target, type) => {
    const own = target[HANDLERS] && target[HANDLERS][type];
    if (own !== undefined) return own;
    let holder = target;
    if (target === global) {
      holder = document.body;
      if (!holder || !["load", "resize", "scroll", "hashchange", "popstate", "unload", "beforeunload", "error"].includes(type)) return null;
    }
    if (!(holder instanceof Element)) return null;
    const source = holder.getAttribute("on" + type);
    if (source === null || !native.allows("handlers")) return null;
    let made = null;
    try {
      made = Compile("event", source);
    } catch (error) {
      report(error);
    }
    (target[HANDLERS] = target[HANDLERS] || {})[type] = made;
    return made;
  };
  const invoke = (target, event, phase) => {
    const state = event[STATE];
    event.currentTarget = target;
    event.eventPhase = phase;
    const list = target[LISTENERS] && target[LISTENERS][event.type];
    if (list) {
      for (const item of list.slice()) {
        if (state.ended) return;
        if (item.removed || (phase === 1 && !item.capture) || (phase === 3 && item.capture)) continue;
        if (item.once) target.removeEventListener(event.type, item.callback, item.capture);
        state.passive = item.passive;
        try {
          if (typeof item.callback === "function") item.callback.call(target, event);
          else if (item.callback && item.callback.handleEvent) item.callback.handleEvent(event);
        } catch (error) {
          failed(error);
        }
        state.passive = false;
      }
    }
    if (phase === 1 || state.ended) return;
    const handler = handlerOf(target, event.type);
    if (typeof handler !== "function") return;
    try {
      const result =
        event.type === "error" && target === global
          ? handler.call(target, event.message, event.filename, event.lineno, event.colno, event.error)
          : handler.call(target, event);
      if (result === false) event.preventDefault();
    } catch (error) {
      failed(error);
    }
  };
  let failing = false;
  const failed = (error) => {
    report(error);
    if (failing) return;
    failing = true;
    const message = "Uncaught " + (error instanceof Error ? error.name + ": " + error.message : String(error));
    send(global, new ErrorEvent("error", { message, error, cancelable: true }));
    failing = false;
  };
  const send = (target, event) => {
    const path = pathOf(target, event.composed);
    const state = event[STATE];
    if (event.type === "load" && path.length > 1 && path[path.length - 1][0] === global) path.pop();
    state.busy = true;
    state.path = path;
    for (let i = path.length - 1; i > 0 && !state.stopped; i--) {
      event.target = path[i][1];
      invoke(path[i][0], event, 1);
    }
    event.target = target;
    if (!state.stopped) invoke(target, event, 2);
    for (let i = 1; i < path.length && !state.stopped; i++) {
      const [node, shown] = path[i];
      if (!event.bubbles && node !== shown) continue;
      event.target = shown;
      invoke(node, event, 3);
    }
    event.target = path[path.length - 1][1];
    state.path = null;
    event.eventPhase = 0;
    event.currentTarget = null;
    state.busy = state.stopped = state.ended = false;
    return !state.prevented;
  };

  class EventTarget {
    addEventListener(type, callback, options) {
      const settings = typeof options === "object" && options ? options : { capture: !!options };
      const capture = !!settings.capture, once = !!settings.once, passive = !!settings.passive, signal = settings.signal;
      if (!callback || (signal && signal.aborted)) return;
      const self = this === undefined || this === null ? global : this;
      type = String(type);
      if (!self[LISTENERS]) Object.defineProperty(self, LISTENERS, { value: Object.create(null) });
      const list = self[LISTENERS][type] || (self[LISTENERS][type] = []);
      if (list.some((item) => item.callback === callback && item.capture === capture)) return;
      list.push({ callback, capture, once, passive, removed: false });
      native.listen(type);
      if (signal) signal.addEventListener("abort", () => self.removeEventListener(type, callback, capture));
      if ((type === "load" || type === "error") && self instanceof HTMLImageElement) native.watch(self);
    }
    removeEventListener(type, callback, options) {
      const self = this === undefined || this === null ? global : this;
      const list = self[LISTENERS] && self[LISTENERS][type];
      if (!list) return;
      const capture = typeof options === "object" && options ? !!options.capture : !!options;
      const at = list.findIndex((item) => item.callback === callback && item.capture === capture);
      if (at >= 0) list.splice(at, 1)[0].removed = true;
    }
    dispatchEvent(event) {
      if (!(event instanceof Event)) throw new TypeError("The parameter is not an Event");
      if (event[STATE].busy) throw new DOMException("The event is already being dispatched", "InvalidStateError");
      return send(this === undefined || this === null ? global : this, event);
    }
  }
  const handled = (on, names) => {
    for (const name of names) {
      Object.defineProperty(on, "on" + name, {
        configurable: true,
        enumerable: true,
        get() { return handlerOf(this === undefined ? global : this, name) || null; },
        set(value) {
          const self = this === undefined ? global : this;
          if (!self[HANDLERS]) Object.defineProperty(self, HANDLERS, { value: Object.create(null) });
          self[HANDLERS][name] = typeof value === "function" || (value && value.handleEvent) ? value : null;
          native.listen(name);
          if ((name === "load" || name === "error") && self instanceof HTMLImageElement) native.watch(self);
        },
      });
    }
  };

  class Node extends EventTarget {
    constructor() { super(); illegal(); }
    getRootNode(options) {
      let at = this;
      const isComposed = !!(options && options.composed);
      for (let next = at; next; next = at.parentNode || (isComposed && native.host(at))) at = next;
      return at;
    }
    get baseURI() { return native.base(); }
    isSameNode(other) { return this === other; }
    isEqualNode(other) {
      return !!other && this.nodeType === other.nodeType && (this.outerHTML || this.nodeValue) === (other.outerHTML || other.nodeValue);
    }
    normalize() {
      for (let at = this.firstChild; at; ) {
        const next = at.nextSibling;
        if (at.nodeType === 3 && next && next.nodeType === 3) {
          at.nodeValue += next.nodeValue;
          next.remove();
          continue;
        }
        if (at.nodeType === 1) at.normalize();
        if (at.nodeType === 3 && at.nodeValue === "") at.remove();
        at = next;
      }
    }
  }
  const nodeKinds = {
    ELEMENT_NODE: 1, ATTRIBUTE_NODE: 2, TEXT_NODE: 3, CDATA_SECTION_NODE: 4, PROCESSING_INSTRUCTION_NODE: 7, COMMENT_NODE: 8,
    DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11, DOCUMENT_POSITION_DISCONNECTED: 1,
    DOCUMENT_POSITION_PRECEDING: 2, DOCUMENT_POSITION_FOLLOWING: 4, DOCUMENT_POSITION_CONTAINS: 8,
    DOCUMENT_POSITION_CONTAINED_BY: 16,
  };
  Object.assign(Node, nodeKinds);
  Object.assign(Node.prototype, nodeKinds);
  native.nodes(Node.prototype);
  const queried = {};
  for (const name of ["querySelector", "querySelectorAll", "getElementsByTagName", "getElementsByClassName", "firstElementChild", "lastElementChild"]) {
    Object.defineProperty(queried, name, Object.getOwnPropertyDescriptor(Node.prototype, name));
    delete Node.prototype[name];
  }
  const beside = {};
  for (const name of ["nextElementSibling", "previousElementSibling"]) {
    Object.defineProperty(beside, name, Object.getOwnPropertyDescriptor(Node.prototype, name));
    delete Node.prototype[name];
  }
  const counted = {
    get children() { return this.childNodes.filter((node) => node.nodeType === 1); },
    get childElementCount() { return this.children.length; },
  };

  const toNode = (value) => (value instanceof Node ? value : document.createTextNode(String(value)));
  const gather = (values) => {
    if (values.length === 1) return toNode(values[0]);
    const fragment = document.createDocumentFragment();
    for (const value of values) fragment.appendChild(toNode(value));
    return fragment;
  };
  const parents = {
    append(...values) { this.appendChild(gather(values)); },
    prepend(...values) { this.insertBefore(gather(values), this.firstChild); },
    replaceChildren(...values) {
      const added = gather(values);
      this.textContent = "";
      this.appendChild(added);
    },
  };
  const siblings = {
    remove: Node.prototype.remove,
    before(...values) { if (this.parentNode) this.parentNode.insertBefore(gather(values), this); },
    after(...values) { if (this.parentNode) this.parentNode.insertBefore(gather(values), this.nextSibling); },
    replaceWith(...values) { if (this.parentNode) this.parentNode.replaceChild(gather(values), this); },
  };

  delete Node.prototype.remove;

  class CharacterData extends Node {
    get data() { return this.nodeValue; }
    set data(value) { this.nodeValue = value; }
    get length() { return this.nodeValue.length; }
    appendData(text) { this.nodeValue += text; }
    substringData(from, count) { return this.nodeValue.substr(from, count); }
    deleteData(from, count) { this.replaceData(from, count, ""); }
    insertData(from, text) { this.replaceData(from, 0, text); }
    replaceData(from, count, text) {
      const value = this.nodeValue;
      this.nodeValue = value.slice(0, from) + text + value.slice(from + count);
    }
  }
  mix(CharacterData, siblings);
  mix(CharacterData, beside);
  class Text extends CharacterData {
    constructor(text = "") { return native.create("text", text); }
    get wholeText() { return this.nodeValue; }
    splitText(at) {
      const rest = document.createTextNode(this.nodeValue.slice(at));
      this.nodeValue = this.nodeValue.slice(0, at);
      if (this.parentNode) this.parentNode.insertBefore(rest, this.nextSibling);
      return rest;
    }
  }
  class Comment extends CharacterData {
    constructor(text = "") { return native.create("comment", text); }
  }
  class DocumentType extends Node {
    get name() { return this.nodeName; }
    get publicId() { return ""; }
    get systemId() { return ""; }
  }
  mix(DocumentType, siblings);
  class DocumentFragment extends Node {
    constructor() { return native.create("fragment", ""); }
    getElementById(id) { return this.querySelector("#" + CSS.escape(id)); }
  }

  const adopted = new Map();
  const adoptSheets = (root, list) => native.adopt(root, list.filter((sheet) => sheet instanceof CSSStyleSheet).map((sheet) => sheet[TOKEN].id));
  const adopting = {
    get adoptedStyleSheets() {
      const known = adopted.get(this);
      if (known) return known.shared;
      const root = this;
      const list = [];
      const shared = new Proxy(list, {
        set(on, key, value) {
          on[key] = value;
          adoptSheets(root, on);
          return true;
        },
      });
      adopted.set(this, { list, shared });
      return shared;
    },
    set adoptedStyleSheets(value) {
      const sheets = [...value];
      this.adoptedStyleSheets;
      const { list } = adopted.get(this);
      list.length = 0;
      list.push(...sheets);
      adoptSheets(this, list);
    },
    get styleSheets() { return [...this.querySelectorAll("style")].map((node) => node.sheet).filter(Boolean); },
  };
  const elementsAt = (root, x, y) => {
    const found = [];
    for (let node of native.under(Number(x), Number(y))) {
      while (node && !(node.nodeType === 1 && node.getRootNode() === root)) node = node.parentNode || (node instanceof ShadowRoot ? node.host : null);
      if (node && !found.includes(node)) found.push(node);
    }
    const whole = root.documentElement;
    if (whole && x >= 0 && y >= 0 && x < innerWidth && y < innerHeight && !found.includes(whole)) found.push(whole);
    return found;
  };
  class ShadowRoot extends DocumentFragment {
    constructor() { illegal(); }
    get host() { return native.host(this); }
    get mode() { return native.shadow(this.host)[1] ? "open" : "closed"; }
    get activeElement() { return native.focused(this); }
    get delegatesFocus() { return false; }
    get slotAssignment() { return "named"; }
    get innerHTML() { return markup.get.call(this); }
    set innerHTML(value) { markup.set.call(this, value); }
    setHTMLUnsafe(value) {
      const made = native.parse(String(value), "body");
      native.declare(made);
      this.replaceChildren(made);
    }
    getHTML() { return this.innerHTML; }
    elementFromPoint(x, y) { return elementsAt(this, x, y)[0] ?? null; }
    elementsFromPoint(x, y) { return elementsAt(this, x, y); }
    getSelection() { return selection; }
    getAnimations() { return []; }
  }
  mix(ShadowRoot, adopting);
  const changedHosts = new Set();
  const lastAssigned = new WeakMap();
  const tellSlots = () => {
    const hosts = [...changedHosts];
    changedHosts.clear();
    for (const host of hosts) {
      const shadow = native.shadow(host);
      if (!shadow) continue;
      for (const slot of shadow[0].querySelectorAll("slot")) {
        const now = native.assigned(slot);
        const before = lastAssigned.get(slot) || [];
        if (now.length === before.length && now.every((node, index) => node === before[index])) continue;
        lastAssigned.set(slot, [...now]);
        send(slot, new Event("slotchange", { bubbles: true }));
      }
    }
  };

  class DOMTokenList {
    constructor(element, name) {
      Object.defineProperty(this, TOKEN, { value: { element, name } });
    }
    get value() { return this[TOKEN].element.getAttribute(this[TOKEN].name) || ""; }
    set value(value) { this[TOKEN].element.setAttribute(this[TOKEN].name, value); }
    get length() { return words(this.value).length; }
    item(index) { return words(this.value)[index] || null; }
    contains(name) { return words(this.value).includes(String(name)); }
    add(...names) {
      const list = words(this.value);
      const before = list.length;
      for (const name of names) if (!list.includes(token(name))) list.push(String(name));
      if (list.length !== before) this.value = list.join(" ");
    }
    remove(...names) {
      const list = words(this.value);
      const gone = names.map(token);
      const left = list.filter((name) => !gone.includes(name));
      if (left.length !== list.length) this.value = left.join(" ");
    }
    toggle(name, force) {
      const has = this.contains(token(name));
      const wanted = force === undefined ? !has : !!force;
      if (wanted && !has) this.add(name);
      if (!wanted && has) this.remove(name);
      return wanted;
    }
    replace(old, name) {
      if (!this.contains(old)) return false;
      this.value = words(this.value).map((word) => (word === old ? name : word)).join(" ");
      return true;
    }
    supports() { return true; }
    forEach(callback, self) { words(this.value).forEach((word, i) => callback.call(self, word, i, this)); }
    entries() { return words(this.value).entries(); }
    keys() { return words(this.value).keys(); }
    values() { return words(this.value).values(); }
    [Symbol.iterator]() { return words(this.value).values(); }
    toString() { return this.value; }
  }
  const words = (text) => [...new Set(text.split(/[ \t\r\n\f]+/).filter(Boolean))];
  const token = (name) => {
    name = String(name);
    if (name === "") throw new DOMException("The token must not be empty", "SyntaxError");
    if (/\s/.test(name)) throw new DOMException("The token must not contain spaces", "InvalidCharacterError");
    return name;
  };

  const dashed = (name) => (name === "cssFloat" ? "float" : name.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase()).replace(/^(webkit|moz|ms)-/, "-$1-"));
  const camel = (name) => (name === "float" ? "cssFloat" : name.replace(/^-(?!-)/, "").replace(/-([a-z])/g, (_, c) => c.toUpperCase()));
  const splitStyle = (text) => {
    const found = new Map();
    let depth = 0, quote = "", start = 0;
    const take = (part) => {
      const colon = part.indexOf(":");
      if (colon < 0) return;
      let name = part.slice(0, colon).trim();
      if (!name.startsWith("--")) name = name.toLowerCase();
      if (name) found.set(name, part.slice(colon + 1).trim());
    };
    for (let i = 0; i < text.length; i++) {
      const c = text[i];
      if (quote) {
        if (c === "\\") i++;
        else if (c === quote) quote = "";
      } else if (c === '"' || c === "'") quote = c;
      else if (c === "(") depth++;
      else if (c === ")") depth--;
      else if (c === ";" && depth <= 0) {
        take(text.slice(start, i));
        start = i + 1;
      }
    }
    take(text.slice(start));
    return found;
  };
  const edges = (before, after) => ["top", "right", "bottom", "left"].map((side) => before + "-" + side + after);
  const boxes = {
    margin: edges("margin", ""), padding: edges("padding", ""), "border-width": edges("border", "-width"),
    "border-style": edges("border", "-style"), "border-color": edges("border", "-color"), gap: ["row-gap", "column-gap"],
    "border-radius": ["top-left", "top-right", "bottom-right", "bottom-left"].map((corner) => "border-" + corner + "-radius"),
  };
  class CSSStyleDeclaration {
    constructor(element, isComputed) {
      Object.defineProperty(this, TOKEN, { value: { element, isComputed, text: null, map: null } });
    }
    getPropertyValue(name) {
      const own = this[TOKEN];
      name = String(name);
      if (!name.startsWith("--")) name = name.toLowerCase();
      if (own.isComputed) {
        if (boxes[name]) {
          const sides = boxes[name].map((side) => native.computed(own.element, side));
          return sides.every((side) => side === sides[0]) ? sides[0] : sides.join(" ");
        }
        return native.computed(own.element, name);
      }
      const value = declared(this).get(name);
      return value === undefined ? "" : value.replace(/\s*!important$/i, "");
    }
    getPropertyPriority(name) { return /!important$/i.test(declared(this).get(String(name)) || "") ? "important" : ""; }
    setProperty(name, value, priority) {
      const own = this[TOKEN];
      if (own.isComputed) throw new DOMException("The computed style cannot be changed", "NoModificationAllowedError");
      name = String(name);
      if (!name.startsWith("--")) name = name.toLowerCase();
      value = value === null || value === undefined ? "" : String(value).trim();
      const map = declared(this);
      if (value === "") {
        if (!map.delete(name)) return;
      } else {
        if (!native.supports(name, value) || value.includes("!")) return;
        const full = priority === "important" ? value + " !important" : value;
        if (map.get(name) === full) return;
        map.set(name, full);
      }
      own.text = [...map].map(([key, item]) => key + ": " + item + ";").join(" ");
      if (own.text) own.element.setAttribute("style", own.text);
      else own.element.removeAttribute("style");
    }
    removeProperty(name) {
      const old = this.getPropertyValue(name);
      this.setProperty(name, "");
      return old;
    }
    get cssText() { return this[TOKEN].isComputed ? "" : this[TOKEN].element.getAttribute("style") || ""; }
    set cssText(value) { this[TOKEN].element.setAttribute("style", value); }
    get length() { return this[TOKEN].isComputed ? 0 : declared(this).size; }
    item(index) { return [...declared(this).keys()][index] || ""; }
  }
  const declared = (style) => {
    const own = style[TOKEN];
    const text = own.element.getAttribute("style") || "";
    if (own.text !== text || !own.map) {
      own.text = text;
      own.map = splitStyle(text);
    }
    return own.map;
  };
  const styleNames =
    "align-content align-items align-self animation animation-delay animation-duration animation-name appearance aspect-ratio background background-attachment background-clip background-color background-image background-origin background-position background-repeat background-size border border-bottom border-bottom-color border-bottom-left-radius border-bottom-right-radius border-bottom-style border-bottom-width border-collapse border-color border-left border-left-color border-left-style border-left-width border-radius border-right border-right-color border-right-style border-right-width border-spacing border-style border-top border-top-color border-top-left-radius border-top-right-radius border-top-style border-top-width border-width bottom box-shadow box-sizing clear clip clip-path color column-count column-gap column-width columns contain content cursor direction display fill filter flex flex-basis flex-direction flex-flow flex-grow flex-shrink flex-wrap float font font-family font-size font-style font-variant font-weight gap grid grid-area grid-auto-columns grid-auto-flow grid-auto-rows grid-column grid-column-end grid-column-start grid-gap grid-row grid-row-end grid-row-start grid-template grid-template-areas grid-template-columns grid-template-rows height hyphens inset justify-content justify-items justify-self left letter-spacing line-height list-style list-style-image list-style-position list-style-type margin margin-bottom margin-left margin-right margin-top mask mask-image max-height max-width min-height min-width mix-blend-mode object-fit object-position opacity order outline outline-color outline-offset outline-style outline-width overflow overflow-wrap overflow-x overflow-y padding padding-bottom padding-left padding-right padding-top page-break-after perspective place-content place-items pointer-events position resize right rotate row-gap scale scroll-behavior stroke stroke-width tab-size table-layout text-align text-decoration text-decoration-color text-indent text-overflow text-shadow text-transform top touch-action transform transform-origin transition transition-delay transition-duration transition-property translate unicode-bidi user-select vertical-align visibility white-space width will-change word-break word-spacing word-wrap writing-mode z-index zoom -webkit-appearance -webkit-line-clamp -webkit-transform -webkit-transition -webkit-user-select";
  for (const name of styleNames.split(" ")) {
    const access = {
      configurable: true,
      enumerable: true,
      get() { return this.getPropertyValue(name); },
      set(value) { this.setProperty(name, value); },
    };
    const short = camel(name);
    Object.defineProperty(CSSStyleDeclaration.prototype, short, access);
    if (short !== name) Object.defineProperty(CSSStyleDeclaration.prototype, name, access);
  }

  const cached = (on, key, make) => {
    if (!on[STATE]) Object.defineProperty(on, STATE, { value: Object.create(null) });
    return on[STATE][key] || (on[STATE][key] = make());
  };

  class DOMRectReadOnly {
    constructor(x = 0, y = 0, width = 0, height = 0) {
      this.x = x;
      this.y = y;
      this.width = width;
      this.height = height;
    }
    get left() { return this.x; }
    get top() { return this.y; }
    get right() { return this.x + this.width; }
    get bottom() { return this.y + this.height; }
    toJSON() {
      const { x, y, width, height, left, top, right, bottom } = this;
      return { x, y, width, height, left, top, right, bottom };
    }
  }
  class DOMRect extends DOMRectReadOnly {}

  class Attr {
    constructor(element, name) {
      this.ownerElement = element;
      this.name = this.localName = this.nodeName = name;
      this.specified = true;
      this.namespaceURI = null;
      Object.defineProperty(this, TOKEN, { value: { text: "" }, configurable: true });
    }
    get value() { return this.ownerElement ? this.ownerElement.getAttribute(this.name) || "" : this[TOKEN].text; }
    set value(value) {
      if (this.ownerElement) this.ownerElement.setAttribute(this.name, value);
      else this[TOKEN].text = String(value);
    }
    get nodeValue() { return this.value; }
    set nodeValue(value) { this.value = value; }
    get nodeType() { return 2; }
  }

  class NamedNodeMap {
    get length() { return this[TOKEN].getAttributeNames().length; }
    item(index) { return this[index] || null; }
    getNamedItem(name) { return this[TOKEN].getAttributeNode(name); }
    setNamedItem(node) { return this[TOKEN].setAttributeNode(node); }
    removeNamedItem(name) { return this[TOKEN].removeAttributeNode(this.getNamedItem(name)); }
    *[Symbol.iterator]() { for (const name of this[TOKEN].getAttributeNames()) yield this[TOKEN].getAttributeNode(name); }
  }
  const attributesOf = (element) => {
    const map = new NamedNodeMap();
    Object.defineProperty(map, TOKEN, { value: element });
    const nodeAt = (name) => {
      if (typeof name !== "string") return undefined;
      const found = /^\d+$/.test(name) ? element.getAttributeNames()[name] : name;
      return found !== undefined && element.hasAttribute(found) ? element.getAttributeNode(found) : undefined;
    };
    return new Proxy(map, {
      get: (_, name) => (name in map ? map[name] : nodeAt(name)),
      has: (_, name) => name in map || nodeAt(name) !== undefined,
      ownKeys: () => element.getAttributeNames().map((_, index) => String(index)),
      getOwnPropertyDescriptor: (_, name) => {
        const value = nodeAt(name);
        return value && { value, enumerable: true, configurable: true };
      },
    });
  };

  class Element extends Node {
    get id() { return this.getAttribute("id") || ""; }
    set id(value) { this.setAttribute("id", value); }
    get className() { return this.getAttribute("class") || ""; }
    set className(value) { this.setAttribute("class", value); }
    get classList() { return cached(this, "classes", () => new DOMTokenList(this, "class")); }
    set classList(value) { this.className = value; }
    get slot() { return this.getAttribute("slot") || ""; }
    get namespaceURI() { return this instanceof SVGElement ? "http://www.w3.org/2000/svg" : "http://www.w3.org/1999/xhtml"; }
    get prefix() { return null; }
    get shadowRoot() {
      const found = native.shadow(this);
      return found && found[1] ? found[0] : null;
    }
    get assignedSlot() { return assignedSlot(this); }
    get part() { return cached(this, "part", () => new DOMTokenList(this, "part")); }
    setHTMLUnsafe(value) {
      const made = native.parse(String(value), this.localName);
      native.declare(made);
      this.replaceChildren(made);
    }
    getHTML() { return this.innerHTML; }
    get attributes() { return cached(this, "attributes", () => attributesOf(this)); }
    getAttributeNode(name) { return this.hasAttribute(name) ? new Attr(this, String(name).toLowerCase()) : null; }
    removeAttributeNode(node) {
      const { value, name } = node;
      if (node.ownerElement !== this || !this.hasAttribute(name)) throw new DOMException("The attribute is not here", "NotFoundError");
      node.ownerElement = null;
      node.value = value;
      this.removeAttribute(name);
      return node;
    }
    setAttributeNode(node) {
      const old = this.getAttributeNode(node.name);
      const { value } = node;
      node.ownerElement = this;
      node.value = value;
      return old;
    }
    getAttributeNS(space, name) { return this.getAttribute(name); }
    setAttributeNS(space, name, value) { this.setAttribute(name, value); }
    removeAttributeNS(space, name) { this.removeAttribute(name); }
    hasAttributeNS(space, name) { return this.hasAttribute(name); }
    hasAttributes() { return this.getAttributeNames().length > 0; }
    toggleAttribute(name, force) {
      const wanted = force === undefined ? !this.hasAttribute(name) : !!force;
      if (wanted) { if (!this.hasAttribute(name)) this.setAttribute(name, ""); }
      else this.removeAttribute(name);
      return wanted;
    }
    webkitMatchesSelector(selector) { return this.matches(selector); }
    insertAdjacentElement(place, element) {
      place = String(place).toLowerCase();
      if (place === "beforebegin") this.before(element);
      else if (place === "afterbegin") this.prepend(element);
      else if (place === "beforeend") this.append(element);
      else this.after(element);
      return element;
    }
    insertAdjacentText(place, text) { this.insertAdjacentElement(place, document.createTextNode(text)); }
    getElementsByTagNameNS(space, name) { return this.getElementsByTagName(name); }
    getBoundingClientRect() {
      const found = native.bounds(this);
      if (!found) return new DOMRect();
      return new DOMRect(found[0], found[1] - native.view()[2] - native.above(this), found[2], found[3]);
    }
    getClientRects() {
      const found = native.bounds(this);
      return found ? [this.getBoundingClientRect()] : [];
    }
    get offsetWidth() { return Math.round((native.bounds(this) || [0, 0, 0, 0])[2]); }
    get offsetHeight() { return Math.round((native.bounds(this) || [0, 0, 0, 0])[3]); }
    get offsetParent() {
      if (!native.bounds(this) || this === document.body) return null;
      for (let at = this.parentElement; at; at = at.parentElement) {
        if (at === document.body || native.computed(at, "position") !== "static") return at;
      }
      return null;
    }
    get offsetTop() { return offsetOf(this, 1); }
    get offsetLeft() { return offsetOf(this, 0); }
    get clientTop() { return parseFloat(native.computed(this, "border-top-width")) || 0; }
    get clientLeft() { return parseFloat(native.computed(this, "border-left-width")) || 0; }
    get clientWidth() {
      if (this === document.documentElement) return native.view()[0];
      return Math.max(0, this.offsetWidth - this.clientLeft - (parseFloat(native.computed(this, "border-right-width")) || 0));
    }
    get clientHeight() {
      if (this === document.documentElement) return native.view()[1];
      return Math.max(0, this.offsetHeight - this.clientTop - (parseFloat(native.computed(this, "border-bottom-width")) || 0));
    }
    get scrollWidth() { return this === document.documentElement || this === document.body ? native.extent()[0] : this.clientWidth; }
    get scrollHeight() { return this === document.documentElement || this === document.body ? native.extent()[1] : this.clientHeight + native.room(this); }
    get scrollTop() { return this === document.documentElement ? native.view()[2] : native.scrolled(this); }
    set scrollTop(value) {
      if (this === document.documentElement || this === document.body) return native.scroll(value);
      if (!native.scrollbox(this, value)) return;
      setTimeout(() => {
        this.dispatchEvent(new Event("scroll"));
        this.dispatchEvent(new Event("scrollend"));
        lookLater();
      }, 0);
    }
    get scrollLeft() { return 0; }
    set scrollLeft(value) {}
    scrollIntoView(options) {
      const block = typeof options === "object" && options ? options.block : options === false ? "end" : "start";
      const shift = (top, size, from, room) => {
        const above = top < from, below = top + size > from + room;
        if (block === "center") return top - from - (room - size) / 2;
        if (block === "nearest" && !above && !below) return 0;
        return block === "end" || (block === "nearest" && below) ? top + size - from - room : top - from;
      };
      if (!native.bounds(this)) return;
      for (let box = this.parentElement; box && box !== document.body && box !== document.documentElement; box = box.parentElement) {
        if (!native.room(box)) continue;
        const own = this.getBoundingClientRect(), outer = box.getBoundingClientRect();
        box.scrollTop += shift(own.top, own.height, outer.top, box.clientHeight);
      }
      const own = this.getBoundingClientRect();
      const [, height, top] = native.view();
      const by = shift(own.top, own.height, 0, height);
      if (by) native.scroll(top + by);
    }
    scrollTo(x, y) {
      const top = typeof x === "object" && x ? x.top : y;
      if (top !== undefined) this.scrollTop = top;
    }
    scrollBy(x, y) { this.scrollTop += (typeof x === "object" && x ? x.top : y) || 0; }
    scroll(x, y) { this.scrollTo(x, y); }
    checkVisibility() { return !!native.bounds(this); }
    attachShadow(init) {
      if (!init || (init.mode !== "open" && init.mode !== "closed")) throw new TypeError("The mode of the shadow tree is not valid");
      const root = native.attach(this, init.mode === "open");
      if (!root) throw new DOMException("The element already has a shadow tree", "NotSupportedError");
      return root;
    }
    animate(frames, options) {
      const animation = new Animation(new KeyframeEffect(this, frames, options), documentTimeline);
      if (options && options.id) animation.id = options.id;
      animation.play();
      return animation;
    }
    getAnimations() { return [...running].filter((animation) => animation.effect && animation.effect.target === this); }
    setPointerCapture() {
      native.capture(this, true);
      queueMicrotask(() => this.dispatchEvent(new PointerEvent("gotpointercapture", { bubbles: true })));
    }
    releasePointerCapture() {
      if (!native.capture(this)) return;
      native.capture(this, false);
      queueMicrotask(() => this.dispatchEvent(new PointerEvent("lostpointercapture", { bubbles: true })));
    }
    hasPointerCapture() { return native.capture(this); }
    focus() { native.focus(this); }
    blur() { if (document.activeElement === this) native.focus(null); }
    click() {
      if (this.disabled) return;
      const isChoice = this instanceof HTMLInputElement && (this.type === "checkbox" || this.type === "radio");
      const before = isChoice && this.checked;
      if (isChoice) this.checked = this.type === "radio" || !before;
      const allowed = send(this, new MouseEvent("click", { bubbles: true, cancelable: true, composed: true }));
      if (!isChoice) {
        if (allowed) native.activate(this);
      } else if (!allowed) this.checked = before;
      else if (this.isConnected && this.checked !== before) {
        for (const event of [new Event("input", { bubbles: true, composed: true }), new Event("change", { bubbles: true })]) {
          event.isTrusted = true;
          send(this, event);
        }
      }
    }
    get style() { return cached(this, "style", () => new CSSStyleDeclaration(this, false)); }
    set style(value) { this.setAttribute("style", value); }
    get dataset() { return cached(this, "dataset", () => makeDataset(this)); }
  }
  native.elements(Element.prototype);
  mix(Element, queried);
  const markup = Object.getOwnPropertyDescriptor(Element.prototype, "innerHTML");
  const assignedSlot = (node) => {
    const slot = native.slotOf(node);
    const shadow = slot && native.shadow(node.parentNode);
    return shadow && shadow[1] ? slot : null;
  };
  mix(Text, { get assignedSlot() { return assignedSlot(this); } });
  mix(Element, parents);
  mix(Element, siblings);
  mix(Element, beside);
  const styled = {};
  for (const name of ["offsetWidth", "offsetHeight", "offsetParent", "offsetTop", "offsetLeft", "focus", "blur", "click", "style", "dataset"]) {
    const access = Object.getOwnPropertyDescriptor(Element.prototype, name);
    if (!access) continue;
    Object.defineProperty(styled, name, access);
    delete Element.prototype[name];
  }
  mix(DocumentFragment, parents);
  mix(DocumentFragment, queried);
  mix(DocumentFragment, counted);
  const offsetOf = (element, axis) => {
    const own = native.bounds(element);
    if (!own) return 0;
    const parent = element.offsetParent;
    const from = parent && parent !== document.body && native.bounds(parent);
    return Math.round(own[axis] - (from ? from[axis] : 0));
  };
  const makeDataset = (element) => {
    const nameOf = (key) => "data-" + key.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());
    const keys = () => element.getAttributeNames().filter((name) => name.startsWith("data-")).map((name) => name.slice(5).replace(/-([a-z])/g, (_, c) => c.toUpperCase()));
    return new Proxy({}, {
      get(target, key) {
        if (typeof key !== "string") return undefined;
        const value = element.getAttribute(nameOf(key));
        return value === null ? target[key] : value;
      },
      set(target, key, value) {
        element.setAttribute(nameOf(String(key)), value);
        return true;
      },
      has(target, key) { return typeof key === "string" && element.hasAttribute(nameOf(key)); },
      deleteProperty(target, key) {
        element.removeAttribute(nameOf(String(key)));
        return true;
      },
      ownKeys: keys,
      getOwnPropertyDescriptor(target, key) {
        const value = typeof key === "string" ? element.getAttribute(nameOf(key)) : null;
        return value === null ? undefined : { value, writable: true, enumerable: true, configurable: true };
      },
    });
  };

  const registry = new Map();
  const waiting = new Map();
  const tagOf = new Map();
  const upgraded = Symbol();
  const reactions = Symbol();
  class HTMLElement extends Element {
    constructor() {
      if (building) {
        const element = building;
        building = null;
        Object.setPrototypeOf(element, new.target.prototype);
        return element;
      }
      const tag = tagOf.get(new.target);
      if (!tag) illegal();
      const element = native.create("element", tag);
      Object.setPrototypeOf(element, new.target.prototype);
      element[upgraded] = true;
      return element;
    }
    get innerText() { return textOf(this); }
    set innerText(value) { this.textContent = value; }
    get outerText() { return textOf(this); }
    get isContentEditable() { return this.closest("[contenteditable]:not([contenteditable=false])") !== null; }
    get tabIndex() {
      const given = parseInt(this.getAttribute("tabindex"), 10);
      return Number.isNaN(given) ? (/^(A|BUTTON|INPUT|SELECT|TEXTAREA)$/.test(this.tagName) ? 0 : -1) : given;
    }
    set tabIndex(value) { this.setAttribute("tabindex", value); }
    attachInternals() {
      if (this[INTERNALS]) throw new DOMException("The element already has internals", "NotSupportedError");
      Object.defineProperty(this, INTERNALS, { value: true });
      return new ElementInternals(TOKEN, this);
    }
  }
  mix(HTMLElement, styled);
  const INTERNALS = Symbol();
  class ElementInternals {
    constructor(token, element) {
      if (token !== TOKEN) illegal();
      Object.defineProperty(this, TOKEN, { value: element });
      this.states = new Set();
      this.validity = { valid: true };
      this.validationMessage = "";
      this.willValidate = true;
    }
    get shadowRoot() {
      const found = native.shadow(this[TOKEN]);
      return found && found[0];
    }
    get form() { return this[TOKEN].closest("form"); }
    get labels() { return []; }
    setFormValue() {}
    setValidity(flags, message = "") {
      this.validity = { valid: !Object.values(flags || {}).some(Boolean), ...flags };
      this.validationMessage = message;
    }
    checkValidity() { return this.validity.valid; }
    reportValidity() { return this.validity.valid; }
  }
  const textOf = (element) => {
    if (!native.bounds(element)) return element.textContent;
    let out = "";
    const walk = (node) => {
      for (let at = node.firstChild; at; at = at.nextSibling) {
        if (at.nodeType === 3) out += at.nodeValue.replace(/\s+/g, " ");
        else if (at.nodeType === 1) {
          if (at.tagName === "BR") { out += "\n"; continue; }
          const display = native.computed(at, "display");
          if (display === "none" || display === "") continue;
          const isBlock = !display.startsWith("inline") && display !== "contents" && display !== "table-cell";
          if (isBlock && out && !out.endsWith("\n")) out += "\n";
          walk(at);
          if (isBlock && !out.endsWith("\n")) out += "\n";
        }
      }
    };
    walk(element);
    return out.replace(/ *\n */g, "\n").replace(/ {2,}/g, " ").trim();
  };

  const reflect = (type, names, make) => {
    for (const name of names.split(" ")) {
      const [property, attribute = property.toLowerCase()] = name.split(":");
      Object.defineProperty(type.prototype, property, { configurable: true, enumerable: true, ...make(attribute) });
    }
  };
  const asText = (name) => ({
    get() { return this.getAttribute(name) || ""; },
    set(value) { this.setAttribute(name, value); },
  });
  const asFlag = (name) => ({
    get() { return this.hasAttribute(name); },
    set(value) { this.toggleAttribute(name, !!value); },
  });
  const asNumber = (name) => ({
    get() { return parseInt(this.getAttribute(name), 10) || 0; },
    set(value) { this.setAttribute(name, value); },
  });
  const asUrl = (name) => ({
    get() {
      const value = this.getAttribute(name);
      if (value === null) return "";
      const parts = native.url(value, native.base());
      return parts ? parts[0] : value;
    },
    set(value) { this.setAttribute(name, value); },
  });
  const asState = (name) => ({
    get() { return this.getAttribute(name); },
    set(value) {
      if (value === null || value === undefined) this.removeAttribute(name);
      else this.setAttribute(name, value);
    },
  });
  const ariaNames =
    "Atomic AutoComplete BrailleLabel BrailleRoleDescription Busy Checked ColCount ColIndex ColIndexText ColSpan Current Description Disabled Expanded HasPopup Hidden Invalid KeyShortcuts Label Level Live Modal MultiLine MultiSelectable Orientation Placeholder PosInSet Pressed ReadOnly Relevant Required RoleDescription RowCount RowIndex RowIndexText RowSpan Selected SetSize Sort ValueMax ValueMin ValueNow ValueText";
  reflect(Element, "role " + ariaNames.split(" ").map((name) => "aria" + name + ":aria-" + name.toLowerCase()).join(" "), asState);
  reflect(HTMLElement, "title lang dir accessKey inputMode enterKeyHint autocapitalize popover nonce contentEditable", asText);
  reflect(HTMLElement, "hidden autofocus inert draggable", asFlag);

  const shapes = { "#element": HTMLElement };
  const html = (tags, parent = HTMLElement) => {
    const type = class extends parent {
      constructor() { super(); }
    };
    for (const tag of tags.split(" ").filter(Boolean)) shapes[tag] = type;
    return type;
  };
  const HTMLUnknownElement = html("");
  const HTMLHtmlElement = html("html");
  const HTMLHeadElement = html("head");
  const HTMLBodyElement = html("body");
  const HTMLDivElement = html("div");
  const HTMLSpanElement = html("span");
  const HTMLParagraphElement = html("p");
  const HTMLHeadingElement = html("h1 h2 h3 h4 h5 h6");
  const HTMLUListElement = html("ul");
  const HTMLOListElement = html("ol");
  const HTMLLIElement = html("li");
  const HTMLPreElement = html("pre");
  const HTMLBRElement = html("br");
  const HTMLHRElement = html("hr");
  const HTMLMetaElement = html("meta");
  const HTMLBaseElement = html("base");
  const HTMLTitleElement = html("title");
  const HTMLLabelElement = html("label");
  const HTMLFieldSetElement = html("fieldset");
  const HTMLLegendElement = html("legend");
  const HTMLDetailsElement = html("details");
  const HTMLDialogElement = html("dialog");
  const HTMLSourceElement = html("source");
  const HTMLPictureElement = html("picture");
  const HTMLSlotElement = html("slot");
  const HTMLTableCellElement = html("td th");
  const HTMLTableSectionElement = html("tbody thead tfoot");
  reflect(HTMLMetaElement, "name content httpEquiv:http-equiv media", asText);
  reflect(HTMLLabelElement, "htmlFor:for", asText);
  reflect(HTMLDetailsElement, "open", asFlag);
  reflect(HTMLDialogElement, "open", asFlag);
  reflect(HTMLSourceElement, "srcset media type sizes", asText);
  reflect(HTMLSourceElement, "src", asUrl);
  reflect(HTMLTableCellElement, "colSpan rowSpan", asNumber);
  mix(HTMLTitleElement, {
    get text() { return this.textContent; },
    set text(value) { this.textContent = value; },
  });
  mix(HTMLLabelElement, {
    get control() { return this.htmlFor ? document.getElementById(this.htmlFor) : this.querySelector("input, select, textarea, button"); },
  });
  mix(HTMLDialogElement, {
    show() {
      if (this.open && native.popover(this)) throw new DOMException("The dialog is already open as modal", "InvalidStateError");
      this.open = true;
    },
    showModal() {
      if (this.open && native.popover(this)) return;
      if (this.open || this.hasAttribute("popover")) throw new DOMException("The dialog cannot be shown as modal", "InvalidStateError");
      if (!this.isConnected) throw new DOMException("The dialog is not connected", "InvalidStateError");
      this.open = true;
      native.popover(this, true);
      (this.querySelector("[autofocus]") || this.querySelector("button, input, select, textarea, a[href], [tabindex]"))?.focus();
    },
    requestClose(value) {
      if (this.open && this.dispatchEvent(new Event("cancel", { cancelable: true }))) this.close(value);
    },
    close(value) {
      if (!this.open) return;
      native.popover(this, false);
      this.open = false;
      if (value !== undefined) this.returnValue = value;
      send(this, new Event("close"));
    },
  });
  mix(HTMLSlotElement, {
    get name() { return this.getAttribute("name") || ""; },
    set name(value) { this.setAttribute("name", value); },
    assignedNodes(options) {
      const found = native.assigned(this);
      if (!options || !options.flatten) return found;
      const flat = [];
      for (const node of found.length || !native.host(this.getRootNode()) ? found : this.childNodes) {
        if (node instanceof HTMLSlotElement && native.host(node.getRootNode())) flat.push(...node.assignedNodes(options));
        else flat.push(node);
      }
      return flat;
    },
    assignedElements(options) { return this.assignedNodes(options).filter((node) => node.nodeType === 1); },
    assign() {},
  });

  const HTMLMapElement = html("map");
  const HTMLObjectElement = html("object");
  const HTMLEmbedElement = html("embed");
  const HTMLTrackElement = html("track");
  const HTMLDataElement = html("data");
  const HTMLTimeElement = html("time");
  const HTMLQuoteElement = html("blockquote q");
  const HTMLModElement = html("ins del");
  const HTMLMenuElement = html("menu");
  const HTMLDataListElement = html("datalist");
  const HTMLMeterElement = html("meter");
  const HTMLTableCaptionElement = html("caption");
  const HTMLTableColElement = html("col colgroup");
  const HTMLParamElement = html("param");
  const HTMLFrameSetElement = html("frameset");
  reflect(HTMLObjectElement, "data type name width height", asText);
  reflect(HTMLEmbedElement, "src", asUrl);
  reflect(HTMLEmbedElement, "type width height", asText);
  const textTrack = (kind, label, language, mode, cues) => Object.assign(new EventTarget(), { kind, label, language, mode, cues, activeCues: cues && [], addCue() {}, removeCue() {} });
  Object.defineProperty(HTMLTrackElement.prototype, "track", {
    configurable: true,
    get() {
      const read = (name) => this.getAttribute(name) || "";
      return cached(this, "track", () => textTrack(read("kind") || "subtitles", read("label"), read("srclang"), this.hasAttribute("default") ? "showing" : "disabled", null));
    },
  });
  reflect(HTMLTrackElement, "src", asUrl);
  reflect(HTMLTrackElement, "kind label srclang", asText);
  reflect(HTMLDataElement, "value", asText);
  reflect(HTMLTimeElement, "dateTime", asText);
  reflect(HTMLQuoteElement, "cite", asUrl);
  reflect(HTMLTableColElement, "span", asNumber);
  mix(HTMLDataListElement, { get options() { return this.querySelectorAll("option"); } });

  const HTMLAnchorElement = html("a");
  const HTMLAreaElement = html("area", HTMLAnchorElement);
  reflect(HTMLAnchorElement, "target rel download hreflang type ping referrerPolicy", asText);
  reflect(HTMLAnchorElement, "href", asUrl);
  const linked = (index, change) => ({
    configurable: true,
    enumerable: true,
    get() {
      const parts = this.hasAttribute("href") && native.url(this.getAttribute("href"), native.base());
      return parts ? parts[index] : "";
    },
    set(value) {
      const url = new URL(this.href);
      url[change] = value;
      this.href = url.href;
    },
  });
  ["", "origin", "protocol", "host", "hostname", "port", "pathname", "search", "hash"].forEach((name, index) => {
    if (name) Object.defineProperty(HTMLAnchorElement.prototype, name, linked(index, name));
  });
  mix(HTMLAnchorElement, {
    toString() { return this.href; },
    get text() { return this.textContent; },
    set text(value) { this.textContent = value; },
    get relList() { return cached(this, "rel", () => new DOMTokenList(this, "rel")); },
  });

  const HTMLImageElement = html("img");
  reflect(HTMLImageElement, "alt srcset sizes loading decoding crossOrigin useMap referrerPolicy fetchPriority", asText);
  reflect(HTMLImageElement, "src", asUrl);
  mix(HTMLImageElement, {
    get width() { return this.offsetWidth || parseInt(this.getAttribute("width"), 10) || this.naturalWidth; },
    set width(value) { this.setAttribute("width", value); },
    get height() { return this.offsetHeight || parseInt(this.getAttribute("height"), 10) || this.naturalHeight; },
    set height(value) { this.setAttribute("height", value); },
    get naturalWidth() { return (native.picture(this) || [0, 0])[0]; },
    get naturalHeight() { return (native.picture(this) || [0, 0])[1]; },
    get complete() { return !this.getAttribute("src") || native.picture(this) !== null; },
    get currentSrc() { return this.src; },
    decode() { return Promise.resolve(); },
  });
  const Image = function Image(width, height) {
    const image = document.createElement("img");
    if (width !== undefined) image.width = width;
    if (height !== undefined) image.height = height;
    return image;
  };
  Image.prototype = HTMLImageElement.prototype;

  const HTMLScriptElement = html("script");
  reflect(HTMLScriptElement, "type charset integrity crossOrigin fetchPriority", asText);
  reflect(HTMLScriptElement, "async defer noModule", asFlag);
  reflect(HTMLScriptElement, "src", asUrl);
  mix(HTMLScriptElement, {
    get text() { return this.textContent; },
    set text(value) { this.textContent = value; },
  });
  hidden(HTMLScriptElement, { supports(kind) { return ["classic", "module", "importmap"].includes(kind); } });
  const HTMLLinkElement = html("link");
  reflect(HTMLLinkElement, "rel type media as hreflang integrity crossOrigin sizes fetchPriority", asText);
  reflect(HTMLLinkElement, "disabled", asFlag);
  reflect(HTMLLinkElement, "href", asUrl);
  mix(HTMLLinkElement, {
    get relList() { return cached(this, "rel", () => new DOMTokenList(this, "rel")); },
    get sheet() { return null; },
  });
  class CSSRule {
    constructor(text) { Object.defineProperty(this, TOKEN, { value: { text: text.trim() } }); }
    get cssText() { return this[TOKEN].text; }
    get type() { return this instanceof CSSStyleRule ? 1 : 4; }
    get parentRule() { return null; }
  }
  class CSSStyleRule extends CSSRule {
    constructor(text) {
      super(text);
      const at = text.indexOf("{");
      const own = this[TOKEN];
      own.selector = text.slice(0, at).trim();
      const holder = { text: text.slice(at + 1, text.lastIndexOf("}")).trim() };
      holder.getAttribute = () => holder.text;
      holder.setAttribute = (name, value) => { holder.text = value; };
      holder.removeAttribute = () => { holder.text = ""; };
      own.style = new CSSStyleDeclaration(holder, false);
    }
    get selectorText() { return this[TOKEN].selector; }
    get style() { return this[TOKEN].style; }
    get cssText() { return this[TOKEN].selector + " { " + this[TOKEN].style.cssText + " }"; }
  }
  const makeRule = (text) => (/^\s*@/.test(text) || !text.includes("{") ? new CSSRule(text) : new CSSStyleRule(text));
  const splitRules = (text) => {
    const out = [];
    text = text.replace(/\/\*[^]*?\*\//g, "");
    let depth = 0;
    let from = 0;
    let quote = "";
    for (let at = 0; at < text.length; at++) {
      const letter = text[at];
      if (letter === "\\") at++;
      else if (quote) quote = letter === quote ? "" : quote;
      else if (letter === '"' || letter === "'") quote = letter;
      else if (letter === "{") depth++;
      else if ((letter === "}" && --depth <= 0) || (letter === ";" && depth === 0)) {
        depth = 0;
        out.push(text.slice(from, at + 1));
        from = at + 1;
      }
    }
    return out;
  };
  class CSSStyleSheet {
    constructor() {
      this.cssRules = [];
      this.disabled = false;
      this.ownerNode = null;
      this.ownerRule = this.parentStyleSheet = this.href = null;
      this.type = "text/css";
      Object.defineProperty(this, TOKEN, { value: { id: null } });
    }
    get rules() { return this.cssRules; }
    insertRule(rule, index = 0) {
      this.cssRules.splice(index, 0, makeRule(String(rule)));
      const owner = this.ownerNode;
      if (owner) owner.insertBefore(document.createTextNode(rule), owner.childNodes[index] || null);
      else fillSheet(this);
      return index;
    }
    addRule(selector, style, index = this.cssRules.length) { return this.insertRule(selector + "{" + style + "}", index); }
    deleteRule(index) {
      this.cssRules.splice(index, 1);
      const owner = this.ownerNode;
      if (!owner) fillSheet(this);
      else if (owner.childNodes.length === this.cssRules.length + 1) owner.childNodes[index].remove();
      else owner.textContent = this.cssRules.map((rule) => rule.cssText).join("\n");
    }
    replaceSync(text) {
      this.cssRules = splitRules(String(text)).map(makeRule);
      fillSheet(this);
    }
    replace(text) {
      this.replaceSync(text);
      return Promise.resolve(this);
    }
  }
  const fillSheet = (sheet) => { sheet[TOKEN].id = native.sheet(sheet[TOKEN].id, sheet.cssRules.map((rule) => rule.cssText).join("\n")); };
  const ConstructedSheet = function (init) {
    const sheet = Reflect.construct(CSSStyleSheet, [], new.target || CSSStyleSheet);
    fillSheet(sheet);
    if (init && init.media) sheet.media = init.media;
    return sheet;
  };
  ConstructedSheet.prototype = CSSStyleSheet.prototype;
  const HTMLStyleElement = html("style");
  reflect(HTMLStyleElement, "media type", asText);
  mix(HTMLStyleElement, {
    get sheet() {
      return cached(this, "sheet", () => {
        const sheet = new CSSStyleSheet();
        sheet.ownerNode = this;
        sheet.cssRules = splitRules(this.textContent).map(makeRule);
        return sheet;
      });
    },
  });
  const HTMLTemplateElement = html("template");
  mix(HTMLTemplateElement, {
    get content() {
      const known = this[STATE] && this[STATE].content;
      const content = native.content(this, known);
      cached(this, "content", () => content);
      return content;
    },
  });

  const HTMLTableRowElement = html("tr");
  const HTMLTableElement = html("table");
  mix(HTMLTableRowElement, {
    get cells() { return this.querySelectorAll(":scope > td, :scope > th"); },
    get rowIndex() { return this.closest("table").rows.indexOf(this); },
    insertCell(index = -1) {
      const cell = document.createElement("td");
      return this.insertBefore(cell, index < 0 ? null : this.cells[index] || null);
    },
  });
  const rows = {
    get rows() { return this.querySelectorAll(this.tagName === "TABLE" ? "tr" : ":scope > tr"); },
    insertRow(index = -1) {
      const row = document.createElement("tr");
      const body = this.tagName === "TABLE" ? this.tBodies[0] || this.appendChild(document.createElement("tbody")) : this;
      return body.insertBefore(row, index < 0 ? null : body.rows[index] || null);
    },
    deleteRow(index) { this.rows[index].remove(); },
  };
  mix(HTMLTableElement, rows);
  mix(HTMLTableSectionElement, rows);
  mix(HTMLTableElement, {
    get tBodies() { return this.querySelectorAll(":scope > tbody"); },
    get tHead() { return this.querySelector(":scope > thead"); },
    get tFoot() { return this.querySelector(":scope > tfoot"); },
    get caption() { return this.querySelector(":scope > caption"); },
  });

  const HTMLFormElement = html("form");
  reflect(HTMLFormElement, "method name target enctype acceptCharset:accept-charset autocomplete", asText);
  reflect(HTMLFormElement, "noValidate", asFlag);
  mix(HTMLFormElement, {
    get action() { return this.hasAttribute("action") ? asUrl("action").get.call(this) : document.URL; },
    set action(value) { this.setAttribute("action", value); },
    get elements() {
      const scope = this.isConnected ? document : this;
      const list = scope.querySelectorAll("input, select, textarea, button").filter((item) => item.form === this);
      for (const item of list) {
        for (const name of [item.name, item.id]) if (name && !(name in list)) list[name] = item;
      }
      list.namedItem = (name) => list.find((item) => item.name === name || item.id === name) || null;
      return list;
    },
    get length() { return this.elements.length; },
    submit() { native.submit(this, null); },
    requestSubmit(button) {
      if (send(this, new SubmitEvent("submit", { bubbles: true, cancelable: true, submitter: button || null }))) native.submit(this, button || null);
    },
    reset() {
      if (!send(this, new Event("reset", { bubbles: true, cancelable: true }))) return;
      for (const item of this.elements) {
        if ("defaultValue" in item) item.value = item.defaultValue;
        if ("defaultChecked" in item) item.checked = item.defaultChecked;
      }
    },
    checkValidity() { return [...this.elements].filter((item) => item.checkValidity && !item.checkValidity()).length === 0; },
    reportValidity() { return this.checkValidity(); },
  });
  const complaints = new WeakMap();
  const unchecked = ["hidden", "button", "reset", "image"];
  const addresses = {
    email: /^[^\s@]+@[^\s@]+$/,
    url: /^[a-z][a-z0-9+.-]*:\S*$/i,
  };
  const patternOf = (element) => {
    const source = element.getAttribute("pattern");
    if (source === null) return null;
    try { return new RegExp("^(?:" + source + ")$", "u"); } catch { return null; }
  };
  const isLeftEmpty = (element, value) => {
    if (element.type === "checkbox") return !element.checked;
    if (element.type !== "radio") return value === "";
    const group = (element.form || document).querySelectorAll('input[type="radio"]');
    return ![...group].some((other) => other.name === element.name && other.checked);
  };
  const validityOf = (element) => {
    const value = String(element.value ?? ""), filled = value !== "", number = Number(value);
    const pattern = element.localName === "input" ? patternOf(element) : null;
    const beyond = (name, is) => filled && element.hasAttribute(name) && is(Number(element.getAttribute(name)));
    const flags = {
      valueMissing: element.hasAttribute("required") && isLeftEmpty(element, value),
      typeMismatch: filled && element.type in addresses && !addresses[element.type].test(value),
      patternMismatch: filled && pattern !== null && !pattern.test(value),
      tooLong: false,
      tooShort: false,
      rangeUnderflow: beyond("min", (limit) => number < limit),
      rangeOverflow: beyond("max", (limit) => number > limit),
      stepMismatch: false,
      badInput: false,
      customError: complaints.has(element),
    };
    return { ...flags, valid: !Object.values(flags).some(Boolean) };
  };
  const control = {
    get form() { return native.formOf(this); },
    get labels() { return this.id ? document.querySelectorAll('label[for="' + CSS.escape(this.id) + '"]') : []; },
    get validity() { return validityOf(this); },
    get validationMessage() {
      if (!this.willValidate || this.validity.valid) return "";
      return complaints.get(this) || "Please fill in this field correctly.";
    },
    get willValidate() {
      return !this.hasAttribute("disabled") && !this.hasAttribute("readonly") && !unchecked.includes(this.type);
    },
    checkValidity() {
      if (!this.willValidate || this.validity.valid) return true;
      send(this, new Event("invalid", { cancelable: true }));
      return false;
    },
    reportValidity() { return this.checkValidity(); },
    setCustomValidity(message) {
      if (String(message)) complaints.set(this, String(message));
      else complaints.delete(this);
    },
  };
  const marked = { node: null, range: null };
  const markOf = (element) => {
    if (marked.node === element) return marked.range;
    const length = element.value.length;
    return native.marked(element) || [length, length];
  };
  const typed = {
    get value() { return native.value(this); },
    set value(value) { native.value(this, value === null || value === undefined ? "" : value); },
    select() {
      this.focus();
      this.setSelectionRange(0, this.value.length);
    },
    get selectionStart() { return markOf(this)[0]; },
    set selectionStart(value) { this.setSelectionRange(value, Math.max(value, this.selectionEnd)); },
    get selectionEnd() { return markOf(this)[1]; },
    set selectionEnd(value) { this.setSelectionRange(Math.min(value, this.selectionStart), value); },
    get selectionDirection() { return "none"; },
    setSelectionRange(start, end) {
      const length = this.value.length;
      const last = Math.min(Math.max(Number(end) || 0, 0), length);
      const first = Math.min(Math.max(Number(start) || 0, 0), last);
      marked.node = this;
      marked.range = [first, last];
      native.mark(this, first, last);
    },
  };
  const HTMLInputElement = html("input");
  const HTMLTextAreaElement = html("textarea");
  const HTMLSelectElement = html("select");
  const HTMLButtonElement = html("button");
  const HTMLOptionElement = html("option");
  const HTMLOptGroupElement = html("optgroup");
  const HTMLOutputElement = html("output");
  const HTMLProgressElement = html("progress meter");
  for (const type of [HTMLInputElement, HTMLTextAreaElement, HTMLSelectElement, HTMLButtonElement]) {
    mix(type, control);
    reflect(type, "name autocomplete", asText);
    reflect(type, "disabled required", asFlag);
  }
  for (const type of [HTMLInputElement, HTMLTextAreaElement]) {
    mix(type, typed);
    reflect(type, "placeholder inputMode", asText);
    reflect(type, "readOnly", asFlag);
    reflect(type, "maxLength minLength size", asNumber);
  }
  reflect(HTMLInputElement, "min max step pattern accept alt formAction", asText);
  reflect(HTMLInputElement, "src", asUrl);
  reflect(HTMLInputElement, "multiple defaultChecked:checked", asFlag);
  reflect(HTMLInputElement, "defaultValue:value", asText);
  mix(HTMLInputElement, {
    get type() { return (this.getAttribute("type") || "text").toLowerCase(); },
    set type(value) { this.setAttribute("type", value); },
    get checked() { return native.checked(this); },
    set checked(value) { native.checked(this, !!value); },
    get valueAsNumber() { return parseFloat(this.value); },
    get files() { return this.type === "file" ? filesOf(this) : null; },
    get list() { return document.getElementById(this.getAttribute("list") || ""); },
    indeterminate: false,
  });
  mix(HTMLTextAreaElement, {
    get type() { return "textarea"; },
    get defaultValue() { return this.textContent; },
    set defaultValue(value) { this.textContent = value; },
    get textLength() { return this.value.length; },
  });
  reflect(HTMLTextAreaElement, "rows cols", asNumber);
  mix(HTMLButtonElement, {
    get type() { return (this.getAttribute("type") || "submit").toLowerCase(); },
    set type(value) { this.setAttribute("type", value); },
  });
  reflect(HTMLButtonElement, "value formAction", asText);
  mix(HTMLSelectElement, {
    get type() { return this.multiple ? "select-multiple" : "select-one"; },
    get value() { return native.value(this); },
    set value(value) { native.value(this, value); },
    get options() { return this.querySelectorAll("option"); },
    get length() { return this.options.length; },
    get selectedOptions() { return this.options.filter((option) => option.selected); },
    get selectedIndex() { return this.options.findIndex((option) => option.selected); },
    set selectedIndex(index) { this.options.forEach((option, i) => (option.selected = i === index)); },
    add(option, before = null) { this.insertBefore(option, typeof before === "number" ? this.options[before] || null : before); },
    item(index) { return this.options[index] || null; },
  });
  reflect(HTMLSelectElement, "multiple", asFlag);
  reflect(HTMLSelectElement, "size", asNumber);
  mix(HTMLOptionElement, {
    get value() { return native.value(this); },
    set value(value) { this.setAttribute("value", value); },
    get text() { return this.textContent.trim().replace(/\s+/g, " "); },
    set text(value) { this.textContent = value; },
    get selected() { return native.option(this); },
    set selected(value) { native.option(this, !!value); },
    get index() { return this.closest("select").options.indexOf(this); },
    get form() { return native.formOf(this); },
  });
  reflect(HTMLOptionElement, "label", asText);
  reflect(HTMLOptionElement, "disabled defaultSelected:selected", asFlag);
  const Option = function Option(text = "", value, isDefault, isSelected) {
    const option = document.createElement("option");
    option.textContent = text;
    if (value !== undefined) option.value = value;
    if (isDefault || isSelected) option.selected = true;
    return option;
  };
  Option.prototype = HTMLOptionElement.prototype;
  mix(HTMLOutputElement, {
    get value() { return this.textContent; },
    set value(value) { this.textContent = value; },
  });
  reflect(HTMLProgressElement, "value max", asNumber);

  const HTMLIFrameElement = html("iframe");
  reflect(HTMLIFrameElement, "name srcdoc sandbox allow width height loading", asText);
  reflect(HTMLIFrameElement, "src", asUrl);
  mix(HTMLIFrameElement, {
    get contentWindow() {
      const window = native.embedded(this);
      if (window !== null) return windowOf(window);
      return this.isConnected ? emptyWindowOf(this) : null;
    },
    get contentDocument() { return native.embedded(this) === null && this.isConnected ? emptyWindowOf(this).document : null; },
    getSVGDocument() { return null; },
  });
  const HTMLCanvasElement = html("canvas");
  const canvasSide = (name, natural) => ({
    get() {
      const value = parseInt(this.getAttribute(name), 10);
      return value >= 0 ? value : natural;
    },
    set(value) {
      this.setAttribute(name, Math.max(0, Math.trunc(value) || 0));
      if (contexts.has(this)) native.glSize(this);
    },
  });
  const contexts = new WeakMap();
  reflect(HTMLCanvasElement, "width", () => canvasSide("width", 300));
  reflect(HTMLCanvasElement, "height", () => canvasSide("height", 150));

  const GL = {
    DEPTH_BUFFER_BIT: 256, STENCIL_BUFFER_BIT: 1024, COLOR_BUFFER_BIT: 16384, POINTS: 0, LINES: 1, LINE_LOOP: 2, LINE_STRIP: 3, TRIANGLES: 4,
    TRIANGLE_STRIP: 5, TRIANGLE_FAN: 6, ZERO: 0, ONE: 1, SRC_COLOR: 768, ONE_MINUS_SRC_COLOR: 769, SRC_ALPHA: 770, ONE_MINUS_SRC_ALPHA: 771,
    DST_ALPHA: 772, ONE_MINUS_DST_ALPHA: 773, DST_COLOR: 774, ONE_MINUS_DST_COLOR: 775, SRC_ALPHA_SATURATE: 776, FUNC_ADD: 32774,
    FUNC_SUBTRACT: 32778, FUNC_REVERSE_SUBTRACT: 32779, CONSTANT_COLOR: 32769, ONE_MINUS_CONSTANT_COLOR: 32770, CONSTANT_ALPHA: 32771,
    ONE_MINUS_CONSTANT_ALPHA: 32772, ARRAY_BUFFER: 34962, ELEMENT_ARRAY_BUFFER: 34963, STREAM_DRAW: 35040, STATIC_DRAW: 35044,
    DYNAMIC_DRAW: 35048, FRONT: 1028, BACK: 1029, FRONT_AND_BACK: 1032, CULL_FACE: 2884, BLEND: 3042, DITHER: 3024, STENCIL_TEST: 2960,
    DEPTH_TEST: 2929, SCISSOR_TEST: 3089, POLYGON_OFFSET_FILL: 32823, SAMPLE_ALPHA_TO_COVERAGE: 32926, SAMPLE_COVERAGE: 32928, NO_ERROR: 0,
    INVALID_ENUM: 1280, INVALID_VALUE: 1281, INVALID_OPERATION: 1282, OUT_OF_MEMORY: 1285, INVALID_FRAMEBUFFER_OPERATION: 1286, CW: 2304,
    CCW: 2305, VIEWPORT: 2978, SCISSOR_BOX: 3088, UNPACK_ALIGNMENT: 3317, PACK_ALIGNMENT: 3333, MAX_TEXTURE_SIZE: 3379, MAX_VIEWPORT_DIMS: 3386,
    TEXTURE_2D: 3553, DONT_CARE: 4352, FASTEST: 4353, NICEST: 4354, GENERATE_MIPMAP_HINT: 33170, BYTE: 5120, UNSIGNED_BYTE: 5121, SHORT: 5122,
    UNSIGNED_SHORT: 5123, INT: 5124, UNSIGNED_INT: 5125, FLOAT: 5126, DEPTH_COMPONENT: 6402, ALPHA: 6406, RGB: 6407, RGBA: 6408, LUMINANCE: 6409,
    LUMINANCE_ALPHA: 6410, UNSIGNED_SHORT_4_4_4_4: 32819, UNSIGNED_SHORT_5_5_5_1: 32820, UNSIGNED_SHORT_5_6_5: 33635, FRAGMENT_SHADER: 35632,
    VERTEX_SHADER: 35633, MAX_VERTEX_ATTRIBS: 34921, MAX_VERTEX_UNIFORM_VECTORS: 36347, MAX_VARYING_VECTORS: 36348,
    MAX_COMBINED_TEXTURE_IMAGE_UNITS: 35661, MAX_VERTEX_TEXTURE_IMAGE_UNITS: 35660, MAX_TEXTURE_IMAGE_UNITS: 34930,
    MAX_FRAGMENT_UNIFORM_VECTORS: 36349, MAX_CUBE_MAP_TEXTURE_SIZE: 34076, MAX_RENDERBUFFER_SIZE: 34024, SHADER_TYPE: 35663, DELETE_STATUS: 35712,
    COMPILE_STATUS: 35713, LINK_STATUS: 35714, VALIDATE_STATUS: 35715, ATTACHED_SHADERS: 35717, ACTIVE_UNIFORMS: 35718, ACTIVE_ATTRIBUTES: 35721,
    SHADING_LANGUAGE_VERSION: 35724, VENDOR: 7936, RENDERER: 7937, VERSION: 7938, NEVER: 512, LESS: 513, EQUAL: 514, LEQUAL: 515, GREATER: 516,
    NOTEQUAL: 517, GEQUAL: 518, ALWAYS: 519, NEAREST: 9728, LINEAR: 9729, NEAREST_MIPMAP_NEAREST: 9984, LINEAR_MIPMAP_NEAREST: 9985,
    NEAREST_MIPMAP_LINEAR: 9986, LINEAR_MIPMAP_LINEAR: 9987, TEXTURE_MAG_FILTER: 10240, TEXTURE_MIN_FILTER: 10241, TEXTURE_WRAP_S: 10242,
    TEXTURE_WRAP_T: 10243, TEXTURE_CUBE_MAP: 34067, TEXTURE_CUBE_MAP_POSITIVE_X: 34069, TEXTURE_CUBE_MAP_NEGATIVE_X: 34070,
    TEXTURE_CUBE_MAP_POSITIVE_Y: 34071, TEXTURE_CUBE_MAP_NEGATIVE_Y: 34072, TEXTURE_CUBE_MAP_POSITIVE_Z: 34073, TEXTURE_CUBE_MAP_NEGATIVE_Z: 34074,
    TEXTURE_BINDING_2D: 32873, TEXTURE_BINDING_CUBE_MAP: 34068, TEXTURE0: 33984, REPEAT: 10497, CLAMP_TO_EDGE: 33071, MIRRORED_REPEAT: 33648,
    FLOAT_VEC2: 35664, FLOAT_VEC3: 35665, FLOAT_VEC4: 35666, INT_VEC2: 35667, INT_VEC3: 35668, INT_VEC4: 35669, BOOL: 35670, FLOAT_MAT2: 35674,
    FLOAT_MAT3: 35675, FLOAT_MAT4: 35676, SAMPLER_2D: 35678, SAMPLER_CUBE: 35680, LOW_FLOAT: 36336, MEDIUM_FLOAT: 36337, HIGH_FLOAT: 36338,
    LOW_INT: 36339, MEDIUM_INT: 36340, HIGH_INT: 36341, FRAMEBUFFER: 36160, RENDERBUFFER: 36161, COLOR_ATTACHMENT0: 36064,
    DEPTH_ATTACHMENT: 36096, STENCIL_ATTACHMENT: 36128, DEPTH_STENCIL_ATTACHMENT: 33306, FRAMEBUFFER_COMPLETE: 36053,
    FRAMEBUFFER_UNSUPPORTED: 36061, DEPTH_COMPONENT16: 33189, STENCIL_INDEX8: 36168, DEPTH_STENCIL: 34041, UNPACK_FLIP_Y_WEBGL: 37440,
    UNPACK_PREMULTIPLY_ALPHA_WEBGL: 37441, CONTEXT_LOST_WEBGL: 37442, UNPACK_COLORSPACE_CONVERSION_WEBGL: 37443, BROWSER_DEFAULT_WEBGL: 37444,
  };
  const glThing = () => class {
    constructor(id) { Object.defineProperty(this, TOKEN, { value: id, writable: true }); }
  };
  const [WebGLBuffer, WebGLTexture, WebGLShader, WebGLProgram, WebGLUniformLocation, WebGLFramebuffer, WebGLRenderbuffer] = Array.from({ length: 7 }, glThing);
  const glId = (thing) => (thing ? thing[TOKEN] || 0 : 0);
  const glLimits = new Map([
    [GL.MAX_TEXTURE_SIZE, 4096], [GL.MAX_CUBE_MAP_TEXTURE_SIZE, 4096], [GL.MAX_RENDERBUFFER_SIZE, 4096], [GL.MAX_VERTEX_ATTRIBS, 16],
    [GL.MAX_VERTEX_UNIFORM_VECTORS, 512], [GL.MAX_FRAGMENT_UNIFORM_VECTORS, 512], [GL.MAX_VARYING_VECTORS, 15], [GL.MAX_TEXTURE_IMAGE_UNITS, 16],
    [GL.MAX_COMBINED_TEXTURE_IMAGE_UNITS, 16], [GL.MAX_VERTEX_TEXTURE_IMAGE_UNITS, 16], [GL.VERSION, "WebGL 1.0"],
    [GL.SHADING_LANGUAGE_VERSION, "WebGL GLSL ES 1.0"], [GL.VENDOR, "WebKit"], [GL.RENDERER, "WebKit WebGL"], [GL.UNPACK_ALIGNMENT, 4],
    [GL.PACK_ALIGNMENT, 4], [3410, 8], [3411, 8], [3412, 8], [3413, 8], [3414, 24], [3415, 0], [32936, 1], [32937, 4],
  ]);
  class WebGLRenderingContext {
    constructor(token, canvas, options) {
      if (token !== TOKEN) illegal();
      Object.defineProperty(this, "canvas", { value: canvas, enumerable: true });
      Object.defineProperty(this, TOKEN, { value: options });
    }
    get drawingBufferWidth() { return this.canvas.width; }
    get drawingBufferHeight() { return this.canvas.height; }
    getContextAttributes() { return { ...this[TOKEN] }; }
    isContextLost() { return false; }
    getSupportedExtensions() { return ["OES_standard_derivatives", "OES_element_index_uint"]; }
    getExtension(name) {
      const isKnown = this.getSupportedExtensions().some((known) => known.toLowerCase() === String(name).toLowerCase());
      return isKnown ? { FRAGMENT_SHADER_DERIVATIVE_HINT_OES: 35723 } : null;
    }
    getParameter(name) {
      if (name === GL.VIEWPORT) return new Int32Array(native.gl(this.canvas, "view", null));
      if (name === GL.MAX_VIEWPORT_DIMS) return new Int32Array([4096, 4096]);
      const known = glLimits.get(name);
      return known === undefined ? null : known;
    }
    getShaderPrecisionFormat(shader, kind) {
      return kind >= GL.LOW_INT ? { rangeMin: 24, rangeMax: 24, precision: 0 } : { rangeMin: 127, rangeMax: 127, precision: 23 };
    }
    getShaderParameter(shader, name) {
      if (name === GL.COMPILE_STATUS) return native.gl(this.canvas, "shaderStatus", null, glId(shader));
      return name === GL.DELETE_STATUS ? false : null;
    }
    getShaderInfoLog(shader) { return native.gl(this.canvas, "shaderLog", null, glId(shader)) || ""; }
    getProgramInfoLog(program) { return native.gl(this.canvas, "programLog", null, glId(program)) || ""; }
    getProgramParameter(program, name) {
      if (name === GL.LINK_STATUS || name === GL.VALIDATE_STATUS) return native.gl(this.canvas, "programStatus", null, glId(program));
      if (name === GL.ACTIVE_ATTRIBUTES) return native.gl(this.canvas, "inputs", null, glId(program));
      if (name === GL.ACTIVE_UNIFORMS) return native.gl(this.canvas, "uniforms", null, glId(program));
      return name === GL.DELETE_STATUS ? false : null;
    }
    getUniformLocation(program, name) {
      const place = native.gl(this.canvas, "getUniformLocation", String(name), glId(program));
      return place === null ? null : new WebGLUniformLocation(place);
    }
    getAttribLocation(program, name) { return native.gl(this.canvas, "getAttribLocation", String(name), glId(program)); }
    bindAttribLocation(program, index, name) { native.gl(this.canvas, "bindAttribLocation", String(name), glId(program), index); }
    shaderSource(shader, source) { native.gl(this.canvas, "shaderSource", String(source), glId(shader)); }
    bufferData(target, data, usage) {
      native.gl(this.canvas, "bufferData", typeof data === "number" ? new Uint8Array(data) : data, target);
    }
    bufferSubData(target, offset, data) { native.gl(this.canvas, "bufferSubData", data, target, offset); }
    texImage2D(target, level, inner, ...rest) {
      const isSource = rest.length < 5;
      const [across, down, pixels] = isSource ? glSource(rest[2]) : [];
      const [width, height, , format, type, data] = isSource ? [across, down, 0, GL.RGBA, GL.UNSIGNED_BYTE, pixels] : rest;
      native.gl(this.canvas, "texture", data || new Uint8Array(0), target, level, format, type, width, height, 0, 0, 0);
    }
    texSubImage2D(target, level, x, y, ...rest) {
      const isSource = rest.length < 4;
      const [across, down, pixels] = isSource ? glSource(rest[2]) : [];
      const [width, height, format, type, data] = isSource ? [across, down, GL.RGBA, GL.UNSIGNED_BYTE, pixels] : rest;
      if (data) native.gl(this.canvas, "texture", data, target, level, format, type, width, height, 1, x, y);
    }
    texParameterf(target, name, value) { this.texParameteri(target, name, value); }
    vertexAttribPointer(index, size, type, isNormal, stride, offset) {
      native.gl(this.canvas, "vertexAttribPointer", null, index, size, type, isNormal ? 1 : 0, stride, offset);
    }
    blendFunc(from, to) { native.gl(this.canvas, "blendFunc", null, from, to, from, to); }
    blendFuncSeparate(from, to, fromAlpha, toAlpha) { native.gl(this.canvas, "blendFunc", null, from, to, fromAlpha, toAlpha); }
    blendEquation(mode) { native.gl(this.canvas, "blendEquation", null, mode, mode); }
    blendEquationSeparate(color, alpha) { native.gl(this.canvas, "blendEquation", null, color, alpha); }
    checkFramebufferStatus() { return GL.FRAMEBUFFER_UNSUPPORTED; }
    getActiveAttrib(program, index) { return glInfo(native.gl(this.canvas, "input", null, glId(program), index)); }
    getActiveUniform(program, index) { return glInfo(native.gl(this.canvas, "uniformAt", null, glId(program), index)); }
  }
  const glInfo = (text) => {
    if (typeof text !== "string") return null;
    const [name, size, type] = text.split(" ");
    return { name, size: Number(size), type: Number(type) };
  };
  const glMethod = (name, run) => Object.defineProperty(WebGLRenderingContext.prototype, name, { value: run, writable: true, configurable: true });
  for (const [name, value] of Object.entries(GL)) {
    for (const owner of [WebGLRenderingContext, WebGLRenderingContext.prototype]) Object.defineProperty(owner, name, { value, enumerable: true });
  }
  for (const name of "drawArrays drawElements clear activeTexture texParameteri pixelStorei enableVertexAttribArray disableVertexAttribArray enable disable isEnabled viewport scissor depthRange clearColor blendColor clearDepth depthMask colorMask depthFunc cullFace frontFace getError".split(" ")) {
    glMethod(name, function call(...values) { return native.gl(this.canvas, name, null, ...values); });
  }
  for (const name of "useProgram compileShader linkProgram attachShader detachShader deleteBuffer deleteTexture deleteShader deleteProgram".split(" ")) {
    glMethod(name, function call(first, second) { native.gl(this.canvas, name, null, glId(first), glId(second)); });
  }
  for (const name of "bindBuffer bindTexture bindFramebuffer bindRenderbuffer".split(" ")) {
    glMethod(name, function call(target, thing) { native.gl(this.canvas, name, null, target, glId(thing)); });
  }
  for (const [name, type] of [["createBuffer", WebGLBuffer], ["createTexture", WebGLTexture], ["createShader", WebGLShader], ["createProgram", WebGLProgram]]) {
    glMethod(name, function call(kind = 0) { return new type(native.gl(this.canvas, name, null, kind)); });
  }
  for (const [name, type] of [["createFramebuffer", WebGLFramebuffer], ["createRenderbuffer", WebGLRenderbuffer]]) {
    glMethod(name, function call() { return new type(native.gl(this.canvas, "createOther", null)); });
  }
  for (const name of "flush finish hint generateMipmap validateProgram stencilFunc stencilFuncSeparate stencilMask stencilMaskSeparate stencilOp stencilOpSeparate clearStencil lineWidth polygonOffset sampleCoverage renderbufferStorage framebufferRenderbuffer framebufferTexture2D deleteFramebuffer deleteRenderbuffer".split(" ")) {
    glMethod(name, function call() {});
  }
  for (const size of [1, 2, 3, 4]) {
    for (const kind of ["f", "i"]) {
      glMethod(`uniform${size}${kind}`, function call(place, ...values) {
        if (place) native.gl(this.canvas, "uniform", new Float32Array(values), glId(place));
      });
      glMethod(`uniform${size}${kind}v`, function call(place, values) {
        if (place) native.gl(this.canvas, "uniform", values instanceof Float32Array ? values : new Float32Array(values), glId(place));
      });
    }
    glMethod(`vertexAttrib${size}f`, function call(index, ...values) {
      native.gl(this.canvas, "vertexAttrib", null, index, ...[...values, ...[0, 0, 0, 1].slice(size)]);
    });
    glMethod(`vertexAttrib${size}fv`, function call(index, values) { this[`vertexAttrib${size}f`](index, ...values); });
    if (size === 1) continue;
    glMethod(`uniformMatrix${size}fv`, function call(place, isTurned, values) {
      if (place) native.gl(this.canvas, "uniform", values instanceof Float32Array ? values : new Float32Array(values), glId(place));
    });
  }
  class DOMMatrixReadOnly {
    constructor(init) {
      const given = typeof init === "string" ? (init.match(/-?[\d.]+(?:e[+-]?\d+)?/gi) || []).map(Number) : Array.from(init || []);
      const flat = given.length === 16 ? [given[0], given[1], given[4], given[5], given[12], given[13]] : given;
      const [a = 1, b = 0, c = 0, d = 1, e = 0, f = 0] = flat;
      Object.assign(this, { a, b, c, d, e, f });
    }
    static fromMatrix(from = {}) {
      return new this([from.a ?? from.m11 ?? 1, from.b ?? from.m12 ?? 0, from.c ?? from.m21 ?? 0, from.d ?? from.m22 ?? 1, from.e ?? from.m41 ?? 0, from.f ?? from.m42 ?? 0]);
    }
    get m11() { return this.a; }
    get m12() { return this.b; }
    get m21() { return this.c; }
    get m22() { return this.d; }
    get m41() { return this.e; }
    get m42() { return this.f; }
    get is2D() { return true; }
    get isIdentity() { return this.a === 1 && this.b === 0 && this.c === 0 && this.d === 1 && this.e === 0 && this.f === 0; }
    multiply(other) {
      const o = DOMMatrixReadOnly.fromMatrix(other);
      const { a, b, c, d, e, f } = this;
      return new DOMMatrix([a * o.a + c * o.b, b * o.a + d * o.b, a * o.c + c * o.d, b * o.c + d * o.d, a * o.e + c * o.f + e, b * o.e + d * o.f + f]);
    }
    translate(x = 0, y = 0) { return this.multiply({ e: x, f: y }); }
    scale(x = 1, y = x) { return this.multiply({ a: x, d: y }); }
    rotate(angle = 0) {
      const [sin, cos] = [Math.sin(angle * Math.PI / 180), Math.cos(angle * Math.PI / 180)];
      return this.multiply({ a: cos, b: sin, c: -sin, d: cos });
    }
    inverse() {
      const { a, b, c, d, e, f } = this;
      const size = a * d - b * c;
      return new DOMMatrix([d / size, -b / size, -c / size, a / size, (c * f - d * e) / size, (b * e - a * f) / size]);
    }
    transformPoint({ x = 0, y = 0 } = {}) { return new DOMPoint(this.a * x + this.c * y + this.e, this.b * x + this.d * y + this.f); }
    toFloat32Array() { return new Float32Array([this.a, this.b, 0, 0, this.c, this.d, 0, 0, 0, 0, 1, 0, this.e, this.f, 0, 1]); }
    toString() { return `matrix(${this.a}, ${this.b}, ${this.c}, ${this.d}, ${this.e}, ${this.f})`; }
  }
  class DOMMatrix extends DOMMatrixReadOnly {}
  for (const name of ["multiply", "translate", "scale", "rotate"]) {
    Object.defineProperty(DOMMatrix.prototype, `${name}Self`, { value(...values) { return Object.assign(this, { ...this[name](...values) }); }, writable: true, configurable: true });
  }
  Object.defineProperty(DOMMatrix.prototype, "invertSelf", { value() { return Object.assign(this, { ...this.inverse() }); }, writable: true, configurable: true });

  const LARGEST_IMAGE = 1 << 24;
  class ImageData {
    constructor(first, second, third) {
      const isGiven = typeof first === "object";
      const width = Math.trunc(isGiven ? second : first);
      const height = Math.trunc(isGiven ? third ?? first.length / 4 / second : second);
      if (!(width > 0 && height > 0 && width * height <= LARGEST_IMAGE)) throw new DOMException("The size of the image is wrong", "IndexSizeError");
      if (isGiven && first.length !== width * height * 4) throw new DOMException("The data does not fit the size", "InvalidStateError");
      const data = isGiven ? first : new Uint8ClampedArray(width * height * 4);
      for (const [name, value] of Object.entries({ data, width, height, colorSpace: "srgb" })) Object.defineProperty(this, name, { value, enumerable: true });
    }
  }

  const DRAW = Object.fromEntries("save restore transform setTransform alpha lineWidth smooth dashes begin close move line quad cubic arc fill stroke clip fillRect clearRect strokeRect aside back".split(" ").map((name, index) => [name, index]));
  const PAINT = Symbol("paint");
  const TURN = Math.PI * 2;
  const areFinite = (values) => {
    for (const value of values) if (!Number.isFinite(+value)) return false;
    return true;
  };
  const sweepOf = (from, to, isBack) => {
    const way = isBack ? from - to : to - from;
    if (way >= TURN) return isBack ? from - TURN : from + TURN;
    const part = ((way % TURN) + TURN) % TURN;
    return isBack ? from - part : from + part;
  };
  const pathMethods = {
    closePath() { this[PAINT](DRAW.close); },
    moveTo(x, y) { this[PAINT](DRAW.move, x, y); },
    lineTo(x, y) { this[PAINT](DRAW.line, x, y); },
    quadraticCurveTo(a, b, x, y) { this[PAINT](DRAW.quad, a, b, x, y); },
    bezierCurveTo(a, b, c, d, x, y) { this[PAINT](DRAW.cubic, a, b, c, d, x, y); },
    arc(x, y, radius, from, to, isBack = false) { this.ellipse(x, y, radius, radius, 0, from, to, isBack); },
    ellipse(x, y, rx, ry, turn, from, to, isBack = false) {
      if (rx < 0 || ry < 0) throw new DOMException("The radius is negative", "IndexSizeError");
      this[PAINT](DRAW.arc, x, y, rx, ry, turn, from, sweepOf(+from, +to, isBack));
    },
    arcTo(x1, y1, x2, y2, radius) {
      if (radius < 0) throw new DOMException("The radius is negative", "IndexSizeError");
      const [x0, y0] = this[TOKEN].at || [x1, y1];
      const [ax, ay, bx, by] = [x0 - x1, y0 - y1, x2 - x1, y2 - y1];
      const [first, second] = [Math.hypot(ax, ay), Math.hypot(bx, by)];
      const cross = ax * by - ay * bx;
      if (!first || !second || !radius || Math.abs(cross) < 1e-6 * first * second) return this.lineTo(x1, y1);
      const angle = Math.acos(Math.max(-1, Math.min(1, (ax * bx + ay * by) / first / second)));
      const reach = radius / Math.tan(angle / 2);
      const [sx, sy, ex, ey] = [x1 + ax / first * reach, y1 + ay / first * reach, x1 + bx / second * reach, y1 + by / second * reach];
      const side = cross > 0 ? 1 : -1;
      const [cx, cy] = [sx - ay / first * radius * side, sy + ax / first * radius * side];
      this.arc(cx, cy, radius, Math.atan2(sy - cy, sx - cx), Math.atan2(ey - cy, ex - cx), side > 0);
    },
    rect(x, y, width, height) {
      this.moveTo(x, y);
      this.lineTo(x + width, y);
      this.lineTo(x + width, y + height);
      this.lineTo(x, y + height);
      this.closePath();
    },
    roundRect(x, y, width, height, radii = 0) {
      const given = (Array.isArray(radii) ? radii : [radii]).map((radius) => (typeof radius === "object" ? radius.x : +radius) || 0);
      const [a, b = a, c = a, d = b] = given;
      const most = Math.min(1, ...[[a + b, width], [c + d, width], [a + d, height], [b + c, height]].map(([sum, side]) => (sum ? Math.abs(side) / sum : 1)));
      const [tl, tr, br, bl] = [a, b, c, d].map((radius) => radius * most);
      this.moveTo(x + tl, y);
      this.lineTo(x + width - tr, y);
      if (tr) this.arc(x + width - tr, y + tr, tr, -Math.PI / 2, 0);
      this.lineTo(x + width, y + height - br);
      if (br) this.arc(x + width - br, y + height - br, br, 0, Math.PI / 2);
      this.lineTo(x + bl, y + height);
      if (bl) this.arc(x + bl, y + height - bl, bl, Math.PI / 2, Math.PI);
      this.lineTo(x, y + tl);
      if (tl) this.arc(x + tl, y + tl, tl, Math.PI, Math.PI * 1.5);
      this.closePath();
    },
  };
  const endOf = (op, values) => {
    if (op !== DRAW.arc) return values.length > 1 ? values.slice(-2).map(Number) : null;
    const [x, y, rx, ry, turn, , to] = values;
    const [px, py] = [rx * Math.cos(to), ry * Math.sin(to)];
    return [x + px * Math.cos(turn) - py * Math.sin(turn), y + px * Math.sin(turn) + py * Math.cos(turn)];
  };
  class Path2D {
    constructor(from) {
      const steps = from instanceof Path2D ? from[TOKEN].steps.slice() : from === undefined ? [] : [[null, String(from)]];
      Object.defineProperty(this, TOKEN, { value: { steps, at: null } });
    }
    [PAINT](op, ...values) {
      if (!areFinite(values)) return;
      this[TOKEN].steps.push([op, ...values]);
      this[TOKEN].at = endOf(op, values) || this[TOKEN].at;
    }
    addPath(path, matrix) {
      const { a, b, c, d, e, f } = DOMMatrixReadOnly.fromMatrix(matrix);
      this[TOKEN].steps.push([DRAW.save], [DRAW.transform, a, b, c, d, e, f], ...path[TOKEN].steps, [DRAW.restore]);
    }
  }
  class CanvasGradient {
    constructor(token, kind, numbers) {
      if (token !== TOKEN) illegal();
      Object.defineProperty(this, TOKEN, { value: { text: [kind, ...numbers].join(" ") } });
    }
    addColorStop(at, color) {
      if (!(at >= 0 && at <= 1)) throw new DOMException("The place of the colour is wrong", "IndexSizeError");
      this[TOKEN].text += `;${+at} ${String(color).replace(/;/g, "")}`;
    }
  }
  class CanvasPattern {
    constructor(token, source, repeat) {
      if (token !== TOKEN) illegal();
      Object.defineProperty(this, TOKEN, { value: { source, repeat } });
    }
    setTransform() {}
  }
  class TextMetrics {}
  const holderOf = (source) => (source instanceof ImageBitmap || source instanceof OffscreenCanvas ? source[TOKEN] : source);
  const sizeOf = (source) => (source instanceof HTMLImageElement ? [source.naturalWidth, source.naturalHeight] : [source.width, source.height]);
  const isDrawable = (source) => source instanceof HTMLImageElement || source instanceof HTMLCanvasElement;
  const checkedSource = (source) => {
    const holder = holderOf(source);
    if (!holder) throw new TypeError("This cannot be drawn");
    return isDrawable(holder) ? holder : null;
  };
  const refuseTainted = () => { throw new DOMException("The canvas holds a picture of another site", "SecurityError"); };
  const plainLook = () => ({
    fillStyle: "#000000", strokeStyle: "#000000", globalAlpha: 1, lineWidth: 1, lineCap: "butt", lineJoin: "miter", miterLimit: 10, lineDashOffset: 0, dashes: [],
    font: "10px sans-serif", textAlign: "start", textBaseline: "alphabetic", direction: "inherit", letterSpacing: "0px", wordSpacing: "0px", fontKerning: "auto",
    globalCompositeOperation: "source-over", imageSmoothingEnabled: true, imageSmoothingQuality: "low", shadowColor: "rgba(0, 0, 0, 0)", shadowBlur: 0,
    shadowOffsetX: 0, shadowOffsetY: 0, filter: "none", matrix: [1, 0, 0, 1, 0, 0],
  });
  const multiplied = ([a, b, c, d, e, f], [g, h, i, j, k, l]) => [a * g + c * h, b * g + d * h, a * i + c * j, b * i + d * j, a * k + c * l + e, b * k + d * l + f];
  class CanvasRenderingContext2D {
    constructor(token, canvas, options) {
      if (token !== TOKEN) illegal();
      Object.defineProperty(this, "canvas", { value: canvas[TOKEN] || canvas, enumerable: true });
      Object.defineProperty(this, TOKEN, { value: { node: canvas, look: plainLook(), saved: [], at: null, options } });
    }
    [PAINT](op, ...values) {
      if (!areFinite(values)) return;
      const own = this[TOKEN];
      native.draw(own.node, op, ...values);
      if (op >= DRAW.move && op <= DRAW.arc) own.at = endOf(op, values);
    }
    save() {
      const own = this[TOKEN];
      own.saved.push({ ...own.look });
      this[PAINT](DRAW.save);
    }
    restore() {
      const own = this[TOKEN];
      if (!own.saved.length) return;
      own.look = own.saved.pop();
      this[PAINT](DRAW.restore);
    }
    reset() { native.glSize(this[TOKEN].node); }
    transform(...values) {
      if (!areFinite(values)) return;
      const { look } = this[TOKEN];
      look.matrix = multiplied(look.matrix, values.map(Number));
      this[PAINT](DRAW.transform, ...values.slice(0, 6));
    }
    setTransform(first, ...rest) {
      const { a, b, c, d, e, f } = DOMMatrixReadOnly.fromMatrix(first);
      const values = rest.length ? [first, ...rest].slice(0, 6) : [a, b, c, d, e, f];
      if (!areFinite(values)) return;
      this[TOKEN].look.matrix = values.map(Number);
      this[PAINT](DRAW.setTransform, ...values);
    }
    resetTransform() { this.setTransform(1, 0, 0, 1, 0, 0); }
    getTransform() { return new DOMMatrix(this[TOKEN].look.matrix); }
    translate(x, y) { this.transform(1, 0, 0, 1, x, y); }
    scale(x, y) { this.transform(x, 0, 0, y, 0, 0); }
    rotate(angle) {
      const [sin, cos] = [Math.sin(angle), Math.cos(angle)];
      this.transform(cos, sin, -sin, cos, 0, 0);
    }
    beginPath() {
      this[TOKEN].at = null;
      this[PAINT](DRAW.begin);
    }
    #along(path, run) {
      if (!(path instanceof Path2D)) return run(path);
      const { node } = this[TOKEN];
      native.draw(node, DRAW.aside);
      for (const [op, ...values] of path[TOKEN].steps) {
        if (op === null) native.drawTune(node, "path", values[0]);
        else native.draw(node, op, ...values);
      }
      const result = run();
      native.draw(node, DRAW.back);
      return result;
    }
    fill(path, rule) { this.#along(path, (own) => this[PAINT](DRAW.fill, (own || rule) === "evenodd" ? 1 : 0)); }
    clip(path, rule) { this.#along(path, (own) => this[PAINT](DRAW.clip, (own || rule) === "evenodd" ? 1 : 0)); }
    stroke(path) { this.#along(path, () => this[PAINT](DRAW.stroke)); }
    isPointInPath(...values) {
      const path = values[0] instanceof Path2D ? values.shift() : undefined;
      return this.#along(path, () => native.drawHits(this[TOKEN].node, values[0], values[1], values[2] === "evenodd", false));
    }
    isPointInStroke(...values) {
      const path = values[0] instanceof Path2D ? values.shift() : undefined;
      return this.#along(path, () => native.drawHits(this[TOKEN].node, values[0], values[1], false, true));
    }
    fillRect(x, y, width, height) { this[PAINT](DRAW.fillRect, x, y, width, height); }
    clearRect(x, y, width, height) { this[PAINT](DRAW.clearRect, x, y, width, height); }
    strokeRect(x, y, width, height) { this[PAINT](DRAW.strokeRect, x, y, width, height); }
    setLineDash(list) {
      const dashes = Array.from(list, Number);
      if (dashes.some((dash) => !(dash >= 0 && dash < Infinity))) return;
      this[TOKEN].look.dashes = dashes.length % 2 ? [...dashes, ...dashes] : dashes;
      this.#dash();
    }
    getLineDash() { return this[TOKEN].look.dashes.slice(); }
    #dash() { this[PAINT](DRAW.dashes, this[TOKEN].look.lineDashOffset, ...this[TOKEN].look.dashes); }
    get lineDashOffset() { return this[TOKEN].look.lineDashOffset; }
    set lineDashOffset(value) {
      if (!Number.isFinite(+value)) return;
      this[TOKEN].look.lineDashOffset = +value;
      this.#dash();
    }
    createLinearGradient(...numbers) { return new CanvasGradient(TOKEN, "linear", numbers.slice(0, 4).map(Number)); }
    createRadialGradient(...numbers) { return new CanvasGradient(TOKEN, "radial", numbers.slice(0, 6).map(Number)); }
    createConicGradient(...numbers) { return new CanvasGradient(TOKEN, "conic", numbers.slice(0, 3).map(Number)); }
    createPattern(source, repeat) {
      const holder = checkedSource(source);
      return holder && new CanvasPattern(TOKEN, holder, repeat || "repeat");
    }
    #write(text, x, y, most, isStroke) {
      if (!areFinite([x, y]) || (most !== undefined && !(most > 0))) return;
      const { node, look } = this[TOKEN];
      const line = String(text).replace(/[\t\n\f\r]/g, " ");
      const [width, up, down] = native.measureText(node, line);
      const across = Math.min(width, most ?? width);
      const left = { center: across / 2, right: across, end: across }[look.textAlign] || 0;
      const shift = { top: up, hanging: up * 0.8, middle: (up - down) / 2, bottom: -down, ideographic: -down }[look.textBaseline] || 0;
      native.drawText(node, line, isStroke, x - left, +y + shift, most ?? 0);
    }
    fillText(text, x, y, most) { this.#write(text, x, y, most, false); }
    strokeText(text, x, y, most) { this.#write(text, x, y, most, true); }
    measureText(text) {
      const { node, look } = this[TOKEN];
      const [width, up, down] = native.measureText(node, String(text));
      const left = { center: width / 2, right: width, end: width }[look.textAlign] || 0;
      return Object.assign(new TextMetrics(), {
        width, actualBoundingBoxLeft: left, actualBoundingBoxRight: width - left, fontBoundingBoxAscent: up, fontBoundingBoxDescent: down,
        actualBoundingBoxAscent: up, actualBoundingBoxDescent: down, emHeightAscent: up, emHeightDescent: down, alphabeticBaseline: 0, hangingBaseline: up * 0.8, ideographicBaseline: -down,
      });
    }
    drawImage(source, ...values) {
      const holder = checkedSource(source);
      if (!holder || !areFinite(values)) return;
      const [width, height] = sizeOf(source);
      if (!width || !height) return;
      const [sx, sy, sw, sh, x, y, w = width, h = height] = values.length > 4 ? values : [0, 0, width, height, ...values];
      native.drawPicture(this[TOKEN].node, holder, sx, sy, sw, sh, x, y, w, h);
    }
    createImageData(first, second) { return typeof first === "object" ? new ImageData(first.width, first.height) : new ImageData(Math.abs(first), Math.abs(second)); }
    getImageData(x, y, width, height) {
      const [w, h] = [Math.trunc(Math.abs(width)), Math.trunc(Math.abs(height))];
      const image = new ImageData(w, h);
      const bytes = native.drawRead(this[TOKEN].node, Math.trunc(width < 0 ? x - w : x), Math.trunc(height < 0 ? y - h : y), w, h);
      if (!bytes) refuseTainted();
      image.data.set(bytes);
      return image;
    }
    putImageData(image, x, y, left = 0, top = 0, width = image.width, height = image.height) {
      const [from, down] = [Math.max(0, left), Math.max(0, top)];
      const [right, bottom] = [Math.min(image.width, left + width), Math.min(image.height, top + height)];
      if (right > from && bottom > down) native.drawPut(this[TOKEN].node, image.data, image.width, Math.trunc(x), Math.trunc(y), from, down, right - from, bottom - down);
    }
    getContextAttributes() { return { alpha: this[TOKEN].options.alpha !== false, colorSpace: "srgb", desynchronized: false, willReadFrequently: false }; }
    isContextLost() { return false; }
    drawFocusIfNeeded() {}
  }
  mix(Path2D, pathMethods);
  mix(CanvasRenderingContext2D, pathMethods);
  const lookProperty = (name, apply) => Object.defineProperty(CanvasRenderingContext2D.prototype, name, {
    get() { return this[TOKEN].look[name]; },
    set(value) {
      const { look, node } = this[TOKEN];
      if (look[name] === value && typeof value !== "object") return;
      const known = apply.call(this, value, node, look);
      if (known !== undefined && known !== null) look[name] = known;
    },
    enumerable: true, configurable: true,
  });
  for (const kind of ["fill", "stroke"]) {
    lookProperty(`${kind}Style`, (value, node) => {
      if (value instanceof CanvasGradient) native.drawTune(node, `${kind}Gradient`, value[TOKEN].text);
      else if (value instanceof CanvasPattern) native.drawPattern(node, value[TOKEN].source, kind === "stroke", value[TOKEN].repeat);
      else return native.drawTune(node, `${kind}Style`, String(value));
      return value;
    });
  }
  const lookNumber = (name, op, fits) => lookProperty(name, (value, node) => {
    if (!fits(+value)) return undefined;
    native.draw(node, op, +value);
    return +value;
  });
  lookNumber("globalAlpha", DRAW.alpha, (value) => value >= 0 && value <= 1);
  lookNumber("lineWidth", DRAW.lineWidth, (value) => value > 0 && value < Infinity);
  lookProperty("imageSmoothingEnabled", (value, node) => {
    native.draw(node, DRAW.smooth, value ? 1 : 0);
    return Boolean(value);
  });
  lookProperty("font", (value, node) => native.drawTune(node, "font", String(value)));
  lookProperty("globalCompositeOperation", (value, node) => (native.drawTune(node, "mode", String(value)) ? String(value) : undefined));
  const lookChoice = (name, choices, tell = () => {}) => lookProperty(name, (value, node) => {
    if (!choices.includes(value)) return undefined;
    tell(node, value);
    return value;
  });
  lookChoice("lineCap", ["butt", "round", "square"], (node, value) => native.drawTune(node, "ends", value === "round" ? "round-cap" : value));
  lookChoice("lineJoin", ["miter", "round", "bevel"], (node, value) => native.drawTune(node, "ends", value === "round" ? "round-join" : value));
  lookChoice("textAlign", ["start", "end", "left", "right", "center"]);
  lookChoice("textBaseline", ["top", "hanging", "middle", "alphabetic", "ideographic", "bottom"]);
  lookChoice("direction", ["ltr", "rtl", "inherit"]);
  lookChoice("imageSmoothingQuality", ["low", "medium", "high"]);
  for (const name of ["miterLimit", "letterSpacing", "wordSpacing", "fontKerning", "filter"]) lookProperty(name, (value) => value);
  for (const name of ["shadowColor", "shadowBlur", "shadowOffsetX", "shadowOffsetY"]) {
    lookProperty(name, (value, node, look) => {
      const isColor = name === "shadowColor";
      if (!isColor && !Number.isFinite(+value)) return undefined;
      look[name] = isColor ? String(value) : +value;
      native.drawShadow(node, look.shadowColor, look.shadowBlur, look.shadowOffsetX, look.shadowOffsetY);
      return look[name];
    });
  }

  const flatContext = (canvas, options) => {
    const known = contexts.get(canvas);
    if (known) return known instanceof CanvasRenderingContext2D ? known : null;
    if (!native.boardOpen(canvas, options.alpha === false)) return null;
    const context = new CanvasRenderingContext2D(TOKEN, canvas, options);
    contexts.set(canvas, context);
    return context;
  };
  const fileOf = (canvas) => {
    if (!canvas.width || !canvas.height) return null;
    if (!contexts.has(canvas)) flatContext(canvas, {});
    if (!(contexts.get(canvas) instanceof CanvasRenderingContext2D)) return null;
    return native.drawFile(canvas) || refuseTainted();
  };
  const blankCanvas = (width, height) => {
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    return canvas;
  };
  class OffscreenCanvas extends EventTarget {
    constructor(width, height) {
      super();
      Object.defineProperty(this, TOKEN, { value: blankCanvas(width, height) });
    }
    get width() { return this[TOKEN].width; }
    set width(value) { this[TOKEN].width = value; }
    get height() { return this[TOKEN].height; }
    set height(value) { this[TOKEN].height = value; }
    getContext(kind, options) { return this[TOKEN].getContext(kind, options); }
    convertToBlob() {
      return new Promise((resolve) => { this[TOKEN].toBlob(resolve); });
    }
    transferToImageBitmap() {
      const { width, height } = this;
      const copied = blankCanvas(width, height);
      copied.getContext("2d").drawImage(this[TOKEN], 0, 0);
      return new ImageBitmap(TOKEN, copied);
    }
  }
  class ImageBitmap {
    constructor(token, canvas) {
      if (token !== TOKEN) illegal();
      Object.defineProperty(this, TOKEN, { value: canvas });
    }
    get width() { return this[TOKEN].width; }
    get height() { return this[TOKEN].height; }
    close() { this[TOKEN].width = 0; }
  }
  class ImageBitmapRenderingContext {
    constructor(token, canvas) {
      if (token !== TOKEN) illegal();
      Object.defineProperty(this, "canvas", { value: canvas, enumerable: true });
    }
    transferFromImageBitmap(bitmap) {
      [this.canvas.width, this.canvas.height] = [bitmap.width, bitmap.height];
      const flat = native.boardOpen(this.canvas, false) && new CanvasRenderingContext2D(TOKEN, this.canvas, {});
      if (flat) flat.drawImage(bitmap, 0, 0);
      bitmap.close();
    }
  }
  const pictureFrom = async (source) => {
    if (!(source instanceof Blob)) return source;
    const image = document.createElement("img");
    const address = URL.createObjectURL(source);
    await new Promise((resolve, reject) => {
      image.onload = resolve;
      image.onerror = () => reject(new DOMException("The picture cannot be read", "InvalidStateError"));
      image.src = address;
    });
    URL.revokeObjectURL(address);
    return image;
  };
  const createImageBitmap = async (source, ...rest) => {
    const options = typeof rest[rest.length - 1] === "object" ? rest.pop() || {} : {};
    const picture = await pictureFrom(source);
    const whole = sizeOf(picture);
    const [x = 0, y = 0, width = whole[0], height = whole[1]] = rest;
    const canvas = blankCanvas(options.resizeWidth || width, options.resizeHeight || height);
    const context = canvas.getContext("2d");
    if (!context) throw new DOMException("There is no room for the picture", "InvalidStateError");
    if (picture instanceof ImageData) context.putImageData(picture, -x, -y);
    else {
      if (options.imageOrientation === "flipY") context.setTransform(1, 0, 0, -1, 0, canvas.height);
      context.drawImage(picture, x, y, width, height, 0, 0, canvas.width, canvas.height);
    }
    return new ImageBitmap(TOKEN, canvas);
  };
  const glSource = (source) => {
    if (!source) return [0, 0, null];
    if (source.data) return [source.width, source.height, source.data];
    const holder = checkedSource(source);
    const found = holder && native.pixelsOf(holder);
    if (found === false) refuseTainted();
    return found || [0, 0, null];
  };
  mix(HTMLCanvasElement, {
    getContext(kind, options) {
      if (kind === "2d") return flatContext(this, options || {});
      const known = contexts.get(this);
      if (known) return known instanceof CanvasRenderingContext2D ? null : known;
      if (kind === "bitmaprenderer") {
        contexts.set(this, new ImageBitmapRenderingContext(TOKEN, this));
        return contexts.get(this);
      }
      if (kind !== "webgl" && kind !== "experimental-webgl") return null;
      const { alpha = true, preserveDrawingBuffer = false, antialias = true, depth = true, premultipliedAlpha = true } = options || {};
      if (!native.glOpen(this, preserveDrawingBuffer, !alpha)) return null;
      const chosen = { alpha, antialias, depth, desynchronized: false, failIfMajorPerformanceCaveat: false, powerPreference: "default", premultipliedAlpha, preserveDrawingBuffer, stencil: false };
      const context = new WebGLRenderingContext(TOKEN, this, chosen);
      contexts.set(this, context);
      return context;
    },
    toDataURL() {
      const file = fileOf(this);
      return file ? `data:image/png;base64,${native.toBase64(file)}` : "data:,";
    },
    toBlob(callback) {
      const file = fileOf(this);
      setTimeout(() => callback(file && new Blob([file], { type: "image/png" })), 0);
    },
    transferControlToOffscreen() { throw new DOMException("The canvas cannot leave the page", "NotSupportedError"); },
  });
  const HTMLMediaElement = html("");
  reflect(HTMLMediaElement, "poster", asUrl);
  reflect(HTMLMediaElement, "autoplay controls loop playsInline", asFlag);
  const [PAUSED, PLAYING, WAITING, SEEKING, ENDED] = [0, 1, 2, 3, 4];
  const films = new Map();
  const streams = new Map();
  class MediaError {
    constructor(code, message) { this.code = code; this.message = message; }
  }
  class TimeRanges {
    constructor(spans) { Object.defineProperty(this, TOKEN, { value: spans }); }
    get length() { return this[TOKEN].length; }
    start(index) { return this.#at(index)[0]; }
    end(index) { return this.#at(index)[1]; }
    #at(index) {
      if (!this[TOKEN][index]) throw new DOMException("There is no such range", "IndexSizeError");
      return this[TOKEN][index];
    }
  }
  const overlap = (a, b) => a.flatMap(([from, to]) => b.map(([start, end]) => [Math.max(from, start), Math.min(to, end)])).filter(([from, to]) => from < to);
  const reelOf = (element) => cached(element, "reel", () => ({
    film: 0, source: null, stream: null, wantsPlay: false, isMuted: element.hasAttribute("muted"), volume: 1, rate: 1, defaultRate: 1,
    time: 0, at: 0, pace: PAUSED, duration: NaN, width: 0, height: 0, ready: 0, network: 0, spans: [], error: null, promises: [], isSeeking: false,
    isEnded: false, played: 0, lastTime: 0, object: null,
  }));
  const tellReel = (element, ...types) => {
    for (const type of types) native.job(() => { send(element, new Event(type)); });
  };
  const canDecode = (type, isStream) => {
    const able = native.able();
    if (!able) return "";
    const [hasH264, hasVp9, hasAv1] = able;
    const [, kind = "", rest = ""] = /^\s*([^;]+?)\s*(?:;(.*))?$/.exec(String(type).toLowerCase()) || [];
    const boxes = isStream ? /^(video|audio)\/(mp4|webm)$|^audio\/(mpeg|aac)$/ : /^(video|audio)\/(mp4|webm|ogg|x-m4a|quicktime)$|^audio\/(mpeg|mp3|aac|wav|x-wav|wave|flac|x-flac)$/;
    if (!boxes.test(kind)) return "";
    const codecs = /codecs\s*=\s*("[^"]*"|[^;]*)/.exec(rest);
    if (!codecs) return isStream && /^(video|audio)\/(mp4|webm)$/.test(kind) ? "maybe" : "maybe";
    const known = codecs[1].replace(/"/g, "").split(",").map((name) => name.trim()).filter(Boolean);
    const isKnown = (name) => {
      if (/^vp0?9/.test(name)) return hasVp9 || !hasH264 || !isStream ? !/^vp09\.0?[23]/.test(name) : false;
      if (/^av01/.test(name)) return hasAv1;
      return /^(avc1|avc3|mp4a\.40|mp4a\.67|mp4a\.69|mp4a\.6b|mp4a$|mp3|vp8|opus|vorbis|flac|1$)/.test(name);
    };
    return known.every(isKnown) ? "probably" : "";
  };
  const spansOf = (reel) => {
    if (!reel.stream) return reel.spans;
    const lists = reel.stream[TOKEN].buffers.map((buffer) => buffer[TOKEN].spans);
    return lists.length ? lists.reduce(overlap) : [];
  };
  const timeOf = (reel) => {
    if (reel.pace !== PLAYING) return reel.time;
    const time = reel.time + ((native.clock() - reel.at) / 1000) * reel.rate;
    return Number.isFinite(reel.duration) ? Math.min(time, reel.duration) : time;
  };
  const judgeReel = (element, reel) => {
    if (Number.isNaN(reel.duration)) return;
    const time = timeOf(reel);
    const span = spansOf(reel).find(([from, to]) => from <= time + 0.2 && time < to);
    const isLast = span && span[1] >= reel.duration - 0.2;
    const ready = reel.isSeeking || !span ? 1 : span[1] - time > 0.5 || isLast ? 4 : 2;
    const before = reel.ready;
    reel.ready = ready;
    if (before < 2 && ready >= 2 && !reel.hasData) {
      reel.hasData = true;
      tellReel(element, "loadeddata");
    }
    if (before < 3 && ready >= 3) {
      tellReel(element, "canplay", "canplaythrough");
      if (reel.wantsPlay) startedReel(element, reel);
      else if (element.autoplay && reel.isFresh) element.play().catch(() => {});
      reel.isFresh = false;
    }
  };
  const startedReel = (element, reel) => {
    tellReel(element, "playing");
    for (const { resolve } of reel.promises.splice(0)) resolve();
  };
  const stopReel = (element, reel, name, text) => {
    for (const { reject } of reel.promises.splice(0)) reject(new DOMException(text, name));
  };
  const failReel = (element, reel, code, text) => {
    reel.error = new MediaError(code, text);
    reel.network = 3;
    stopReel(element, reel, "NotSupportedError", text);
    tellReel(element, "error");
  };
  const soundOf = (reel) => (reel.isMuted ? 0 : Math.round(reel.volume * 100));
  const chosenFilm = (element) => {
    if (element.hasAttribute("src")) return element.src;
    for (const source of element.querySelectorAll("source")) {
      if (source.src && (!source.type || canDecode(source.type, false))) return source.src;
    }
    return "";
  };
  const loadReel = (element, isForced) => {
    const reel = reelOf(element);
    const source = reel.object || chosenFilm(element);
    if (!isForced && source === reel.source) return;
    if (!source && !reel.source) return;
    if (reel.film) {
      films.delete(reel.film);
      native.filmClose(element);
      if (reel.stream) closeStream(reel.stream);
      tellReel(element, "abort", "emptied");
    }
    stopReel(element, reel, "AbortError", "The media was loaded again");
    Object.assign(reel, {
      source, film: 0, stream: null, time: 0, pace: PAUSED, duration: NaN, width: 0, height: 0, ready: 0, network: source ? 2 : 0, spans: [], error: null,
      isSeeking: false, isEnded: false, hasData: false, isFresh: true,
    });
    if (!source) return;
    tellReel(element, "loadstart");
    if (!native.able()) return failReel(element, reel, 4, "Media cannot be played here");
    const stream = typeof source === "string" ? streams.get(source) : source;
    const film = native.filmOpen(element, stream ? null : source);
    if (film === null) return failReel(element, reel, 4, "The media address is not allowed");
    reel.film = film;
    films.set(film, element);
    native.filmOrder(film, "sound", soundOf(reel));
    if (reel.rate !== 1) native.filmOrder(film, "speed", reel.rate * 100);
    if (reel.wantsPlay) native.filmOrder(film, "play");
    if (stream) {
      reel.stream = stream;
      openStream(stream, element);
    }
  };
  const seekReel = (element, reel, time) => {
    const target = Math.max(0, Number.isFinite(reel.duration) ? Math.min(time, reel.duration) : time);
    reel.time = target;
    reel.at = native.clock();
    if (!reel.film || Number.isNaN(reel.duration)) return;
    reel.isSeeking = true;
    reel.isEnded = false;
    reel.pace = SEEKING;
    native.filmOrder(reel.film, "seek", target * 1000);
    tellReel(element, "seeking");
    judgeReel(element, reel);
  };
  const reelStates = {
    NETWORK_EMPTY: 0, NETWORK_IDLE: 1, NETWORK_LOADING: 2, NETWORK_NO_SOURCE: 3,
    HAVE_NOTHING: 0, HAVE_METADATA: 1, HAVE_CURRENT_DATA: 2, HAVE_FUTURE_DATA: 3, HAVE_ENOUGH_DATA: 4,
  };
  Object.assign(HTMLMediaElement, reelStates);
  mix(HTMLMediaElement, reelStates);
  mix(HTMLMediaElement, {
    get src() { return asUrl("src").get.call(this); },
    set src(value) {
      this.setAttribute("src", value);
      loadReel(this, true);
    },
    get srcObject() { return reelOf(this).object; },
    set srcObject(value) {
      reelOf(this).object = value;
      loadReel(this, true);
    },
    get currentSrc() { const { source } = reelOf(this); return typeof source === "string" ? source : ""; },
    get paused() { return !reelOf(this).wantsPlay; },
    get ended() { return reelOf(this).isEnded; },
    get seeking() { return reelOf(this).isSeeking; },
    get duration() { return reelOf(this).duration; },
    get readyState() { return reelOf(this).ready; },
    get networkState() { return reelOf(this).network; },
    get error() { return reelOf(this).error; },
    get buffered() { return new TimeRanges(spansOf(reelOf(this))); },
    get seekable() {
      const { duration } = reelOf(this);
      const { buffered } = this;
      if (Number.isFinite(duration)) return new TimeRanges([[0, duration]]);
      return new TimeRanges(buffered.length ? [[0, buffered.end(buffered.length - 1)]] : []);
    },
    get played() { const reel = reelOf(this); return new TimeRanges(reel.time > 0 ? [[0, timeOf(reel)]] : []); },
    get currentTime() { return timeOf(reelOf(this)); },
    set currentTime(value) { seekReel(this, reelOf(this), Number(value)); },
    get volume() { return reelOf(this).volume; },
    set volume(value) {
      if (!(value >= 0 && value <= 1)) throw new DOMException("The volume must be between 0 and 1", "IndexSizeError");
      const reel = reelOf(this);
      reel.volume = Number(value);
      if (reel.film) native.filmOrder(reel.film, "sound", soundOf(reel));
      tellReel(this, "volumechange");
    },
    get muted() { return reelOf(this).isMuted; },
    set muted(value) {
      const reel = reelOf(this);
      if (reel.isMuted === !!value) return;
      reel.isMuted = !!value;
      if (reel.film) native.filmOrder(reel.film, "sound", soundOf(reel));
      tellReel(this, "volumechange");
    },
    get defaultMuted() { return this.hasAttribute("muted"); },
    set defaultMuted(value) { this.toggleAttribute("muted", !!value); },
    get playbackRate() { return reelOf(this).rate; },
    set playbackRate(value) {
      const reel = reelOf(this);
      reel.time = timeOf(reel);
      reel.at = native.clock();
      reel.rate = Math.min(4, Math.max(0.25, Number(value) || 1));
      if (reel.film) native.filmOrder(reel.film, "speed", reel.rate * 100);
      tellReel(this, "ratechange");
    },
    get defaultPlaybackRate() { return reelOf(this).defaultRate; },
    set defaultPlaybackRate(value) { reelOf(this).defaultRate = Number(value); },
    get preload() { return this.getAttribute("preload") || "auto"; },
    set preload(value) { this.setAttribute("preload", value); },
    get textTracks() {
      const list = cached(this, "textTracks", () => Object.assign(new EventTarget(), { added: [], length: 0, [Symbol.iterator]: Array.prototype[Symbol.iterator] }));
      const tracks = [...this.querySelectorAll(":scope > track")].map((element) => element.track).concat(list.added);
      for (let at = tracks.length; at < list.length; at++) delete list[at];
      tracks.forEach((track, at) => { list[at] = track; });
      list.length = tracks.length;
      return list;
    },
    addTextTrack(kind, label = "", language = "") {
      const track = textTrack(String(kind), String(label), String(language), "hidden", []);
      this.textTracks.added.push(track);
      return track;
    },
    get mediaKeys() { return null; },
    setMediaKeys(keys) { return keys ? refused("Protected media is not supported", "NotSupportedError") : Promise.resolve(); },
    preservesPitch: false,
    canPlayType(type) { return canDecode(type, false); },
    load() { loadReel(this, true); },
    pause() {
      const reel = reelOf(this);
      if (!reel.wantsPlay) return;
      reel.time = timeOf(reel);
      reel.wantsPlay = false;
      if (reel.pace === PLAYING) reel.pace = PAUSED;
      if (reel.film) native.filmOrder(reel.film, "pause");
      stopReel(this, reel, "AbortError", "Playback was paused");
      tellReel(this, "timeupdate", "pause");
    },
    play() {
      const reel = reelOf(this);
      if (!native.used() && soundOf(reel) > 0 && !reel.played) return refused("Playback with sound needs a click first");
      loadReel(this, false);
      if (reel.error) return refused(reel.error.message, "NotSupportedError");
      reel.isFresh = false;
      if (reel.isEnded) seekReel(this, reel, 0);
      const wasWaiting = !reel.wantsPlay;
      reel.wantsPlay = true;
      reel.played = 1;
      if (reel.film) native.filmOrder(reel.film, "play");
      if (wasWaiting) tellReel(this, "play");
      if (reel.pace === PLAYING) return Promise.resolve();
      return new Promise((resolve, reject) => {
        reel.promises.push({ resolve, reject });
        if (reel.ready >= 3) startedReel(this, reel);
        else if (wasWaiting) tellReel(this, "waiting");
      });
    },
    fastSeek(time) { this.currentTime = time; },
    captureStream() { throw new DOMException("Capture is not supported", "NotSupportedError"); },
  });
  handled(HTMLMediaElement.prototype, "abort canplay canplaythrough durationchange emptied ended loadeddata loadedmetadata loadstart pause play playing progress ratechange seeked seeking stalled suspend timeupdate volumechange waiting encrypted".split(" "));
  const filmNews = {
    known(element, reel, duration, width, height) {
      const isFirst = Number.isNaN(reel.duration);
      const wanted = reel.stream && reel.stream[TOKEN].duration;
      const next = Number.isNaN(wanted) || wanted === null ? duration : wanted;
      const isChanged = next !== reel.duration;
      reel.duration = next;
      if (reel.stream && Number.isNaN(reel.stream[TOKEN].duration)) reel.stream[TOKEN].duration = duration;
      const isResized = width > 0 && (width !== reel.width || height !== reel.height);
      if (width > 0) [reel.width, reel.height] = [width, height];
      if (isChanged) tellReel(element, "durationchange");
      if (isResized) tellReel(element, "resize");
      if (!isFirst) return;
      reel.ready = 1;
      reel.network = 1;
      tellReel(element, "loadedmetadata");
      if (reel.time > 0) seekReel(element, reel, reel.time);
    },
    loaded(element, reel, part, text) {
      const spans = text ? text.split(" ").map((pair) => pair.split(",").map(Number)) : [];
      if (reel.stream) fedStream(reel.stream, part, spans);
      else reel.spans = spans;
      judgeReel(element, reel);
      tellReel(element, "progress");
    },
    at(element, reel, time, pace) {
      const before = reel.pace;
      if (reel.isSeeking && pace === SEEKING) return;
      const wasSeeking = reel.isSeeking;
      reel.isSeeking = false;
      [reel.time, reel.at, reel.pace] = [time, native.clock(), pace];
      judgeReel(element, reel);
      if (wasSeeking) tellReel(element, "timeupdate", "seeked");
      if (pace === PLAYING && before !== PLAYING && (before === WAITING || reel.promises.length)) startedReel(element, reel);
      if (pace === WAITING && before === PLAYING) tellReel(element, "waiting");
      if (pace === PLAYING || time !== reel.lastTime) tellReel(element, "timeupdate");
      reel.lastTime = time;
      if (pace !== ENDED || reel.isEnded || !reel.wantsPlay) return;
      if (element.loop) return seekReel(element, reel, 0);
      reel.isEnded = true;
      reel.wantsPlay = false;
      if (reel.film) native.filmOrder(reel.film, "pause");
      tellReel(element, "timeupdate", "pause", "ended");
    },
    failed(element, reel) { failReel(element, reel, reel.ready ? 3 : 4, "The media cannot be decoded"); },
  };
  const pressReel = (element, along) => {
    const reel = reelOf(element);
    if (along >= 0) element.currentTime = along * reel.duration;
    else if (element.paused) element.play().catch(() => {});
    else element.pause();
  };

  class SourceBufferList extends EventTarget {
    constructor() {
      super();
      Object.defineProperty(this, TOKEN, { value: [] });
    }
    get length() { return this[TOKEN].length; }
    [Symbol.iterator]() { return this[TOKEN].values(); }
  }
  const relist = (list, type) => {
    for (let index = 0; index <= list[TOKEN].length; index++) {
      if (index < list[TOKEN].length) Object.defineProperty(list, index, { value: list[TOKEN][index], configurable: true, enumerable: true });
      else delete list[index];
    }
    native.job(() => { send(list, new Event(type)); });
  };
  class SourceBuffer extends EventTarget {
    constructor(stream, part, type) {
      super();
      Object.defineProperty(this, TOKEN, { value: { stream, part, type, spans: [], isBusy: false, offset: 0 } });
      this.mode = "segments";
      this.appendWindowStart = 0;
      this.appendWindowEnd = Infinity;
    }
    get updating() { return this[TOKEN].isBusy; }
    get buffered() {
      if (!this[TOKEN].stream) throw new DOMException("The buffer was removed", "InvalidStateError");
      return new TimeRanges(this[TOKEN].spans);
    }
    get timestampOffset() { return this[TOKEN].offset; }
    set timestampOffset(value) {
      busyCheck(this);
      this[TOKEN].offset = Number(value);
      native.filmOrder(filmOf(this), "shift", this[TOKEN].part, value < 0 ? 1 : 0, Math.abs(value) * 1000);
    }
    get textTracks() { return []; }
    appendBuffer(data) {
      busyCheck(this);
      const { stream, part } = this[TOKEN];
      const film = filmOf(this);
      if (stream[TOKEN].state === "ended") {
        stream[TOKEN].state = "open";
        native.job(() => { send(stream, new Event("sourceopen")); });
      }
      const bytes = dataOf(data);
      begin(this);
      if (bytes.length) native.filmFeed(film, part, bytes);
      else native.job(() => finish(this));
    }
    abort() {
      const own = this[TOKEN];
      const wasBusy = own.isBusy;
      own.isBusy = false;
      native.filmOrder(filmOf(this), "restart", own.part);
      if (wasBusy) native.job(() => { send(this, new Event("abort")); send(this, new Event("updateend")); });
    }
    remove(from, to) {
      busyCheck(this);
      begin(this);
      native.filmOrder(filmOf(this), "cut", this[TOKEN].part, from * 1000, Math.min(to, 4e6) * 1000);
    }
    changeType(type) {
      busyCheck(this);
      if (!MediaSource.isTypeSupported(type)) throw new DOMException("The type is not supported", "NotSupportedError");
      this[TOKEN].type = type;
    }
  }
  handled(SourceBuffer.prototype, ["updatestart", "update", "updateend", "error", "abort"]);
  const filmOf = (buffer) => {
    const { stream } = buffer[TOKEN];
    const element = stream && stream[TOKEN].element;
    if (!element) throw new DOMException("The buffer is not in use", "InvalidStateError");
    return reelOf(element).film;
  };
  const busyCheck = (buffer) => {
    if (buffer[TOKEN].isBusy) throw new DOMException("The buffer is still updating", "InvalidStateError");
  };
  const begin = (buffer) => {
    buffer[TOKEN].isBusy = true;
    native.job(() => { send(buffer, new Event("updatestart")); });
  };
  const finish = (buffer) => {
    if (!buffer[TOKEN].isBusy) return;
    buffer[TOKEN].isBusy = false;
    send(buffer, new Event("update"));
    send(buffer, new Event("updateend"));
  };
  class MediaSource extends EventTarget {
    constructor() {
      super();
      Object.defineProperty(this, TOKEN, { value: { state: "closed", element: null, buffers: [], duration: NaN, last: 0 } });
      this.sourceBuffers = new SourceBufferList();
      this.activeSourceBuffers = new SourceBufferList();
    }
    static isTypeSupported(type) { return canDecode(type, true) !== ""; }
    static canConstructInDedicatedWorker = false;
    get readyState() { return this[TOKEN].state; }
    get duration() { return this[TOKEN].state === "closed" ? NaN : this[TOKEN].duration; }
    set duration(value) {
      const own = this[TOKEN];
      if (own.state !== "open") throw new DOMException("The source is not open", "InvalidStateError");
      if (own.duration === value) return;
      own.duration = Number(value);
      const reel = reelOf(own.element);
      if (Number.isNaN(reel.duration)) return;
      reel.duration = own.duration;
      tellReel(own.element, "durationchange");
    }
    addSourceBuffer(type) {
      const own = this[TOKEN];
      if (own.state !== "open") throw new DOMException("The source is not open", "InvalidStateError");
      if (!MediaSource.isTypeSupported(type)) throw new DOMException("The type is not supported", "NotSupportedError");
      const buffer = new SourceBuffer(this, own.last++, type);
      own.buffers.push(buffer);
      for (const list of [this.sourceBuffers, this.activeSourceBuffers]) {
        list[TOKEN].push(buffer);
        relist(list, "addsourcebuffer");
      }
      return buffer;
    }
    removeSourceBuffer(buffer) {
      const own = this[TOKEN];
      const at = own.buffers.indexOf(buffer);
      if (at < 0) throw new DOMException("The buffer is not here", "NotFoundError");
      own.buffers.splice(at, 1);
      if (own.element) native.filmOrder(filmOf(buffer), "cut", buffer[TOKEN].part, 0, 4e9);
      buffer[TOKEN].stream = null;
      for (const list of [this.sourceBuffers, this.activeSourceBuffers]) {
        list[TOKEN].splice(list[TOKEN].indexOf(buffer), 1);
        relist(list, "removesourcebuffer");
      }
    }
    endOfStream() {
      const own = this[TOKEN];
      if (own.state !== "open") throw new DOMException("The source is not open", "InvalidStateError");
      own.state = "ended";
      const reel = reelOf(own.element);
      native.filmOrder(reel.film, "finish");
      const ends = own.buffers.flatMap((buffer) => buffer[TOKEN].spans.map(([, to]) => to));
      if (ends.length) {
        own.duration = reel.duration = Math.max(...ends);
        tellReel(own.element, "durationchange");
      }
      judgeReel(own.element, reel);
      native.job(() => { send(this, new Event("sourceended")); });
    }
    setLiveSeekableRange() {}
    clearLiveSeekableRange() {}
  }
  handled(MediaSource.prototype, ["sourceopen", "sourceended", "sourceclose"]);
  const openStream = (stream, element) => {
    Object.assign(stream[TOKEN], { state: "open", element });
    native.job(() => { send(stream, new Event("sourceopen")); });
  };
  const closeStream = (stream) => {
    Object.assign(stream[TOKEN], { state: "closed", element: null, buffers: [], duration: NaN });
    for (const list of [stream.sourceBuffers, stream.activeSourceBuffers]) list[TOKEN].length = 0;
    native.job(() => { send(stream, new Event("sourceclose")); });
  };
  const fedStream = (stream, part, spans) => {
    const buffer = stream[TOKEN].buffers.find((item) => item[TOKEN].part === part);
    if (!buffer) return;
    buffer[TOKEN].spans = spans;
    native.job(() => finish(buffer));
  };
  const HTMLVideoElement = html("video", HTMLMediaElement);
  reflect(HTMLVideoElement, "width height", asNumber);
  mix(HTMLVideoElement, {
    get videoWidth() { return reelOf(this).width; },
    get videoHeight() { return reelOf(this).height; },
    disablePictureInPicture: true,
    getVideoPlaybackQuality() { return { creationTime: native.clock(), droppedVideoFrames: 0, corruptedVideoFrames: 0, totalVideoFrames: Math.floor(timeOf(reelOf(this)) * 25) }; },
    requestPictureInPicture() { return refused("Picture in picture is not supported", "NotSupportedError"); },
    requestVideoFrameCallback(callback) { return requestAnimationFrame((now) => callback(now, { mediaTime: this.currentTime, width: this.videoWidth, height: this.videoHeight, presentedFrames: 1 })); },
    cancelVideoFrameCallback(id) { cancelAnimationFrame(id); },
  });
  const HTMLAudioElement = html("audio", HTMLMediaElement);
  const Audio = function Audio(source) {
    const audio = document.createElement("audio");
    if (source !== undefined) audio.src = source;
    return audio;
  };
  Audio.prototype = HTMLAudioElement.prototype;
  class SVGElement extends Element {
    get className() { return { baseVal: this.getAttribute("class") || "", animVal: this.getAttribute("class") || "" }; }
    set className(value) { this.setAttribute("class", value); }
    get ownerSVGElement() { return this.parentElement && this.parentElement.closest("svg"); }
    getBBox() { return this.getBoundingClientRect(); }
  }
  for (const name of ["focus", "blur", "style", "dataset"]) {
    Object.defineProperty(SVGElement.prototype, name, Object.getOwnPropertyDescriptor(styled, name));
  }
  const transformSteps = {
    matrix: (m, v) => m.multiply(DOMMatrix.fromMatrix({ a: v[0], b: v[1], c: v[2], d: v[3], e: v[4], f: v[5] })),
    translate: (m, [x = 0, y = 0]) => m.translate(x, y),
    scale: (m, [x = 1, y = x]) => m.scale(x, y),
    rotate: (m, [angle = 0, x = 0, y = 0]) => m.translate(x, y).rotate(angle).translate(-x, -y),
  };
  const transformed = (from, text) => {
    let out = from;
    for (const [, name, values] of (text || "").matchAll(/(\w+)\s*\(([^)]*)\)/g)) {
      if (transformSteps[name]) out = transformSteps[name](out, values.split(/[\s,]+/).filter(Boolean).map(Number));
    }
    return out;
  };
  const matrixOf = (element, onScreen) => {
    const root = element.localName === "svg" ? element : element.ownerSVGElement;
    if (!root || !element.isConnected) return null;
    const box = root.getBoundingClientRect();
    let out = new DOMMatrix([1, 0, 0, 1, onScreen ? box.x : 0, onScreen ? box.y : 0]);
    const { x, y, width, height } = root.viewBox.baseVal;
    if (width > 0 && height > 0) {
      const scale = Math.min(box.width / width, box.height / height);
      out = out.translate((box.width - width * scale) / 2 - x * scale, (box.height - height * scale) / 2 - y * scale).scale(scale);
    }
    const chain = [];
    for (let at = element; at && at !== root; at = at.parentElement) chain.unshift(at);
    return chain.reduce((m, at) => transformed(m, at.getAttribute("transform")), out);
  };
  class SVGGraphicsElement extends SVGElement {
    getCTM() { return matrixOf(this, false); }
    getScreenCTM() { return matrixOf(this, true); }
  }
  class SVGGeometryElement extends SVGGraphicsElement {
    getTotalLength() { return 0; }
    getPointAtLength() { return { x: 0, y: 0 }; }
  }
  class SVGSVGElement extends SVGGraphicsElement {
    get viewBox() {
      const [x = 0, y = 0, width = 0, height = 0] = (this.getAttribute("viewBox") || "").split(/[\s,]+/).map(Number);
      return { baseVal: { x, y, width, height } };
    }
    createSVGPoint() {
      return { x: 0, y: 0, matrixTransform(matrix) { return DOMMatrix.fromMatrix(matrix).transformPoint(this); } };
    }
    createSVGRect() { return { x: 0, y: 0, width: 0, height: 0 }; }
  }
  class SVGPathElement extends SVGGeometryElement {}
  class SVGGElement extends SVGGraphicsElement {}
  class SVGUseElement extends SVGGraphicsElement {}
  class SVGTextElement extends SVGGraphicsElement {
    getComputedTextLength() { return this.getBoundingClientRect().width; }
  }
  shapes["#svg"] = SVGElement;
  shapes["svg:svg"] = SVGSVGElement;
  shapes["svg:g"] = SVGGElement;
  shapes["svg:use"] = SVGUseElement;
  shapes["svg:path"] = SVGPathElement;
  shapes["svg:text"] = SVGTextElement;
  for (const tag of ["circle", "ellipse", "line", "polygon", "polyline", "rect"]) shapes["svg:" + tag] = SVGGeometryElement;
  for (const tag of ["a", "image", "foreignObject", "switch", "tspan"]) shapes["svg:" + tag] = SVGGraphicsElement;
  shapes["#text"] = Text;
  shapes["#comment"] = Comment;
  shapes["#doctype"] = DocumentType;
  shapes["#fragment"] = DocumentFragment;
  shapes["#shadow"] = ShadowRoot;

  class NodeList {
    item(index) { return this[index] || null; }
    namedItem(name) {
      for (let i = 0; i < this.length; i++) if (this[i].id === name || this[i].getAttribute("name") === name) return this[i];
      return null;
    }
  }
  const HTMLCollection = NodeList;
  Object.setPrototypeOf(NodeList.prototype, Array.prototype);
  Object.defineProperty(NodeList.prototype, Symbol.toStringTag, { value: "NodeList", configurable: true });
  shapes["#list"] = NodeList;

  const writing = { at: null };
  class HTMLAllCollection {
    get length() { return document.getElementsByTagName("*").length; }
    item(name) { return typeof name === "string" ? this.namedItem(name) : document.getElementsByTagName("*")[name] || null; }
    namedItem(name) { return native.byId(name); }
    [Symbol.iterator]() { return document.getElementsByTagName("*")[Symbol.iterator](); }
  }
  const everything = Object.setPrototypeOf(native.ghost(), HTMLAllCollection.prototype);

  class Document extends Node {
    get documentElement() { return native.part("html"); }
    get head() { return native.part("head"); }
    get body() { return native.part("body"); }
    set body(value) { this.documentElement.replaceChild(value, this.body); }
    get activeElement() { return native.part("focus"); }
    get currentScript() { return native.part("script"); }
    get scrollingElement() { return this.documentElement; }
    get doctype() { return this.childNodes.find((node) => node.nodeType === 10) || null; }
    get readyState() { return native.stage(); }
    get title() { return native.title(); }
    set title(value) {
      let title = this.querySelector("title");
      if (!title && this.head) title = this.head.appendChild(this.createElement("title"));
      if (title) title.textContent = value;
    }
    get URL() { return native.url()[0]; }
    get documentURI() { return this.URL; }
    get domain() { return native.url()[4]; }
    set domain(value) {}
    get location() { return location; }
    set location(value) { native.navigate(value); }
    get defaultView() { return global; }
    get compatMode() { return native.isQuirky() ? "BackCompat" : "CSS1Compat"; }
    get characterSet() { return "UTF-8"; }
    get charset() { return "UTF-8"; }
    get contentType() { return "text/html"; }
    get cookie() { return native.cookies(); }
    set cookie(value) {
      const [pair, ...rules] = String(value).split(";");
      const at = pair.indexOf("=");
      if (at < 0) return;
      const name = pair.slice(0, at).trim();
      let isGone = false;
      for (const rule of rules) {
        const [key, item = ""] = rule.trim().split("=");
        if (/^max-age$/i.test(key)) isGone = Number(item) <= 0;
        else if (/^expires$/i.test(key) && !isGone) isGone = Date.parse(item) <= Date.now();
      }
      if (rules.some((rule) => /^\s*httponly\s*$/i.test(rule))) return;
      native.cookie(name, isGone ? null : pair.slice(at + 1).trim(), String(value));
    }
    get referrer() { return native.referrer(); }
    get lastModified() { return "01/01/1970 00:00:00"; }
    get hidden() { return native.hidden(); }
    get visibilityState() { return this.hidden ? "hidden" : "visible"; }
    get fullscreenElement() { return null; }
    get fullscreenEnabled() { return false; }
    get fonts() { return fonts; }
    get implementation() { return implementation; }
    get forms() { return this.querySelectorAll("form"); }
    get images() { return this.querySelectorAll("img"); }
    get all() { return everything; }
    get timeline() { return documentTimeline; }
    getAnimations() { return [...running]; }
    get links() { return this.querySelectorAll("a[href], area[href]"); }
    get scripts() { return this.querySelectorAll("script"); }
    getElementById(id) { return native.byId(id); }
    getElementsByName(name) { return this.querySelectorAll('[name="' + CSS.escape(name) + '"]'); }
    getElementsByTagNameNS(space, name) { return this.getElementsByTagName(name); }
    createElement(tag) {
      tag = String(tag).toLowerCase();
      if (!/^(?:[a-z][^\s\/>\0]*|[:_\u0080-\uffff][a-z0-9.:_\u0080-\uffff-]*)$/.test(tag)) throw new DOMException("The tag name is not valid", "InvalidCharacterError");
      const type = tag.includes("-") && registry.get(tag);
      return type ? new type() : native.create("element", tag);
    }
    createElementNS(space, tag) {
      return space === "http://www.w3.org/2000/svg" ? native.create("svg", tag) : this.createElement(tag);
    }
    createTextNode(text) { return native.create("text", text); }
    createComment(text) { return native.create("comment", text); }
    createDocumentFragment() { return native.create("fragment", ""); }
    createAttribute(name) { return new Attr(null, String(name).toLowerCase()); }
    createEvent(kind) {
      const type = { customevent: CustomEvent, mouseevent: MouseEvent, mouseevents: MouseEvent, keyboardevent: KeyboardEvent, uievent: UIEvent }[String(kind).toLowerCase()];
      return new (type || Event)("");
    }
    createRange() { return new Range(); }
    createTreeWalker(root, show = -1, filter = null) { return new TreeWalker(root, show, filter); }
    createNodeIterator(root, show = -1, filter = null) { return new TreeWalker(root, show, filter, true); }
    importNode(node, deep) { return grown(node.cloneNode(deep)); }
    adoptNode(node) {
      if (node.parentNode) node.parentNode.removeChild(node);
      return node;
    }
    hasFocus() { return true; }
    execCommand(name) { return /^(copy|cut)$/i.test(name) && copyChosen(this, String(name).toLowerCase()); }
    queryCommandSupported(name) { return /^(copy|cut)$/i.test(name); }
    queryCommandEnabled(name) { return this.queryCommandSupported(name) && navigator.userActivation.isActive; }
    getSelection() { return selection; }
    elementFromPoint(x, y) { return elementsAt(this, x, y)[0] ?? null; }
    elementsFromPoint(x, y) { return elementsAt(this, x, y); }
    exitFullscreen() { return Promise.resolve(); }
    open() { return this; }
    close() {}
    write(...texts) {
      const script = this.currentScript;
      if (!script || !script.parentNode) return;
      const at = writing.at && writing.script === script && writing.at.isConnected ? writing.at : script;
      const fragment = native.parse(texts.join(""), "body");
      const last = fragment.lastChild;
      const scripts = [...fragment.querySelectorAll("script")];
      at.parentNode.insertBefore(fragment, at.nextSibling);
      if (last) Object.assign(writing, { at: last, script });
      for (const old of scripts) {
        const fresh = this.createElement("script");
        for (const name of old.getAttributeNames()) fresh.setAttribute(name, old.getAttribute(name));
        fresh.textContent = old.textContent;
        native.writing(true);
        try { old.replaceWith(fresh); } finally { native.writing(false); }
        if (writing.at === old) writing.at = fresh;
      }
    }
    writeln(...texts) { this.write(...texts, "\n"); }
  }
  mix(Document, parents);
  shapes["#document"] = Document;
  for (const name in shapes) native.shape(name, shapes[name].prototype);
  const document = native.document();
  const fonts = { ready: Promise.resolve(), status: "loaded", load: () => Promise.resolve([]), check: () => true, addEventListener() {}, add() {}, forEach() {} };
  const implementation = {
    hasFeature: () => true,
    createDocument() { return new DOMParser().parseFromString("", "text/html"); },
    createHTMLDocument(title) { return new DOMParser().parseFromString("<title>" + (title || "") + "</title>", "text/html"); },
  };

  class TreeWalker {
    constructor(root, show, filter, isIterator) {
      this.root = this.currentNode = root;
      this.whatToShow = show;
      this.filter = filter;
      this[STATE] = { isIterator, isFresh: true };
    }
    [TOKEN](node) {
      if (this.whatToShow !== -1 && !((this.whatToShow >>> 0) & (1 << (node.nodeType - 1)))) return 3;
      if (!this.filter) return 1;
      return typeof this.filter === "function" ? this.filter(node) : this.filter.acceptNode(node);
    }
    nextNode() {
      const own = this[STATE];
      let node = this.currentNode;
      if (own.isIterator && own.isFresh) {
        own.isFresh = false;
        if (this[TOKEN](node) === 1) return node;
      }
      let isRejected = false;
      while (node) {
        let next = isRejected ? null : node.firstChild;
        for (let at = node; !next && at && at !== this.root; at = at.parentNode) next = at.nextSibling;
        if (!next) return null;
        node = next;
        const verdict = this[TOKEN](node);
        if (verdict === 1) return (this.currentNode = node);
        isRejected = verdict === 2;
      }
      return null;
    }
    parentNode() {
      let node = this.currentNode;
      while (node && node !== this.root) {
        node = node.parentNode;
        if (node && this[TOKEN](node) === 1) return (this.currentNode = node);
      }
      return null;
    }
  }
  const stepWalker = (walker, first, then) => {
    for (let node = walker.currentNode[first]; node; node = node[then]) {
      if (walker[TOKEN](node) === 1) return (walker.currentNode = node);
    }
    return null;
  };
  hidden(TreeWalker.prototype, {
    firstChild() { return stepWalker(this, "firstChild", "nextSibling"); },
    lastChild() { return stepWalker(this, "lastChild", "previousSibling"); },
    nextSibling() { return stepWalker(this, "nextSibling", "nextSibling"); },
    previousSibling() { return stepWalker(this, "previousSibling", "previousSibling"); },
  });
  const NodeFilter = { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: -1, SHOW_ELEMENT: 1, SHOW_TEXT: 4, SHOW_COMMENT: 128 };

  const NODE_ORDER = 4;
  class Range {
    constructor() {
      this.startContainer = this.endContainer = document;
      this.startOffset = this.endOffset = 0;
    }
    get collapsed() { return this.startContainer === this.endContainer && this.startOffset === this.endOffset; }
    get commonAncestorContainer() {
      let at = this.startContainer;
      while (at && !at.contains(this.endContainer)) at = at.parentNode;
      return at || document;
    }
    setStart(node, offset) {
      this.startContainer = node;
      this.startOffset = offset;
      if (comparePlaces(node, offset, this.endContainer, this.endOffset) > 0) this.collapse(true);
    }
    setEnd(node, offset) {
      this.endContainer = node;
      this.endOffset = offset;
      if (comparePlaces(this.startContainer, this.startOffset, node, offset) > 0) this.collapse(false);
    }
    setStartBefore(node) { this.setStart(node.parentNode, placeOf(node)); }
    setStartAfter(node) { this.setStart(node.parentNode, placeOf(node) + 1); }
    setEndBefore(node) { this.setEnd(node.parentNode, placeOf(node)); }
    setEndAfter(node) { this.setEnd(node.parentNode, placeOf(node) + 1); }
    selectNode(node) { this.setStartBefore(node); this.setEndAfter(node); }
    selectNodeContents(node) { this.setStart(node, 0); this.setEnd(node, lengthOf(node)); }
    collapse(toStart = false) {
      if (toStart) [this.endContainer, this.endOffset] = [this.startContainer, this.startOffset];
      else [this.startContainer, this.startOffset] = [this.endContainer, this.endOffset];
    }
    cloneRange() { return Object.assign(new Range(), this); }
    comparePoint(node, offset) {
      if (comparePlaces(node, offset, this.startContainer, this.startOffset) < 0) return -1;
      return comparePlaces(node, offset, this.endContainer, this.endOffset) > 0 ? 1 : 0;
    }
    isPointInRange(node, offset) { return this.comparePoint(node, offset) === 0; }
    intersectsNode(node) {
      const { parentNode } = node;
      if (!parentNode) return true;
      return comparePlaces(parentNode, placeOf(node), this.endContainer, this.endOffset) < 0
        && comparePlaces(parentNode, placeOf(node) + 1, this.startContainer, this.startOffset) > 0;
    }
    compareBoundaryPoints(how, other) {
      const mine = how === 0 || how === 3 ? "start" : "end";
      const theirs = how === 0 || how === 1 ? "start" : "end";
      return comparePlaces(this[mine + "Container"], this[mine + "Offset"], other[theirs + "Container"], other[theirs + "Offset"]);
    }
    cloneContents() { return takeRange(this, false); }
    extractContents() { return takeRange(this, true); }
    deleteContents() { takeRange(this, true); }
    insertNode(node) {
      const at = this.startContainer;
      if (at.nodeType === 3) at.parentNode.insertBefore(node, this.startOffset ? at.splitText(this.startOffset) : at);
      else at.insertBefore(node, at.childNodes[this.startOffset] || null);
    }
    surroundContents(node) {
      node.append(this.extractContents());
      this.insertNode(node);
      this.selectNode(node);
    }
    detach() {}
    createContextualFragment(markup) { return native.parse(markup, "body"); }
    getBoundingClientRect() {
      const at = this.startContainer.nodeType === 1 ? this.startContainer.childNodes[this.startOffset] || this.startContainer : this.startContainer;
      const element = at.nodeType === 1 ? at : at.parentElement;
      return element ? element.getBoundingClientRect() : new DOMRect();
    }
    getClientRects() { return this.collapsed ? [] : [this.getBoundingClientRect()]; }
    toString() { return takeRange(this, false).textContent; }
  }
  const placeOf = (node) => Array.prototype.indexOf.call(node.parentNode.childNodes, node);
  const lengthOf = (node) => (node.childNodes && node.nodeType !== 3 && node.nodeType !== 8 ? node.childNodes.length : node.data.length);
  const comparePlaces = (a, from, b, to) => {
    if (a === b) return Math.sign(from - to);
    if (a.contains(b)) {
      let child = b;
      while (child.parentNode !== a) child = child.parentNode;
      return placeOf(child) < from ? 1 : -1;
    }
    if (b.contains(a)) return -comparePlaces(b, to, a, from);
    return a.compareDocumentPosition(b) & NODE_ORDER ? -1 : 1;
  };
  const takeRange = (range, isMoving) => {
    const out = document.createDocumentFragment();
    const { startContainer: first, startOffset: from, endContainer: last, endOffset: to } = range;
    if (range.collapsed) return out;
    if (first === last && first.nodeType !== 1 && first.nodeType !== 11) {
      out.append(first.data.slice(from, to));
      if (isMoving) first.data = first.data.slice(0, from) + first.data.slice(to);
      return out;
    }
    const root = range.commonAncestorContainer;
    const copy = (node, into) => {
      if (!range.intersectsNode(node)) return;
      const isWhole = comparePlaces(node.parentNode, placeOf(node), first, from) >= 0 && comparePlaces(node.parentNode, placeOf(node) + 1, last, to) <= 0;
      if (isWhole) return void into.append(isMoving ? doomed(node) : node.cloneNode(true));
      if (node.nodeType !== 1) {
        const start = node === first ? from : 0;
        const end = node === last ? to : node.data.length;
        into.append(node.data.slice(start, end));
        if (isMoving) cuts.push(() => { node.data = node.data.slice(0, start) + node.data.slice(end); });
        return;
      }
      const shell = node.cloneNode(false);
      into.append(shell);
      for (const child of [...node.childNodes]) copy(child, shell);
    };
    const cuts = [];
    const doomed = (node) => {
      cuts.push(() => node.remove());
      return node.cloneNode(true);
    };
    for (const child of [...root.childNodes]) copy(child, out);
    cuts.forEach((cut) => cut());
    if (isMoving) range.collapse(true);
    return out;
  };
  const chosen = { range: null };
  const chosenAt = (name, missing) => (chosen.range ? chosen.range[name] : missing);
  const selection = {
    get rangeCount() { return chosen.range ? 1 : 0; },
    get isCollapsed() { return chosenAt("collapsed", true); },
    get type() { return chosen.range ? (chosen.range.collapsed ? "Caret" : "Range") : "None"; },
    get anchorNode() { return chosenAt("startContainer", null); },
    get anchorOffset() { return chosenAt("startOffset", 0); },
    get focusNode() { return chosenAt("endContainer", null); },
    get focusOffset() { return chosenAt("endOffset", 0); },
    addRange(range) {
      marked.node = null;
      chosen.range = chosen.range || range;
    },
    removeRange(range) { if (chosen.range === range) chosen.range = null; },
    removeAllRanges() { chosen.range = null; },
    empty() { chosen.range = null; },
    collapse(node, offset = 0) { this.setBaseAndExtent(node, offset, node, offset); },
    collapseToStart() { chosen.range?.collapse(true); },
    collapseToEnd() { chosen.range?.collapse(false); },
    extend(node, offset = 0) { chosen.range?.setEnd(node, offset); },
    modify() {},
    selectAllChildren(node) { this.setBaseAndExtent(node, 0, node, node.childNodes.length); },
    setBaseAndExtent(first, from, last, to) {
      marked.node = null;
      chosen.range = null;
      if (!first) return;
      chosen.range = new Range();
      const isBackward = comparePlaces(first, from, last, to) > 0;
      const [start, end] = isBackward ? [[last, to], [first, from]] : [[first, from], [last, to]];
      chosen.range.setEnd(...end);
      chosen.range.setStart(...start);
      chosen.range.setEnd(...end);
    },
    containsNode(node) { return !!chosen.range && chosen.range.intersectsNode(node); },
    deleteFromDocument() { chosen.range?.deleteContents(); },
    getRangeAt(index) {
      if (index !== 0 || !chosen.range) throw new DOMException("There is no selection", "IndexSizeError");
      return chosen.range;
    },
    toString() { return chosen.range ? chosen.range.toString() : ""; },
  };
  const XML_ENTITIES = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };
  const xmlText = (text) => text.replace(/&(#x[0-9a-fA-F]+|#[0-9]+|[a-z]+);/g, (whole, name) => {
    if (name[0] !== "#") return Object.prototype.hasOwnProperty.call(XML_ENTITIES, name) ? XML_ENTITIES[name] : whole;
    const code = Number(name[1] === "x" ? "0" + name.slice(1) : name.slice(1));
    return code <= 0x10ffff ? String.fromCodePoint(code) : whole;
  });
  const xmlTree = (markup, root) => {
    const token = /<!--[\s\S]*?-->|<!\[CDATA\[([\s\S]*?)\]\]>|<\?[\s\S]*?\?>|<!DOCTYPE(?:[^>\[]|\[[\s\S]*?\])*>|<\/([^\s>]+)\s*>|<([^\s\/>!?]+)((?:\s+[^\s=\/>]+\s*=\s*(?:"[^"]*"|'[^']*'))*)\s*(\/?)>|([^<]+)/y;
    const open = [root], names = [""];
    const element = (tag) => native.create("svg", tag);
    let roots = 0;
    while (token.lastIndex < markup.length) {
      const found = token.exec(markup);
      if (!found) return false;
      const [, data, closed, name, attributes, empty, text] = found;
      const parent = open[open.length - 1];
      if (closed !== undefined) {
        if (open.length === 1 || names.pop() !== closed) return false;
        open.pop();
      } else if (name !== undefined) {
        if (open.length === 1 && roots++) return false;
        const made = parent.appendChild(element(name));
        for (const [, key, double, single] of attributes.matchAll(/([^\s=]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g)) made.setAttribute(key, xmlText(double ?? single));
        if (!empty) {
          open.push(made);
          names.push(name);
        }
      } else if (data !== undefined || (text !== undefined && open.length > 1)) {
        parent.appendChild(document.createTextNode(data ?? xmlText(text)));
      } else if (text !== undefined && text.trim()) return false;
    }
    return open.length === 1 && roots === 1;
  };
  const xmlDocument = (markup) => {
    const root = native.create("fragment", "");
    if (!xmlTree(markup.replace(/^\ufeff/, ""), root)) {
      root.textContent = "";
      root.appendChild(native.create("svg", "parsererror")).textContent = "The document is not well formed";
    }
    hidden(root, {
      documentElement: root.firstElementChild,
      createElement: (tag) => native.create("svg", String(tag)),
      createTextNode: (text) => document.createTextNode(text),
      importNode: (node, deep) => document.importNode(node, deep),
    });
    return root;
  };
  class DOMParser {
    parseFromString(markup, type) {
      if (/[\/+]xml$/.test(String(type))) return xmlDocument(String(markup));
      const root = native.create("fragment", "");
      const top = root.appendChild(document.createElement("html"));
      const head = top.appendChild(document.createElement("head"));
      const body = top.appendChild(document.createElement("body"));
      body.append(...native.parse(String(markup), "body").childNodes);
      for (const node of [...body.children]) if (/^(TITLE|META|LINK|BASE)$/.test(node.tagName)) head.appendChild(node);
      hidden(root, {
        documentElement: top, head, body,
        get title() { return (head.querySelector("title") || { textContent: "" }).textContent; },
        createElement: (tag) => document.createElement(tag),
        createTextNode: (text) => document.createTextNode(text),
        createDocumentFragment: () => document.createDocumentFragment(),
        importNode: (node, deep) => document.importNode(node, deep),
      });
      return root;
    }
  }
  class XMLSerializer {
    serializeToString(node) { return node.outerHTML || node.textContent; }
  }

  const urlFields = ["href", "origin", "protocol", "host", "hostname", "port", "pathname", "search", "hash"];
  class URLSearchParams {
    constructor(init = "") {
      let list = [];
      if (typeof init === "string") {
        for (const part of init.replace(/^\?/, "").split("&")) {
          if (!part) continue;
          const at = part.indexOf("=");
          list.push(at < 0 ? [native.formDecode(part), ""] : [native.formDecode(part.slice(0, at)), native.formDecode(part.slice(at + 1))]);
        }
      } else if (init && typeof init[Symbol.iterator] === "function") list = [...init].map(([key, value]) => [String(key), String(value)]);
      else if (init) list = Object.entries(init).map(([key, value]) => [key, String(value)]);
      Object.defineProperty(this, TOKEN, { value: { list, changed: null } });
    }
    get size() { return this[TOKEN].list.length; }
    get(name) {
      const found = this[TOKEN].list.find((item) => item[0] === String(name));
      return found ? found[1] : null;
    }
    getAll(name) { return this[TOKEN].list.filter((item) => item[0] === String(name)).map((item) => item[1]); }
    has(name) { return this[TOKEN].list.some((item) => item[0] === String(name)); }
    append(name, value) { this[TOKEN].list.push([String(name), String(value)]); notify(this); }
    set(name, value) {
      const list = this[TOKEN].list;
      const at = list.findIndex((item) => item[0] === String(name));
      if (at < 0) return this.append(name, value);
      this[TOKEN].list = list.filter((item, i) => i <= at || item[0] !== String(name));
      this[TOKEN].list[at] = [String(name), String(value)];
      notify(this);
    }
    delete(name) {
      this[TOKEN].list = this[TOKEN].list.filter((item) => item[0] !== String(name));
      notify(this);
    }
    sort() {
      this[TOKEN].list.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
      notify(this);
    }
    forEach(callback, self) { for (const [key, value] of this[TOKEN].list) callback.call(self, value, key, this); }
    entries() { return this[TOKEN].list.map((item) => item.slice()).values(); }
    keys() { return this[TOKEN].list.map((item) => item[0]).values(); }
    values() { return this[TOKEN].list.map((item) => item[1]).values(); }
    [Symbol.iterator]() { return this.entries(); }
    toString() { return this[TOKEN].list.map(([key, value]) => native.formEncode(key) + "=" + native.formEncode(value)).join("&"); }
  }
  const notify = (params) => params[TOKEN].changed && params[TOKEN].changed();
  class URL {
    constructor(text, base) {
      const parts = native.url(String(text), base === undefined ? undefined : String(base));
      if (!parts) throw new TypeError("Invalid URL: " + text);
      Object.defineProperty(this, TOKEN, { value: { parts, params: null } });
    }
    static canParse(text, base) { return native.url(String(text), base) !== null; }
    static parse(text, base) { return URL.canParse(text, base) ? new URL(text, base) : null; }
    static createObjectURL(blob) {
      if (blob instanceof MediaSource) {
        const address = "blob:" + native.origin() + "/" + crypto.randomUUID();
        streams.set(address, blob);
        return address;
      }
      if (!(blob instanceof Blob)) throw new TypeError("An object address needs a blob");
      const address = "blob:" + native.origin() + "/" + crypto.randomUUID();
      native.blob(address, blob.type, blob[TOKEN]);
      return address;
    }
    static revokeObjectURL(address) {
      if (streams.has(String(address))) return void setTimeout(() => streams.delete(String(address)), 10000);
      native.unblob(String(address));
    }
    get username() { return ""; }
    get password() { return ""; }
    get searchParams() {
      const own = this[TOKEN];
      if (!own.params) {
        own.params = new URLSearchParams(this.search);
        own.params[TOKEN].changed = () => rebuild(this, { search: own.params.toString() });
      }
      return own.params;
    }
    toString() { return this.href; }
    toJSON() { return this.href; }
  }
  const prefixed = (sign, value) => (value === "" || value === sign ? "" : value.startsWith(sign) ? value : sign + value);
  const rebuild = (url, change) => {
    const now = {};
    urlFields.forEach((name, index) => (now[name] = url[TOKEN].parts[index]));
    if (change.host !== undefined) now.host = change.host;
    if (change.hostname !== undefined) now.host = change.hostname + (now.port ? ":" + now.port : "");
    if (change.port !== undefined) now.host = now.hostname + (change.port === "" ? "" : ":" + change.port);
    if (change.protocol !== undefined) now.protocol = change.protocol.replace(/:?$/, ":");
    if (change.pathname !== undefined) now.pathname = prefixed("/", change.pathname);
    if (change.search !== undefined) now.search = prefixed("?", change.search);
    if (change.hash !== undefined) now.hash = prefixed("#", change.hash);
    const parts = native.url(now.protocol + (now.host ? "//" : "") + now.host + now.pathname + now.search + now.hash);
    if (parts) url[TOKEN].parts = parts;
  };
  urlFields.forEach((name, index) => {
    Object.defineProperty(URL.prototype, name, {
      configurable: true,
      enumerable: true,
      get() { return this[TOKEN].parts[index]; },
      set(value) {
        if (name === "href") {
          const parts = native.url(String(value));
          if (!parts) throw new TypeError("Invalid URL: " + value);
          this[TOKEN].parts = parts;
        } else if (name !== "origin") rebuild(this, { [name]: String(value) });
        if (this[TOKEN].params && (name === "href" || name === "search")) this[TOKEN].params[TOKEN].list = new URLSearchParams(this.search)[TOKEN].list;
      },
    });
  });

  class Location {
    assign(url) { native.navigate(url); }
    replace(url) { native.navigate(url); }
    reload() { native.reload(); }
    toString() { return this.href; }
  }
  const location = Object.create(Location.prototype);
  urlFields.forEach((name, index) => {
    Object.defineProperty(location, name, {
      enumerable: true,
      get: () => native.url()[index],
      set(value) {
        if (name === "origin") return;
        if (name === "href") return native.navigate(value);
        const url = new URL(native.url()[0]);
        url[name] = value;
        native.navigate(url.href);
      },
    });
  });
  const entries = [{ state: null, url: native.url()[0] }];
  let entry = 0;
  class History {
    get length() { return entries.length; }
    get state() { return entries[entry].state; }
    get scrollRestoration() { return "auto"; }
    set scrollRestoration(value) {}
    pushState(state, title, url) {
      changeAddress(url, true);
      entries.length = ++entry;
      entries.push({ state: structuredClone(state), url: native.url()[0] });
    }
    replaceState(state, title, url) {
      changeAddress(url, false);
      entries[entry] = { state: structuredClone(state), url: native.url()[0] };
    }
    go(by = 0) {
      if (by === 0) return native.reload();
      if (!entries[entry + by]) return;
      native.timer(() => {
        if (!entries[entry + by]) return;
        const oldURL = entries[entry].url;
        entry += by;
        native.address(entries[entry].url);
        send(global, new PopStateEvent("popstate", { state: entries[entry].state }));
        if (oldURL.split("#")[0] === entries[entry].url.split("#")[0]) send(global, new HashChangeEvent("hashchange", { oldURL, newURL: entries[entry].url }));
      }, 0);
    }
    back() { this.go(-1); }
    forward() { this.go(1); }
  }
  const changeAddress = (url, isNew) => {
    if (url === undefined || url === null) url = native.url()[0];
    if (!native.address(String(url), isNew)) throw new DOMException("The address belongs to another origin", "SecurityError");
  };
  const history = Object.create(History.prototype);

  class Storage {
    getItem(key) { return native.stored(this[TOKEN], "get", String(key)); }
    setItem(key, value) {
      if (!native.stored(this[TOKEN], "set", String(key), String(value))) throw new DOMException("The storage is full", "QuotaExceededError");
    }
    removeItem(key) { native.stored(this[TOKEN], "remove", String(key)); }
    clear() { native.stored(this[TOKEN], "clear", ""); }
    key(index) { return native.stored(this[TOKEN], "keys", "")[index] ?? null; }
    get length() { return native.stored(this[TOKEN], "keys", "").length; }
  }
  const makeStorage = (area) => {
    const target = Object.create(Storage.prototype);
    Object.defineProperty(target, TOKEN, { value: area });
    const known = (key) => typeof key !== "string" || key in Storage.prototype;
    return new Proxy(target, {
      get(on, key) { return known(key) ? on[key] : on.getItem(key) ?? undefined; },
      set(on, key, value) {
        on.setItem(key, value);
        return true;
      },
      has(on, key) { return known(key) ? key in on : on.getItem(key) !== null; },
      deleteProperty(on, key) {
        on.removeItem(key);
        return true;
      },
      ownKeys() { return native.stored(area, "keys", ""); },
      getOwnPropertyDescriptor(on, key) {
        const value = typeof key === "string" ? on.getItem(key) : null;
        return value === null ? undefined : { value, writable: true, enumerable: true, configurable: true };
      },
    });
  };

  class AbortSignal extends EventTarget {
    constructor() {
      super();
      this.aborted = false;
      this.reason = undefined;
    }
    throwIfAborted() { if (this.aborted) throw this.reason; }
    static abort(reason) {
      const controller = new AbortController();
      controller.abort(reason);
      return controller.signal;
    }
    static timeout(time) {
      const controller = new AbortController();
      native.timer(() => controller.abort(new DOMException("The time is over", "TimeoutError")), time);
      return controller.signal;
    }
    static any(signals) {
      const controller = new AbortController();
      for (const signal of signals) {
        if (signal.aborted) controller.abort(signal.reason);
        else signal.addEventListener("abort", () => controller.abort(signal.reason));
      }
      return controller.signal;
    }
  }
  class AbortController {
    constructor() { this.signal = new AbortSignal(); }
    abort(reason) {
      if (this.signal.aborted) return;
      this.signal.aborted = true;
      this.signal.reason = reason === undefined ? new DOMException("The operation was aborted", "AbortError") : reason;
      send(this.signal, new Event("abort"));
    }
  }

  class Headers {
    constructor(init) {
      Object.defineProperty(this, TOKEN, { value: new Map() });
      if (!init) return;
      for (const [name, value] of typeof init[Symbol.iterator] === "function" ? init : Object.entries(init)) this.append(name, value);
    }
    append(name, value) {
      name = String(name).toLowerCase();
      const old = this[TOKEN].get(name);
      this[TOKEN].set(name, old === undefined ? String(value).trim() : old + ", " + String(value).trim());
    }
    set(name, value) { this[TOKEN].set(String(name).toLowerCase(), String(value).trim()); }
    get(name) { return this[TOKEN].get(String(name).toLowerCase()) ?? null; }
    has(name) { return this[TOKEN].has(String(name).toLowerCase()); }
    delete(name) { this[TOKEN].delete(String(name).toLowerCase()); }
    forEach(callback, self) { for (const [name, value] of this) callback.call(self, value, name, this); }
    entries() { return [...this[TOKEN]].sort((a, b) => (a[0] < b[0] ? -1 : 1)).values(); }
    keys() { return [...this.entries()].map((item) => item[0]).values(); }
    values() { return [...this.entries()].map((item) => item[1]).values(); }
    [Symbol.iterator]() { return this.entries(); }
  }

  class Blob {
    constructor(parts = [], options = {}) {
      const pieces = Array.from(parts, bytesOf);
      const all = new Uint8Array(pieces.reduce((sum, piece) => sum + piece.length, 0));
      let at = 0;
      for (const piece of pieces) {
        all.set(piece, at);
        at += piece.length;
      }
      this.type = String(options.type || "").toLowerCase();
      Object.defineProperty(this, TOKEN, { value: all });
    }
    get size() { return this[TOKEN].length; }
    text() { return Promise.resolve(native.decode(this[TOKEN])); }
    arrayBuffer() { return Promise.resolve(this[TOKEN].slice().buffer); }
    slice(from, to, type) { return new Blob([this[TOKEN].slice(from, to)], { type }); }
  }
  class File extends Blob {
    constructor(parts, name, options) {
      super(parts, options);
      this.name = String(name);
      this.lastModified = Date.now();
    }
  }
  const bytesOf = (value) => {
    if (value instanceof Blob) return value[TOKEN];
    if (value instanceof ArrayBuffer) return new Uint8Array(value);
    if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
    return native.encode(String(value));
  };
  const picks = new WeakMap();
  const fileList = (files) => Object.assign(files, { item(index) { return this[index] || null; } });
  const filesOf = (input) => {
    const known = picks.get(input) || { serial: 0, list: fileList([]) };
    const fresh = native.picked(input, known.serial);
    if (fresh === null) {
      picks.set(input, known);
      return known.list;
    }
    const [serial, ...entries] = fresh;
    const list = fileList(entries.map(([path, type, bytes]) => {
      const file = new File([bytes], path.slice(path.lastIndexOf("/") + 1), { type });
      file.webkitRelativePath = path.includes("/") ? path : "";
      return file;
    }));
    picks.set(input, { serial, list });
    return list;
  };
  class FormData {
    constructor(form, button) {
      const list = form ? native.entries(form, button) : [];
      for (const input of form ? form.querySelectorAll("input[type=file][name]") : []) {
        for (const file of filesOf(input)) list.push([input.name, file]);
      }
      Object.defineProperty(this, TOKEN, { value: { list } });
    }
    append(name, value) { this[TOKEN].list.push([String(name), value instanceof Blob ? value : String(value)]); }
    set(name, value) {
      this.delete(name);
      this.append(name, value);
    }
    delete(name) { this[TOKEN].list = this[TOKEN].list.filter((item) => item[0] !== String(name)); }
    get(name) {
      const found = this[TOKEN].list.find((item) => item[0] === String(name));
      return found ? found[1] : null;
    }
    getAll(name) { return this[TOKEN].list.filter((item) => item[0] === String(name)).map((item) => item[1]); }
    has(name) { return this[TOKEN].list.some((item) => item[0] === String(name)); }
    forEach(callback, self) { for (const [name, value] of this[TOKEN].list) callback.call(self, value, name, this); }
    entries() { return this[TOKEN].list.map((item) => item.slice()).values(); }
    keys() { return this[TOKEN].list.map((item) => item[0]).values(); }
    values() { return this[TOKEN].list.map((item) => item[1]).values(); }
    [Symbol.iterator]() { return this.entries(); }
  }
  const packBody = (body) => {
    if (body === undefined || body === null) return [undefined, null];
    if (body instanceof URLSearchParams) return [body.toString(), "application/x-www-form-urlencoded;charset=UTF-8"];
    if (body instanceof FormData) {
      const mark = "----nook" + Math.random().toString(36).slice(2);
      const quote = (text) => text.replace(/\r?\n/g, "%0D%0A").replace(/"/g, "%22");
      const parts = body[TOKEN].list.map(([name, value]) => {
        const isFile = value instanceof Blob;
        const head = "--" + mark + '\r\nContent-Disposition: form-data; name="' + quote(name) + '"' + (isFile ? '; filename="' + quote(value.name || "blob") + '"\r\nContent-Type: ' + (value.type || "application/octet-stream") : "") + "\r\n\r\n";
        return [head, value, "\r\n"];
      });
      return [new Blob([...parts.flat(), "--" + mark + "--\r\n"])[TOKEN], "multipart/form-data; boundary=" + mark];
    }
    if (body instanceof Blob) return [body[TOKEN], body.type || null];
    if (body instanceof ArrayBuffer || ArrayBuffer.isView(body)) return [bytesOf(body), null];
    return [String(body), "text/plain;charset=UTF-8"];
  };
  const settled = () => {
    const wait = {};
    wait.promise = new Promise((resolve, reject) => Object.assign(wait, { resolve, reject }));
    wait.promise.catch(() => {});
    return wait;
  };
  class ReadableStream {
    constructor(source = {}, strategy = {}) {
      const own = { source, chunks: [], readers: [], state: "open", error: undefined, limit: strategy.highWaterMark === undefined ? 1 : strategy.highWaterMark, isPulling: false, closed: settled() };
      Object.defineProperty(this, TOKEN, { value: own });
      this.locked = false;
      own.controller = {
        get desiredSize() { return own.state === "open" ? own.limit - own.chunks.length : own.state === "closed" ? 0 : null; },
        enqueue: (value) => {
          if (own.state !== "open" || own.isEnding) throw new TypeError("The stream is closed");
          if (own.readers.length) own.readers.shift().resolve({ value, done: false });
          else own.chunks.push(value);
          this[STATE]();
        },
        close: () => {
          own.isEnding = true;
          if (!own.chunks.length) this[HANDLERS]();
        },
        error: (error) => {
          if (own.state !== "open") return;
          own.state = "failed";
          own.error = error;
          own.chunks = [];
          for (const reader of own.readers.splice(0)) reader.reject(error);
          own.closed.reject(error);
        },
      };
      Promise.resolve(source.start && source.start(own.controller)).then(() => { own.isReady = true; this[STATE](); }, own.controller.error);
    }
    [HANDLERS]() {
      const own = this[TOKEN];
      if (own.state !== "open") return;
      own.state = "closed";
      for (const reader of own.readers.splice(0)) reader.resolve({ value: undefined, done: true });
      own.closed.resolve();
    }
    [STATE]() {
      const own = this[TOKEN];
      if (!own.source.pull || !own.isReady || own.isPulling || own.isEnding || own.state !== "open" || (own.chunks.length >= own.limit && !own.readers.length)) return;
      own.isPulling = true;
      Promise.resolve().then(() => own.source.pull(own.controller)).then(() => { own.isPulling = false; if (own.readers.length || own.chunks.length < own.limit) native.job(() => this[STATE]()); }, own.controller.error);
    }
    getReader() {
      if (this.locked) throw new TypeError("The stream is locked");
      this.locked = true;
      const own = this[TOKEN];
      const stream = this;
      return {
        closed: own.closed.promise,
        read() {
          if (own.chunks.length) {
            const value = own.chunks.shift();
            if (own.isEnding && !own.chunks.length) stream[HANDLERS]();
            stream[STATE]();
            return Promise.resolve({ value, done: false });
          }
          if (own.state === "failed") return Promise.reject(own.error);
          if (own.state === "closed") return Promise.resolve({ value: undefined, done: true });
          const wait = settled();
          own.readers.push(wait);
          stream[STATE]();
          return wait.promise;
        },
        cancel(reason) { return stream[TOKEN].source.cancel ? (stream[HANDLERS](), Promise.resolve(own.source.cancel(reason))) : (stream[HANDLERS](), Promise.resolve()); },
        releaseLock() { stream.locked = false; },
      };
    }
    cancel(reason) { return this.getReader().cancel(reason); }
    async *[Symbol.asyncIterator]() {
      const reader = this.getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done) return;
        yield value;
      }
    }
    values() { return this[Symbol.asyncIterator](); }
    tee() {
      const reader = this.getReader();
      const sides = [];
      const pull = async () => {
        const { value, done } = await reader.read();
        for (const side of sides) done ? side.close() : side.enqueue(value);
      };
      const make = () => new ReadableStream({ start(controller) { sides.push(controller); }, pull });
      return [make(), make()];
    }
    async pipeTo(target, options = {}) {
      const writer = target.getWriter();
      try {
        for await (const chunk of this) await writer.write(chunk);
        if (!options.preventClose) await writer.close();
      } catch (error) {
        if (!options.preventAbort) await writer.abort(error);
        throw error;
      }
    }
    pipeThrough(pair, options) {
      this.pipeTo(pair.writable, options).catch(() => {});
      return pair.readable;
    }
    static from(source) {
      const items = (source[Symbol.asyncIterator] || source[Symbol.iterator]).call(source);
      return new ReadableStream({
        async pull(controller) {
          const { value, done } = await items.next();
          if (done) controller.close();
          else controller.enqueue(value);
        },
      });
    }
  }
  class WritableStream {
    constructor(sink = {}) {
      this.locked = false;
      const controller = { error() {}, signal: new AbortController().signal };
      Object.defineProperty(this, TOKEN, { value: { sink, controller, last: Promise.resolve(sink.start && sink.start(controller)), closed: settled() } });
    }
    getWriter() {
      this.locked = true;
      const own = this[TOKEN];
      const step = (name, ...values) => (own.last = own.last.then(() => own.sink[name] && own.sink[name](...values)));
      return {
        desiredSize: 1,
        ready: Promise.resolve(),
        closed: own.closed.promise,
        write: (chunk) => step("write", chunk, own.controller),
        close: () => step("close").then(own.closed.resolve),
        abort: (reason) => step("abort", reason).then(() => own.closed.reject(reason)),
        releaseLock: () => { this.locked = false; },
      };
    }
    close() { return this.getWriter().close(); }
    abort(reason) { return this.getWriter().abort(reason); }
  }
  class TransformStream {
    constructor(change = {}) {
      let out;
      this.readable = new ReadableStream({ start(controller) { out = controller; } });
      out.terminate = out.close;
      this.writable = new WritableStream({
        start: () => change.start && change.start(out),
        write: (chunk) => (change.transform ? change.transform(chunk, out) : out.enqueue(chunk)),
        async close() {
          if (change.flush) await change.flush(out);
          out.close();
        },
        abort: (reason) => out.error(reason),
      });
    }
  }
  class TextDecoderStream extends TransformStream {
    constructor(kind) {
      const decoder = new TextDecoder(kind);
      super({
        transform(chunk, out) {
          const text = decoder.decode(chunk, { stream: true });
          if (text) out.enqueue(text);
        },
        flush(out) {
          const text = decoder.decode();
          if (text) out.enqueue(text);
        },
      });
    }
  }
  class TextEncoderStream extends TransformStream {
    constructor() { super({ transform: (chunk, out) => out.enqueue(new TextEncoder().encode(chunk)) }); }
  }
  class FileReader extends EventTarget {
    constructor() {
      super();
      this.readyState = 0;
      this.result = this.error = null;
    }
    [STATE](blob, make) {
      this.readyState = 1;
      blob.arrayBuffer().then((buffer) => {
        this.result = make(new Uint8Array(buffer));
        this.readyState = 2;
        for (const type of ["load", "loadend"]) send(this, new ProgressEvent(type));
      });
    }
    readAsText(blob) { this[STATE](blob, (bytes) => native.decode(bytes)); }
    readAsArrayBuffer(blob) { this[STATE](blob, (bytes) => bytes.buffer); }
    readAsBinaryString(blob) { this[STATE](blob, (bytes) => Array.from(bytes, (byte) => String.fromCharCode(byte)).join("")); }
    readAsDataURL(blob) { this[STATE](blob, (bytes) => "data:" + (blob.type || "application/octet-stream") + ";base64," + native.btoa(Array.from(bytes, (byte) => String.fromCharCode(byte)).join(""))); }
    abort() {}
  }
  Object.assign(FileReader, { EMPTY: 0, LOADING: 1, DONE: 2 });
  handled(FileReader.prototype, ["load", "loadend", "error", "progress", "abort", "loadstart"]);
  class Unreachable extends EventTarget {
    constructor(url) {
      super();
      this.url = String(url);
      this.readyState = 0;
      native.timer(() => {
        if (this.readyState === 3) return;
        this.readyState = this instanceof WebSocket ? 3 : 2;
        send(this, new Event("error"));
        if (this instanceof WebSocket) send(this, new CloseEvent("close", { code: 1006, reason: "", wasClean: false }));
      }, 0);
    }
    close() { this.readyState = 3; }
  }
  handled(Unreachable.prototype, ["open", "message", "error", "close"]);
  class WebSocket extends Unreachable {
    constructor(url) {
      super(url);
      Object.assign(this, { binaryType: "blob", bufferedAmount: 0, extensions: "", protocol: "" });
    }
    send() { if (this.readyState === 0) throw new DOMException("The socket is not open", "InvalidStateError"); }
  }
  for (const on of [WebSocket, WebSocket.prototype]) Object.assign(on, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
  class EventSource extends Unreachable {}
  Object.assign(EventSource, { CONNECTING: 0, OPEN: 1, CLOSED: 2 });
  const CloseEvent = class CloseEvent extends eventType(Event, { code: 0, reason: "", wasClean: false }) {};
  const AnimationPlaybackEvent = class AnimationPlaybackEvent extends eventType(Event, { currentTime: null, timelineTime: null }) {};
  const TouchEvent = class TouchEvent extends eventType(UIEvent, { ...modifiers, touches: [], targetTouches: [], changedTouches: [] }) {};
  const DragEvent = class DragEvent extends eventType(MouseEvent, { dataTransfer: null }) {};
  const ClipboardEvent = class ClipboardEvent extends eventType(Event, { clipboardData: null }) {};
  const CompositionEvent = class CompositionEvent extends eventType(UIEvent, { data: "" }) {};
  const BeforeUnloadEvent = class BeforeUnloadEvent extends Event {};
  const ToggleEvent = class ToggleEvent extends eventType(Event, { oldState: "", newState: "" }) {};
  class Notification extends EventTarget {
    static get permission() { return "denied"; }
    static get maxActions() { return 0; }
    static requestPermission(done) {
      if (typeof done === "function") done("denied");
      return Promise.resolve("denied");
    }
    constructor(title, options = {}) {
      super();
      this.title = String(title);
      this.body = String(options.body ?? "");
      this.tag = String(options.tag ?? "");
      this.data = options.data ?? null;
      native.job(() => this.dispatchEvent(new Event("error")));
    }
    close() {}
  }
  handled(Notification.prototype, ["click", "close", "error", "show"]);
  const setPopover = (element, open) => {
    if (!element.hasAttribute("popover")) throw new DOMException("The element is not a popover", "NotSupportedError");
    if (native.popover(element) === open) return open;
    const states = { oldState: open ? "closed" : "open", newState: open ? "open" : "closed" };
    if (!element.dispatchEvent(new ToggleEvent("beforetoggle", { ...states, cancelable: open }))) return !open;
    if (open && element.getAttribute("popover") !== "manual") {
      for (const other of document.querySelectorAll("[popover]:popover-open")) {
        if (other.getAttribute("popover") !== "manual" && !other.contains(element)) setPopover(other, false);
      }
    }
    native.popover(element, open);
    queueMicrotask(() => element.dispatchEvent(new ToggleEvent("toggle", states)));
    return open;
  };
  for (const [name, value] of Object.entries({
    showPopover() { setPopover(this, true); },
    hidePopover() { setPopover(this, false); },
    togglePopover(force) {
      const wanted = typeof force === "object" ? force?.force : force;
      return setPopover(this, wanted === undefined ? !native.popover(this) : !!wanted);
    },
  })) Object.defineProperty(HTMLElement.prototype, name, { value, writable: true, configurable: true });
  const SecurityPolicyViolationEvent = class SecurityPolicyViolationEvent extends eventType(Event, { blockedURI: "", violatedDirective: "" }) {};
  class DataTransfer {
    constructor() {
      Object.defineProperty(this, TOKEN, { value: new Map() });
      Object.assign(this, { dropEffect: "none", effectAllowed: "all", files: [], items: [] });
    }
    get types() { return [...this[TOKEN].keys()]; }
    getData(kind) { return this[TOKEN].get(kind) || ""; }
    setData(kind, value) { this[TOKEN].set(kind, String(value)); }
    clearData(kind) { kind === undefined ? this[TOKEN].clear() : this[TOKEN].delete(kind); }
    setDragImage() {}
  }
  class DOMPointReadOnly {
    constructor(x = 0, y = 0, z = 0, w = 1) { Object.assign(this, { x, y, z, w }); }
    static fromPoint({ x, y, z, w } = {}) { return new this(x, y, z, w); }
  }
  class DOMPoint extends DOMPointReadOnly {}
  const plain = (...names) => Object.fromEntries(names.map((name) => [name, { [name]: class { constructor() { illegal(); } } }[name]]));
  const SHOWN = Symbol();
  const RENEW = Symbol();
  const running = new Set();
  const ownWords = ["easing", "offset", "composite"];
  const framesOf = (frames) => {
    if (!frames) return [];
    let list;
    if (typeof frames[Symbol.iterator] === "function") list = [...frames].map((frame) => ({ ...frame }));
    else {
      const names = Object.keys(frames).filter((name) => !ownWords.includes(name));
      const places = new Map();
      for (const name of names) {
        const values = [].concat(frames[name]);
        values.forEach((value, at) => {
          const offset = values.length === 1 ? 1 : at / (values.length - 1);
          places.set(offset, { ...places.get(offset), offset, [name]: value });
        });
      }
      list = [...places.values()].sort((a, b) => a.offset - b.offset);
    }
    const last = list.length - 1;
    list.forEach((frame, at) => {
      if (typeof frame.offset === "number") return;
      if (at === last) frame.offset = 1;
      else if (at === 0) frame.offset = 0;
      else {
        const next = list.findIndex((other, i) => i > at && (typeof other.offset === "number" || i === last));
        const end = typeof list[next].offset === "number" ? list[next].offset : 1;
        const from = list[at - 1].offset;
        frame.offset = from + (end - from) / (next - at + 1);
      }
    });
    return list;
  };
  const cssOf = (frame) => {
    const lines = Object.keys(frame).filter((name) => !ownWords.includes(name)).map((name) => {
      const own = name === "cssFloat" ? "float" : name.startsWith("--") ? name : name.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());
      return own + ":" + frame[name];
    });
    return lines.join(";") + ";animation-timing-function:" + (frame.easing || "linear");
  };
  let lastMotion = 0;
  class AnimationTimeline {
    get currentTime() { return native.clock(); }
  }
  class DocumentTimeline extends AnimationTimeline {}
  const documentTimeline = new DocumentTimeline();
  class AnimationEffect {
    getTiming() { return { ...this[STATE] }; }
    getComputedTiming() {
      const { duration, delay, endDelay, iterations } = this[STATE];
      const length = (Number(duration) || 0) * iterations;
      return { ...this[STATE], activeDuration: length, endTime: Math.max(0, delay + length + endDelay), localTime: null, progress: null, currentIteration: null };
    }
    updateTiming(changes) { Object.assign(this[STATE], changes); }
  }
  class KeyframeEffect extends AnimationEffect {
    constructor(target, frames, options) {
      super();
      this.target = target;
      const given = typeof options === "number" ? { duration: options } : options || {};
      this.pseudoElement = given.pseudoElement || null;
      this.composite = "replace";
      const pick = (name, other) => (given[name] === undefined ? other : given[name]);
      this[STATE] = {
        delay: pick("delay", 0), direction: pick("direction", "normal"), duration: pick("duration", "auto"), easing: pick("easing", "linear"),
        endDelay: pick("endDelay", 0), fill: pick("fill", "auto"), iterationStart: pick("iterationStart", 0), iterations: pick("iterations", 1),
      };
      this[TOKEN] = framesOf(frames);
    }
    getKeyframes() { return this[TOKEN].map((frame) => ({ ...frame })); }
    setKeyframes(frames) { this[TOKEN] = framesOf(frames); }
  }
  class Animation extends EventTarget {
    constructor(effect = null, timeline = documentTimeline) {
      super();
      this.effect = effect;
      this.timeline = timeline;
      this.id = "";
      this.replaceState = "active";
      this.pending = false;
      this[STATE] = { play: "idle", start: null, held: null, rate: 1, timer: 0, motion: ++lastMotion };
      this[RENEW]();
    }
    [RENEW]() {
      const state = this[STATE];
      state.finished = new Promise((resolve, reject) => { state.resolve = resolve; state.reject = reject; });
      state.finished.catch(() => {});
    }
    get finished() { return this[STATE].finished; }
    get ready() { return Promise.resolve(this); }
    get playState() { return this[STATE].play; }
    get startTime() { return this[STATE].start; }
    set startTime(value) { this[STATE].start = value; }
    get playbackRate() { return this[STATE].rate; }
    set playbackRate(value) { this[STATE].rate = value; }
    get currentTime() {
      const { play, start, held, rate } = this[STATE];
      return play === "running" ? (native.clock() - start) * rate : held;
    }
    set currentTime(value) {
      this[STATE].held = value;
      if (this[STATE].play === "running") this.play();
    }
    [SHOWN]() {
      const { effect } = this;
      const state = this[STATE];
      const frames = effect && effect[TOKEN];
      const isShown = state.play === "running" || state.play === "paused" || state.play === "finished";
      if (!effect || !effect.target || !frames.length || !isShown) return native.unmotion(state.motion);
      const timing = effect[STATE];
      const rate = Math.abs(state.rate) || 1;
      const pseudo = String(effect.pseudoElement || "").replace(/:/g, "");
      const list = frames.map((frame) => [frame.offset, cssOf(frame)]);
      const back = timing.direction.includes("reverse") !== state.rate < 0;
      const numbers = [(timing.delay || 0) / rate, (Number(timing.duration) || 0) / rate, timing.iterations, (state.held || 0) / rate];
      const flags = [back, timing.direction.startsWith("alternate"), /^(backwards|both)$/.test(timing.fill), /^(forwards|both)$/.test(timing.fill), state.play !== "running"];
      native.motion(effect.target, state.motion, list, numbers, flags, String(timing.easing), pseudo);
    }
    play() {
      const state = this[STATE];
      if (state.play === "finished") this[RENEW]();
      if (state.play === "finished" || state.held === null) state.held = 0;
      native.untimer(state.timer);
      state.start = native.clock() - state.held / (state.rate || 1);
      state.play = "running";
      this[SHOWN]();
      running.add(this);
      const end = this.effect ? this.effect.getComputedTiming().endTime : 0;
      if (end !== Infinity && state.rate) state.timer = native.timer(() => this.finish(), Math.max(0, (end - state.held) / Math.abs(state.rate)));
    }
    pause() {
      const state = this[STATE];
      state.held = this.currentTime || 0;
      native.untimer(state.timer);
      state.play = "paused";
      this[SHOWN]();
    }
    reverse() {
      this[STATE].rate = -this[STATE].rate;
      this[STATE].held = 0;
      this.play();
    }
    updatePlaybackRate(rate) { this[STATE].rate = rate; }
    persist() { this.replaceState = "persisted"; }
    commitStyles() {
      const { effect } = this;
      const last = effect && effect[TOKEN][effect[TOKEN].length - 1];
      if (!last || !effect.target) return;
      const shown = getComputedStyle(effect.target);
      for (const name of Object.keys(last)) if (!ownWords.includes(name)) effect.target.style[name] = shown[name] || last[name];
    }
    finish() {
      const state = this[STATE];
      native.untimer(state.timer);
      const timing = this.effect ? this.effect.getComputedTiming() : { endTime: 0, fill: "none" };
      state.held = timing.endTime;
      state.play = "finished";
      running.delete(this);
      this[SHOWN]();
      state.resolve(this);
      send(this, new AnimationPlaybackEvent("finish", { currentTime: state.held, timelineTime: native.clock() }));
    }
    cancel() {
      const state = this[STATE];
      if (state.play === "idle") return;
      native.untimer(state.timer);
      native.unmotion(state.motion);
      if (state.play !== "finished") state.reject(new DOMException("The animation was cancelled", "AbortError"));
      Object.assign(state, { play: "idle", start: null, held: null });
      this[RENEW]();
      running.delete(this);
      send(this, new AnimationPlaybackEvent("cancel", { currentTime: null, timelineTime: native.clock() }));
    }
  }
  handled(Animation.prototype, ["finish", "cancel", "remove"]);
  class VisualViewport extends EventTarget {
    get width() { return native.view()[0]; }
    get height() { return native.view()[1]; }
    get pageTop() { return native.view()[2]; }
    get pageLeft() { return 0; }
    get offsetTop() { return 0; }
    get offsetLeft() { return 0; }
    get scale() { return 1; }
  }
  handled(VisualViewport.prototype, ["resize", "scroll"]);

  class Body {
    get bodyUsed() { return this[TOKEN].isUsed; }
    get body() {
      const own = this[TOKEN];
      if (!own.stream && !own.bytes.length) return null;
      return (own.stream = own.stream || new ReadableStream({
        pull(controller) {
          own.isUsed = true;
          controller.enqueue(own.bytes.slice());
          controller.close();
        },
      }, { highWaterMark: 0 }));
    }
    [STATE](make) {
      const own = this[TOKEN];
      if (own.isUsed) return Promise.reject(new TypeError("The body was already read"));
      own.isUsed = true;
      return Promise.resolve(own.bytes).then(make);
    }
    text() { return this[STATE]((bytes) => native.decode(bytes)); }
    json() { return this[STATE]((bytes) => JSON.parse(native.decode(bytes))); }
    arrayBuffer() { return this[STATE]((bytes) => bytes.slice().buffer); }
    bytes() { return this[STATE]((bytes) => bytes.slice()); }
    blob() { return this[STATE]((bytes) => new Blob([bytes], { type: this.headers.get("content-type") || "" })); }
    formData() {
      return this[STATE]((bytes) => {
        const data = new FormData();
        for (const [name, value] of new URLSearchParams(native.decode(bytes))) data.append(name, value);
        return data;
      });
    }
  }
  const NO_BODY = new Set([101, 204, 205, 304]);
  class Response extends Body {
    constructor(body, init = {}) {
      super();
      const [packed, kind] = packBody(body);
      const { status = 200, statusText = "" } = init || {};
      if (!(status >= 200 && status <= 599)) throw new RangeError("The status is out of range");
      if (packed !== undefined && NO_BODY.has(status)) throw new TypeError("This status cannot have a body");
      const headers = new Headers((init || {}).headers);
      if (kind && !headers.has("content-type")) headers.set("content-type", kind);
      const bytes = packed === undefined ? new Uint8Array(0) : bytesOf(packed);
      Object.defineProperty(this, TOKEN, { value: { bytes, isUsed: false, status, statusText: String(statusText), headers, url: "", type: "default", redirected: false } });
    }
    get ok() { return this[TOKEN].status >= 200 && this[TOKEN].status < 300; }
    clone() {
      const own = this[TOKEN];
      if (own.isUsed) throw new TypeError("The body was already read");
      const copy = new Response(null);
      Object.assign(copy[TOKEN], own, { headers: new Headers(own.headers), stream: undefined });
      return copy;
    }
    static error() { return madeResponse({ status: 0, type: "error" }); }
    static json(data, init) { return new Response(JSON.stringify(data), { ...init, headers: { "content-type": "application/json" } }); }
    static redirect(url, status = 302) { return madeResponse({ status, headers: new Headers({ location: native.url(String(url), native.base())[0] }) }); }
  }
  const madeResponse = (parts) => {
    const response = new Response(null);
    Object.assign(response[TOKEN], parts);
    return response;
  };
  class Request extends Body {
    constructor(input, init) {
      super();
      const chosen = init || {};
      const from = input instanceof Request ? input[TOKEN] : null;
      const parts = from ? null : native.url(String(input), native.base());
      if (!from && !parts) throw new TypeError("Invalid URL: " + input);
      const method = String(chosen.method || (from && from.method) || "GET").toUpperCase();
      const headers = new Headers(chosen.headers || (from && from.headers));
      const [packed, kind] = packBody(chosen.body);
      if (packed !== undefined && (method === "GET" || method === "HEAD")) throw new TypeError("A GET request cannot have a body");
      if (kind && !headers.has("content-type")) headers.set("content-type", kind);
      if (from && from.isUsed && packed === undefined) throw new TypeError("The body was already read");
      const pick = (name, usual) => chosen[name] ?? (from ? from[name] : usual);
      const bytes = packed !== undefined ? bytesOf(packed) : from ? from.bytes : new Uint8Array(0);
      Object.defineProperty(this, TOKEN, {
        value: {
          bytes, isUsed: false, method, headers, url: from ? from.url : parts[0], signal: pick("signal", null) || new AbortController().signal, mode: pick("mode", "cors"),
          credentials: pick("credentials", "same-origin"), cache: pick("cache", "default"), redirect: pick("redirect", "follow"), referrer: pick("referrer", "about:client"),
          referrerPolicy: pick("referrerPolicy", ""), integrity: pick("integrity", ""), keepalive: Boolean(pick("keepalive", false)), destination: "",
        },
      });
    }
    clone() { return new Request(this); }
  }
  const innerParts = (type, names) => {
    for (const name of names.split(" ")) Object.defineProperty(type.prototype, name, { get() { return this[TOKEN][name]; }, enumerable: true, configurable: true });
  };
  innerParts(Response, "status statusText headers url type redirected");
  innerParts(Request, "method headers url signal mode credentials cache redirect referrer referrerPolicy integrity keepalive destination");
  const fetch = (input, init) =>
    new Promise((resolve, reject) => {
      const { method, url, headers, bytes, signal, cache, credentials } = new Request(input, init)[TOKEN];
      if (signal.aborted) return reject(signal.reason);
      if (url.startsWith("data:")) {
        const found = native.dataAt(url);
        if (!found) return reject(new TypeError("Failed to fetch"));
        return resolve(madeResponse({ status: 200, statusText: "OK", headers: new Headers({ "content-type": found[0] }), bytes: found[1], url, type: "basic" }));
      }
      const done = (status, landed, list, body) => {
        if (status === undefined) return reject(new TypeError("Failed to fetch"));
        const isEmpty = NO_BODY.has(status) || method === "HEAD";
        resolve(madeResponse({ status, headers: new Headers(list), bytes: new Uint8Array(isEmpty ? 0 : body), url: landed, type: "basic", redirected: landed !== url }));
      };
      const id = native.send(method, url, [...headers], bytes, done, ["no-store", "reload", "no-cache"].includes(cache), credentials);
      if (id !== null) {
        signal.addEventListener("abort", () => {
          native.abort(id);
          reject(signal.reason);
        });
      }
    });

  class XMLHttpRequestUpload extends EventTarget {}
  class XMLHttpRequest extends EventTarget {
    constructor() {
      super();
      Object.defineProperty(this, TOKEN, { value: { headers: new Headers(), id: null, reply: null, bytes: null } });
      this.readyState = 0;
      this.status = 0;
      this.statusText = "";
      this.responseType = "";
      this.responseURL = "";
      this.timeout = 0;
      this.withCredentials = false;
      this.upload = new XMLHttpRequestUpload();
    }
    open(method, url, isAsync = true) {
      if (!isAsync) throw new DOMException("Synchronous requests are not supported", "InvalidAccessError");
      const parts = native.url(String(url), native.base());
      if (!parts) throw new DOMException("The address is not valid", "SyntaxError");
      Object.assign(this[TOKEN], { method: String(method).toUpperCase(), url: parts[0], headers: new Headers(), reply: null, bytes: null });
      step(this, 1);
    }
    setRequestHeader(name, value) { this[TOKEN].headers.append(name, value); }
    overrideMimeType() {}
    send(body) {
      const own = this[TOKEN];
      const [packed, kind] = packBody(own.method === "GET" || own.method === "HEAD" ? null : body);
      if (kind && !own.headers.has("content-type")) own.headers.set("content-type", kind);
      let clock = null;
      own.id = native.send(own.method, own.url, [...own.headers], packed, (status, url, headers, bytes) => {
        if (clock !== null) native.untimer(clock);
        own.id = null;
        if (status === undefined) return this[STATE]("error");
        own.reply = new Headers(headers);
        own.bytes = new Uint8Array(bytes);
        this.status = status;
        this.responseURL = url;
        step(this, 2);
        step(this, 3);
        this[STATE]("load");
      }, false, this.withCredentials ? "include" : "same-origin");
      if (this.timeout > 0) {
        clock = native.timer(() => {
          native.abort(own.id);
          this[STATE]("timeout");
        }, this.timeout);
      }
    }
    [STATE](kind) {
      const length = this[TOKEN].bytes ? this[TOKEN].bytes.length : 0;
      const init = { loaded: length, total: length, lengthComputable: true };
      step(this, 4);
      if (kind === "load") send(this, new ProgressEvent("progress", init));
      send(this, new ProgressEvent(kind, init));
      send(this, new ProgressEvent("loadend", init));
    }
    abort() {
      if (this[TOKEN].id === null) return;
      native.abort(this[TOKEN].id);
      this[TOKEN].id = null;
      this[STATE]("abort");
      this.readyState = 0;
    }
    getResponseHeader(name) { return this[TOKEN].reply ? this[TOKEN].reply.get(name) : null; }
    getAllResponseHeaders() { return this[TOKEN].reply ? [...this[TOKEN].reply].map(([name, value]) => name + ": " + value + "\r\n").join("") : ""; }
    get responseText() { return this[TOKEN].bytes ? native.decode(this[TOKEN].bytes, this.getResponseHeader("content-type")) : ""; }
    get responseXML() { return this[TOKEN].bytes ? new DOMParser().parseFromString(this.responseText) : null; }
    get response() {
      const { bytes } = this[TOKEN];
      if (this.responseType === "" || this.responseType === "text") return this.responseText;
      if (!bytes) return null;
      if (this.responseType === "arraybuffer") return bytes.buffer;
      if (this.responseType === "blob") return new Blob([bytes], { type: this.getResponseHeader("content-type") || "" });
      if (this.responseType === "document") return this.responseXML;
      try {
        return JSON.parse(native.decode(bytes));
      } catch {
        return null;
      }
    }
  }
  Object.assign(XMLHttpRequest, { UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 });
  Object.assign(XMLHttpRequest.prototype, { UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 });
  handled(XMLHttpRequest.prototype, ["readystatechange", "load", "error", "abort", "timeout", "loadend", "loadstart", "progress"]);
  handled(AbortSignal.prototype, ["abort"]);
  const step = (request, state) => {
    request.readyState = state;
    send(request, new Event("readystatechange"));
  };

  const observers = new Set();
  class MutationObserver {
    constructor(callback) {
      if (typeof callback !== "function") throw new TypeError("The callback is not a function");
      Object.defineProperty(this, TOKEN, { value: { callback, targets: new Map(), records: [] } });
    }
    observe(target, options = {}) {
      const settings = { ...options };
      if (settings.attributeFilter || settings.attributeOldValue) settings.attributes = settings.attributes ?? true;
      if (settings.characterDataOldValue) settings.characterData = settings.characterData ?? true;
      this[TOKEN].targets.set(target, settings);
      observers.add(this);
      native.observe(target);
    }
    disconnect() {
      this[TOKEN].targets.clear();
      this[TOKEN].records = [];
      observers.delete(this);
    }
    takeRecords() { return this[TOKEN].records.splice(0); }
  }
  class MutationRecord {
    constructor(type, target, first, second) {
      const isList = type === "childList";
      const none = document.createDocumentFragment().childNodes;
      this.type = type;
      this.target = target;
      this.addedNodes = isList ? first : none;
      this.removedNodes = isList ? second : none;
      this.attributeName = type === "attributes" ? first : null;
      this.attributeNamespace = null;
      this.oldValue = isList ? null : second;
      this.previousSibling = null;
      this.nextSibling = null;
    }
  }
  const deliver = (raw) => {
    for (const item of raw) {
      const record = new MutationRecord(...item);
      const roots = item[4];
      for (const observer of observers) {
        for (const [root, settings] of observer[TOKEN].targets) {
          if (!settings[record.type]) continue;
          if (settings.attributeFilter && record.type === "attributes" && !settings.attributeFilter.includes(record.attributeName)) continue;
          if (record.target !== root && !(settings.subtree && roots.includes(root))) continue;
          observer[TOKEN].records.push(record);
          break;
        }
      }
    }
    for (const observer of [...observers]) {
      const records = observer.takeRecords();
      if (!records.length) continue;
      try {
        observer[TOKEN].callback.call(observer, records, observer);
      } catch (error) {
        failed(error);
      }
    }
  };

  const sights = new Set();
  let isLooking = false;
  const lookLater = () => {
    if (isLooking || !sights.size) return;
    isLooking = true;
    native.timer(() => {
      isLooking = false;
      for (const observer of [...sights]) observer[STATE]();
    }, 30);
  };
  class IntersectionObserverEntry {
    constructor(init) { this[TOKEN] = init; }
    get time() { return this[TOKEN].time; }
    get target() { return this[TOKEN].target; }
    get rootBounds() { return this[TOKEN].rootBounds; }
    get boundingClientRect() { return this[TOKEN].boundingClientRect; }
    get intersectionRect() { return this[TOKEN].intersectionRect; }
    get isIntersecting() { return this[TOKEN].isIntersecting; }
    get intersectionRatio() { return this[TOKEN].intersectionRatio; }
  }
  class IntersectionObserver {
    constructor(callback, options = {}) {
      const margins = String(options.rootMargin || "0px").trim().split(/\s+/).map((part) => (part.endsWith("%") ? { share: parseFloat(part) / 100 } : { px: parseFloat(part) || 0 }));
      this.root = options.root || null;
      this.rootMargin = options.rootMargin || "0px";
      this.thresholds = [].concat(options.threshold ?? 0);
      Object.defineProperty(this, TOKEN, { value: { callback, margins, seen: new Map() } });
    }
    observe(target) {
      if (!this[TOKEN].seen.has(target)) this[TOKEN].seen.set(target, null);
      sights.add(this);
      native.listen("scroll");
      lookLater();
    }
    unobserve(target) { this[TOKEN].seen.delete(target); }
    disconnect() {
      this[TOKEN].seen.clear();
      sights.delete(this);
    }
    takeRecords() { return []; }
    [STATE]() {
      const { callback, margins, seen } = this[TOKEN];
      const [width, height, top] = native.view();
      const wide = (item) => (item.share !== undefined ? item.share * height : item.px);
      const first = top - wide(margins[0]);
      const last = top + height + wide(margins[2] || margins[0]);
      const found = [];
      for (const [target, before] of [...seen]) {
        const box = native.bounds(target);
        if (box) box[1] -= native.above(target);
        const shown = box ? Math.max(0, Math.min(last, box[1] + box[3]) - Math.max(first, box[1])) : 0;
        const touches = !!box && box[1] <= last && box[1] + box[3] >= first && target.isConnected;
        const ratio = !touches ? 0 : box[3] ? shown / box[3] : 1;
        const level = touches ? this.thresholds.filter((limit) => ratio >= limit).length : -1;
        if (before === level) continue;
        seen.set(target, level);
        const rect = target.getBoundingClientRect();
        found.push(new IntersectionObserverEntry({
          target,
          isIntersecting: touches && level > 0,
          intersectionRatio: ratio,
          boundingClientRect: rect,
          intersectionRect: touches ? new DOMRect(rect.x, Math.max(first, box[1]) - top, rect.width, shown) : new DOMRect(),
          rootBounds: new DOMRect(0, first - top, width, last - first),
          time: native.clock(),
        }));
      }
      if (!found.length) return;
      try {
        callback.call(this, found, this);
      } catch (error) {
        failed(error);
      }
    }
  }
  const sizes = new Set();
  let isMeasuring = false;
  const measureLater = () => {
    if (isMeasuring || !sizes.size) return;
    isMeasuring = true;
    native.timer(() => {
      isMeasuring = false;
      for (const observer of [...sizes]) observer[STATE]();
    }, 30);
  };
  class ResizeObserver {
    constructor(callback) { Object.defineProperty(this, TOKEN, { value: { callback, seen: new Map() } }); }
    observe(target) {
      this[TOKEN].seen.set(target, "");
      sizes.add(this);
      measureLater();
    }
    unobserve(target) { this[TOKEN].seen.delete(target); }
    disconnect() {
      this[TOKEN].seen.clear();
      sizes.delete(this);
    }
    [STATE]() {
      const found = [];
      for (const [target, before] of [...this[TOKEN].seen]) {
        const { width, height } = target.getBoundingClientRect();
        if (before === width + " " + height) continue;
        this[TOKEN].seen.set(target, width + " " + height);
        const size = [{ inlineSize: width, blockSize: height }];
        found.push({ target, contentRect: new DOMRect(0, 0, width, height), borderBoxSize: size, contentBoxSize: size });
      }
      if (!found.length) return;
      try {
        this[TOKEN].callback.call(this, found, this);
      } catch (error) {
        failed(error);
      }
    }
  }
  class PerformanceObserver {
    observe() {}
    disconnect() {}
    takeRecords() { return []; }
  }
  PerformanceObserver.supportedEntryTypes = [];

  const upgrade = (element, type) => {
    if (element[upgraded]) return;
    element[upgraded] = true;
    building = element;
    try {
      new type();
      if (type.prototype.attributeChangedCallback) {
        for (const name of type.observedAttributes || []) {
          if (element.hasAttribute(name)) element.attributeChangedCallback(name, null, element.getAttribute(name), null);
        }
      }
    } catch (error) {
      failed(error);
    }
    building = null;
  };
  const grown = (root) => {
    for (const element of native.customs(root)) if (registry.has(element.localName)) upgrade(element, registry.get(element.localName));
    return root;
  };
  const react = (element, isAdded) => {
    if (isAdded && !element[upgraded]) {
      if (!element.isConnected) return;
      upgrade(element, registry.get(element.localName));
    }
    const callback = isAdded ? element.connectedCallback : element.disconnectedCallback;
    if (!callback || !element[upgraded]) return;
    try {
      callback.call(element);
    } catch (error) {
      failed(error);
    }
  };
  const connect = (elements, isAdded) => {
    const queued = [];
    for (const element of elements) {
      if (!registry.has(element.localName) || (isAdded ? !element.isConnected : !element[upgraded])) continue;
      const queue = element[reactions] || (element[reactions] = []);
      if (element[upgraded] || !queue.length) queue.push(isAdded);
      queued.push(element);
    }
    for (const element of queued) {
      while (element[reactions].length) react(element, element[reactions].shift());
    }
  };
  const customElements = {
    define(name, type) {
      name = String(name);
      if (!/^[a-z][^A-Z\s]*-[^A-Z\s]*$/.test(name)) throw new DOMException("The name of the element is not valid", "SyntaxError");
      if (registry.has(name)) throw new DOMException("The element is already defined", "NotSupportedError");
      registry.set(name, type);
      tagOf.set(type, name);
      native.shape("#custom", HTMLElement.prototype);
      native.define(name);
      connect(native.everywhere(name).filter((element) => !element[upgraded]), true);
      if (waiting.has(name)) waiting.get(name).resolve(type);
    },
    get(name) { return registry.get(name); },
    getName(type) { return tagOf.get(type) || null; },
    whenDefined(name) {
      if (registry.has(name)) return Promise.resolve(registry.get(name));
      if (!waiting.has(name)) {
        const wait = {};
        wait.promise = new Promise((resolve) => (wait.resolve = resolve));
        waiting.set(name, wait);
      }
      return waiting.get(name).promise;
    },
    upgrade(root) { grown(root); },
  };

  mix(Document, adopting);
  mix(Document, queried);
  mix(Document, counted);
  const queries = new Set();
  class MediaQueryList extends EventTarget {
    constructor(media) {
      super();
      this.media = String(media);
      Object.defineProperty(this, TOKEN, { value: { last: native.media(this.media) } });
    }
    get matches() { return native.media(this.media); }
    addEventListener(type, callback, options) {
      queries.add(this);
      super.addEventListener(type, callback, options);
    }
    addListener(callback) { this.addEventListener("change", callback); }
    removeListener(callback) { this.removeEventListener("change", callback); }
  }
  handled(MediaQueryList.prototype, ["change"]);

  const CSS = {
    supports(name, value) {
      if (value !== undefined) return native.supports(String(name), String(value));
      const inner = String(name).replace(/^\(|\)$/g, "");
      const at = inner.indexOf(":");
      return at > 0 && native.supports(inner.slice(0, at).trim(), inner.slice(at + 1).trim());
    },
    escape(text) {
      return String(text).replace(/[^\w\-\u0080-\uffff]|^\d|^-(?=\d|$)/g, (c) => (/\d/.test(c) ? "\\3" + c + " " : "\\" + c));
    },
  };

  const show = (value, depth = 0) => {
    if (typeof value === "string") return depth ? JSON.stringify(value) : value;
    if (value instanceof Error) return value.name + ": " + value.message;
    if (typeof value === "function") return "function " + value.name;
    if (value instanceof Node) return value.nodeName;
    if (typeof value !== "object" || value === null || depth > 2) return String(value);
    if (Array.isArray(value)) return "[" + value.slice(0, 50).map((item) => show(item, depth + 1)).join(", ") + "]";
    return "{" + Object.keys(value).slice(0, 30).map((key) => key + ": " + show(value[key], depth + 1)).join(", ") + "}";
  };
  const print = (...values) => native.log(values.map((value) => show(value)).join(" "));
  const console = { memory: {} };
  for (const name of ["log", "info", "warn", "error", "debug", "trace", "dir", "table"]) console[name] = print;
  for (const name of ["group", "groupCollapsed", "groupEnd", "time", "timeEnd", "timeLog", "count", "clear", "profile", "profileEnd"]) console[name] = () => {};
  console.assert = (value, ...rest) => { if (!value) print("Assertion failed:", ...rest); };

  const copy = (value, seen) => {
    if (typeof value === "function" || typeof value === "symbol" || value instanceof Node) throw new DOMException("The value cannot be cloned", "DataCloneError");
    if (typeof value !== "object" || value === null) return value;
    if (seen.has(value)) return seen.get(value);
    let made;
    if (value instanceof Date) return new Date(value.getTime());
    if (value instanceof RegExp) return new RegExp(value.source, value.flags);
    if (value instanceof ArrayBuffer) return value.slice(0);
    if (ArrayBuffer.isView(value)) return value.slice();
    if (value instanceof Map) {
      seen.set(value, (made = new Map()));
      for (const [key, item] of value) made.set(copy(key, seen), copy(item, seen));
      return made;
    }
    if (value instanceof Set) {
      seen.set(value, (made = new Set()));
      for (const item of value) made.add(copy(item, seen));
      return made;
    }
    if (value instanceof Error) return Object.assign(new value.constructor(value.message), { stack: value.stack });
    seen.set(value, (made = Array.isArray(value) ? new Array(value.length) : {}));
    for (const key of Object.keys(value)) made[key] = copy(value[key], seen);
    return made;
  };
  const structuredClone = (value) => copy(value, new Map());

  const frames = { next: 0, waiting: new Map(), timer: null };
  const requestAnimationFrame = (callback) => {
    const id = ++frames.next;
    frames.waiting.set(id, callback);
    if (frames.timer === null) {
      frames.timer = native.frame(() => {
        const ready = [...frames.waiting.values()];
        frames.waiting.clear();
        frames.timer = null;
        const now = native.clock();
        for (const item of ready) {
          try {
            item(now);
          } catch (error) {
            failed(error);
          }
        }
      });
    }
    return id;
  };

  class TextEncoder {
    get encoding() { return "utf-8"; }
    encode(text = "") { return native.encode(String(text)); }
    encodeInto(text, into) {
      const bytes = native.encode(String(text)).slice(0, into.length);
      into.set(bytes);
      return { read: text.length, written: bytes.length };
    }
  }
  class TextDecoder {
    constructor(label = "utf-8") { this.encoding = String(label).toLowerCase(); }
    decode(bytes) { return bytes === undefined ? "" : native.decode(bytesOf(bytes), "text/plain;charset=" + this.encoding); }
  }
  class BroadcastChannel extends EventTarget {
    constructor(name) {
      super();
      this.name = String(name);
    }
    postMessage() {}
    close() {}
  }
  const localPorts = new Map();
  class MessagePort extends EventTarget {
    postMessage(data, options) {
      const { id, isShut } = this[TOKEN];
      if (isShut) return;
      const { text, ports } = pack(data, transferred(options));
      native.mail(id, text, ports);
    }
    start() {
      const state = this[TOKEN];
      if (state.isOpen) return;
      state.isOpen = true;
      const waiting = state.waiting.splice(0);
      if (waiting.length) native.timer(() => waiting.forEach((text) => tellPort(this, text)), 0);
    }
    close() {
      const { id } = this[TOKEN];
      this[TOKEN].isShut = true;
      localPorts.delete(id);
      native.shut(id);
    }
    addEventListener(type, callback, options) { super.addEventListener(type, callback, options); }
  }
  const tellPort = (port, text) => {
    const { data, ports } = unpack(text);
    send(port, new MessageEvent("message", { data, ports }));
  };
  const makePort = (id) => {
    const port = Reflect.construct(MessagePort, []);
    Object.defineProperty(port, TOKEN, { value: { id, isOpen: false, isShut: false, waiting: [] } });
    localPorts.set(id, port);
    return port;
  };
  class MessageChannel {
    constructor() {
      const [first, second] = native.pair();
      this.port1 = makePort(first);
      this.port2 = makePort(second);
    }
  }
  handled(MessagePort.prototype, ["message", "messageerror"]);
  {
    const { get, set } = Object.getOwnPropertyDescriptor(MessagePort.prototype, "onmessage");
    Object.defineProperty(MessagePort.prototype, "onmessage", {
      configurable: true, enumerable: true, get,
      set(value) {
        set.call(this, value);
        this.start();
      },
    });
  }

  const views = { Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array, DataView };
  const errors = { Error, TypeError, RangeError, SyntaxError, ReferenceError, EvalError, URIError };
  const { stringify, parse } = JSON;
  const transferred = (options) => (Array.isArray(options) ? options : (options && options.transfer) || []);
  const bytesText = (buffer) => {
    const bytes = new Uint8Array(buffer);
    const parts = [];
    for (let at = 0; at < bytes.length; at += 8192) parts.push(String.fromCharCode(...bytes.subarray(at, at + 8192)));
    return native.btoa(parts.join(""));
  };
  const textBytes = (text) => {
    const source = native.atob(text);
    const bytes = new Uint8Array(source.length);
    for (let i = 0; i < source.length; i++) bytes[i] = source.charCodeAt(i);
    return bytes.buffer;
  };
  const pack = (root, transfer) => {
    const table = [];
    const seen = new Map();
    const ports = [];
    const rare = new Map([[undefined, 1], [Infinity, 3], [-Infinity, 4]]);
    const refuse = () => { throw new DOMException("The value cannot be cloned", "DataCloneError"); };
    const put = (value) => {
      if (typeof value === "string" || typeof value === "boolean" || value === null) return value;
      if (typeof value === "number" && Number.isFinite(value) && !Object.is(value, -0)) return value;
      if (rare.has(value)) return [-rare.get(value)];
      if (typeof value === "number") return [value === 0 ? -5 : -2];
      if (typeof value === "bigint") return [-6, String(value)];
      if (typeof value !== "object" || value instanceof Node) refuse();
      if (seen.has(value)) return [seen.get(value)];
      const at = table.length;
      seen.set(value, at);
      table.push(null);
      table[at] = describe(value);
      return [at];
    };
    const describe = (value) => {
      if (Array.isArray(value)) return ["a", Array.from(value, put)];
      if (value instanceof Date) return ["d", put(value.getTime())];
      if (value instanceof RegExp) return ["r", value.source, value.flags];
      if (value instanceof Map) return ["m", [...value].map(([key, item]) => [put(key), put(item)])];
      if (value instanceof Set) return ["s", [...value].map(put)];
      if (value instanceof ArrayBuffer) return ["b", bytesText(value)];
      if (ArrayBuffer.isView(value)) return ["v", value[Symbol.toStringTag] || "DataView", bytesText(value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength))];
      if (value instanceof Error) return ["e", value.name, String(value.message)];
      if (value instanceof MessagePort) {
        if (!transfer.includes(value)) refuse();
        const { id } = value[TOKEN];
        ports.push(id);
        localPorts.delete(id);
        value[TOKEN].isShut = true;
        return ["p", id];
      }
      if (value === global || value instanceof EventTarget) refuse();
      return ["o", Object.keys(value).map((key) => [key, put(value[key])])];
    };
    const top = put(root);
    const extra = transfer.filter((item) => item instanceof MessagePort).map(put);
    return { text: stringify([top, extra, table]), ports: ports.join(",") };
  };
  const unpack = (text) => {
    const [top, extra, table] = parse(text);
    const made = new Array(table.length);
    const get = (value) => {
      if (!Array.isArray(value)) return value;
      const [at] = value;
      if (at < 0) return [undefined, undefined, NaN, Infinity, -Infinity, -0][-at] ?? (at === -6 ? BigInt(value[1]) : at === -1 ? undefined : NaN);
      return at in made ? made[at] : build(at);
    };
    const build = (at) => {
      const [kind, first, second] = table[at];
      if (kind === "a") {
        const list = (made[at] = []);
        for (const item of first) list.push(get(item));
        return list;
      }
      if (kind === "o") {
        const object = (made[at] = {});
        for (const [key, item] of first) Object.defineProperty(object, key, { value: get(item), writable: true, enumerable: true, configurable: true });
        return object;
      }
      if (kind === "m") {
        const map = (made[at] = new Map());
        for (const [key, item] of first) map.set(get(key), get(item));
        return map;
      }
      if (kind === "s") {
        const set = (made[at] = new Set());
        for (const item of first) set.add(get(item));
        return set;
      }
      if (kind === "d") return (made[at] = new Date(get(first)));
      if (kind === "r") return (made[at] = new RegExp(first, second));
      if (kind === "b") return (made[at] = textBytes(first));
      if (kind === "v") return (made[at] = new (views[first] || Uint8Array)(textBytes(second)));
      if (kind === "p") return (made[at] = makePort(first));
      return (made[at] = Object.assign(new (errors[first] || Error)(second), {}));
    };
    return { data: get(top), ports: extra.map(get) };
  };

  class Worker extends EventTarget {
    constructor(url, options) {
      super();
      const { port1, port2 } = new MessageChannel();
      const { id } = port2[TOKEN];
      localPorts.delete(id);
      const window = native.work(String(url), id, String((options && options.name) || ""));
      if (window === null) throw new DOMException("The worker cannot be started from this address", "SecurityError");
      Object.defineProperty(this, TOKEN, { value: { port1, window } });
      port1.onmessage = ({ data, ports }) => {
        if (data && data[0] === "error") send(this, new ErrorEvent("error", { message: data[1] }));
        else send(this, new MessageEvent("message", { data: data[1], ports }));
      };
    }
    postMessage(data, options) { this[TOKEN].port1.postMessage(data, options); }
    terminate() {
      this[TOKEN].port1.close();
      native.unwork(this[TOKEN].window);
    }
  }
  handled(Worker.prototype, ["message", "messageerror", "error"]);
  let workerPort = null;
  const beWorker = (id, name, address) => {
    workerPort = makePort(id);
    const gone = "window document parent top frames frameElement opener localStorage sessionStorage history alert confirm prompt open screen scrollTo scroll scrollBy scrollX scrollY innerWidth innerHeight outerWidth outerHeight pageXOffset pageYOffset length visualViewport matchMedia getComputedStyle getSelection moveTo resizeTo print stop customElements requestAnimationFrame cancelAnimationFrame Window Document HTMLElement Element Node";
    for (const key of gone.split(" ")) delete global[key];
    class WorkerGlobalScope extends EventTarget {}
    class DedicatedWorkerGlobalScope extends WorkerGlobalScope {}
    Object.setPrototypeOf(global, DedicatedWorkerGlobalScope.prototype);
    const parts = native.url(address) || native.url();
    const [href, origin, protocol] = parts;
    hidden(global, {
      WorkerGlobalScope, DedicatedWorkerGlobalScope,
      postMessage: (data, options) => workerPort.postMessage(["message", data], options),
      close: () => workerPort.close(),
      importScripts(...urls) {
        for (const url of urls) {
          const source = native.imported(String(url));
          if (source === null) throw new DOMException("The script is on its way", "NetworkError");
          if (source === false) throw new DOMException("The script cannot be loaded: " + url, "NetworkError");
          native.evaluate(source);
        }
      },
    });
    Object.defineProperty(global, "name", { value: name, configurable: true, writable: true });
    Object.defineProperty(global, "location", { value: Object.assign(new URL(parts ? address : href), {}), configurable: true });
  };
  const ownWindow = native.windows()[0];
  const otherWindows = new Map();
  const denied = () => { throw new DOMException("The page of another site cannot be touched", "SecurityError"); };
  const windowOf = (id) => {
    if (id === ownWindow) return global;
    if (otherWindows.has(id)) return otherWindows.get(id);
    const placeOf = new Proxy({}, {
      get: (_, name) => (name === "replace" || name === "assign" ? (url) => native.go(id, String(url)) : typeof name === "symbol" ? undefined : denied()),
      set: (_, name, value) => (name === "href" ? (native.go(id, String(value)), true) : denied()),
    });
    const parts = {
      postMessage(data, target, options) {
        const wanted = target && typeof target === "object" ? target.targetOrigin : target;
        const list = transferred(target && typeof target === "object" ? target : options);
        const at = wanted === undefined || wanted === "/" ? native.origin() : String(wanted);
        const parsed = at === "*" ? null : native.url(at);
        if (at !== "*" && at !== "null" && !parsed) throw new DOMException("The target origin is not valid: " + at, "SyntaxError");
        const { text, ports } = pack(data, list);
        native.post(id, parsed ? parsed[1] : at, text, ports);
      },
      focus() {}, blur() {}, close() {},
    };
    const known = {
      window: () => proxy, self: () => proxy, frames: () => proxy, parent: () => windowOf(native.windows(id)[1]), top: () => windowOf(native.windows(id)[2]),
      length: () => native.windows(id)[3].length, closed: () => !native.windows(id)[4], opener: () => null, location: () => placeOf, then: () => undefined,
    };
    const proxy = new Proxy(Object.create(null), {
      get(_, name) {
        if (typeof name === "symbol") return undefined;
        if (name in parts) return parts[name];
        if (name in known) return known[name]();
        if (/^\d+$/.test(name)) {
          const child = native.windows(id)[3][name];
          return child === undefined ? undefined : windowOf(child);
        }
        const child = native.named(id, name);
        return child === null ? denied() : windowOf(child);
      },
      set: (_, name, value) => (name === "location" ? (native.go(id, String(value)), true) : denied()),
      has: (_, name) => name in parts || name in known,
      ownKeys: () => [],
      getOwnPropertyDescriptor: () => undefined,
      getPrototypeOf: () => null,
      deleteProperty: denied,
      defineProperty: denied,
    });
    otherWindows.set(id, proxy);
    return proxy;
  };
  const emptyWindows = new WeakMap();
  const emptyWindowOf = (element) => {
    if (emptyWindows.has(element)) return emptyWindows.get(element);
    const own = implementation.createHTMLDocument("");
    const values = Object.create(null);
    const about = { href: "about:blank", protocol: "about:", host: "", hostname: "", pathname: "blank", search: "", hash: "", origin: "null", toString: () => "about:blank", replace: (url) => { element.src = url; }, assign: (url) => { element.src = url; } };
    Object.assign(values, { document: own, parent: global, top: windowOf(native.windows()[2]), frameElement: element, location: about, name: element.name, length: 0, closed: false, opener: null });
    const written = [];
    Object.defineProperties(own, {
      open: { value: () => ((written.length = 0), own), configurable: true },
      write: { value: (...parts) => void written.push(...parts), configurable: true },
      writeln: { value: (...parts) => void written.push(...parts, "\n"), configurable: true },
      close: { value: () => { if (written.length) element.srcdoc = written.splice(0).join(""); }, configurable: true },
      defaultView: { get: () => proxy, configurable: true },
    });
    const proxy = new Proxy(values, {
      get(_, name) {
        if (name === "window" || name === "self" || name === "frames" || name === "globalThis") return proxy;
        return name in values ? values[name] : global[name];
      },
      set(_, name, value) {
        if (name === "location") element.src = value;
        else values[name] = value;
        return true;
      },
      has: (_, name) => name in values || name in global,
    });
    emptyWindows.set(element, proxy);
    return proxy;
  };
  handled(BroadcastChannel.prototype, ["message"]);

  const refused = (text, name = "NotAllowedError") => Promise.reject(new DOMException(text, name));
  const agent = native.agent();
  const IDLE_SLICE = 12;
  const activation = { at: null };
  const activating = new Set(["pointerdown", "mousedown", "pointerup", "click", "keydown"]);
  const giveText = (text) => {
    if (!navigator.userActivation.isActive) throw new DOMException("Copying needs a click", "NotAllowedError");
    native.copy(text);
  };
  const copyChosen = (document, type) => {
    if (!navigator.userActivation.isActive) return false;
    const { node, range } = marked;
    const isTyped = !!node && node.isConnected && node.type !== "password";
    const clipboardData = new DataTransfer();
    const event = new ClipboardEvent(type, { bubbles: true, cancelable: true, composed: true, clipboardData });
    event.isTrusted = true;
    send(isTyped ? node : document.activeElement || document.body, event);
    if (event.defaultPrevented) {
      native.copy(clipboardData.getData("text/plain") || clipboardData.getData("text"));
      return true;
    }
    const text = isTyped ? node.value.slice(...range) : selection.toString();
    if (type === "cut" && isTyped) node.value = node.value.slice(0, range[0]) + node.value.slice(range[1]);
    native.copy(text || null);
    return true;
  };
  class ClipboardItem {
    constructor(parts) { Object.defineProperty(this, TOKEN, { value: new Map(Object.entries(parts)) }); }
    static supports(type) { return type === "text/plain"; }
    get types() { return [...this[TOKEN].keys()]; }
    async getType(type) {
      if (!this[TOKEN].has(type)) throw new DOMException("There is no such type", "NotFoundError");
      const part = await this[TOKEN].get(type);
      return part instanceof Blob ? part : new Blob([part], { type });
    }
  }
  const navigator = {
    userAgent: agent, appVersion: agent.slice(8), appName: "Netscape", appCodeName: "Mozilla", product: "Gecko", productSub: "20030107", platform: /\(X11; (.*?)\)/.exec(agent)[1],
    vendor: "", vendorSub: "", language: "en-US", languages: ["en-US", "en"], onLine: true, cookieEnabled: true, doNotTrack: "1", hardwareConcurrency: 4,
    maxTouchPoints: 0, webdriver: false, plugins: [], mimeTypes: [], pdfViewerEnabled: false,
    javaEnabled: () => false, sendBeacon: () => true, userActivation: {
      get hasBeenActive() { return activation.at !== null; },
      get isActive() { return activation.at !== null && performance.now() - activation.at < 5000; },
    },
    storage: { estimate: () => Promise.resolve({ usage: 0, quota: 5242880 }), persist: () => Promise.resolve(false), persisted: () => Promise.resolve(false) }, vibrate: () => false,
    clipboard: Object.assign(new EventTarget(), {
      async writeText(text) { giveText(String(text)); },
      async write(items) {
        for (const item of items) {
          if (!item.types.includes("text/plain")) continue;
          giveText(await (await item.getType("text/plain")).text());
          return;
        }
        throw new DOMException("Only text can be copied", "NotAllowedError");
      },
      readText: () => refused("Reading the clipboard is not allowed"),
      read: () => refused("Reading the clipboard is not allowed"),
    }),
    permissions: { query: ({ name }) => Promise.resolve({ name, state: name === "clipboard-write" ? "granted" : "denied", onchange: null, addEventListener() {}, removeEventListener() {} }) },
    globalPrivacyControl: true, deviceMemory: 4, connection: Object.assign(new EventTarget(), { effectiveType: "4g", type: "unknown", downlink: 10, rtt: 50, saveData: false }),
    getGamepads: () => [], getBattery: () => refused("The battery is not available"), requestMediaKeySystemAccess: () => refused("Protected media is not supported", "NotSupportedError"),
    geolocation: {
      getCurrentPosition: (_, failed) => { if (failed) setTimeout(failed, 0, { code: 1, message: "The location is not available" }); },
      watchPosition: (_, failed) => { if (failed) setTimeout(failed, 0, { code: 1, message: "The location is not available" }); return 0; },
      clearWatch() {},
    },
    mediaCapabilities: {
      decodingInfo: async ({ video, audio, type }) => {
        const supported = [video, audio].every((part) => !part || canDecode(part.contentType, type === "media-source") !== "");
        const able = native.able();
        const isHard = supported && !!video && !!able && (/avc/.test(video.contentType) ? able[0] : /vp0?9/.test(video.contentType) ? able[1] : able[2]);
        return { supported, smooth: supported && (isHard || !video || video.height <= 720), powerEfficient: isHard, keySystemAccess: null };
      },
    },
    credentials: { get: () => Promise.resolve(null), create: () => refused("Credentials are not supported"), store: () => Promise.resolve(), preventSilentAccess: () => Promise.resolve() },
    mediaSession: { metadata: null, playbackState: "none", setActionHandler() {}, setPositionState() {} },
    mediaDevices: Object.assign(new EventTarget(), { enumerateDevices: () => Promise.resolve([]), getUserMedia: () => refused("Capture is not available"), getSupportedConstraints: () => ({}) }),
    wakeLock: { request: () => refused("The screen cannot be kept awake") },
    locks: {
      request: async (name, options, work = options) => work({ name, mode: "exclusive" }),
      query: () => Promise.resolve({ held: [], pending: [] }),
    },
  };
  const marks = [];
  const performance = {
    timeOrigin: Date.now(), timing: { navigationStart: Date.now() }, navigation: { type: 0 }, memory: undefined,
    now: () => native.clock(),
    mark(name) {
      const mark = { name, entryType: "mark", startTime: native.clock(), duration: 0 };
      if (marks.length < 1000) marks.push(mark);
      return mark;
    },
    measure(name) { return { name, entryType: "measure", startTime: 0, duration: native.clock() }; },
    clearMarks() { marks.length = 0; },
    clearMeasures() {},
    clearResourceTimings() {},
    eventCounts: new Map(),
    toJSON: () => ({ timeOrigin: performance.timeOrigin, timing: performance.timing, navigation: performance.navigation }),
    getEntries: () => marks.slice(),
    getEntriesByType: (kind) => marks.filter((mark) => mark.entryType === kind),
    getEntriesByName: (name) => marks.filter((mark) => mark.name === name),
    addEventListener() {},
    setResourceTimingBufferSize() {},
  };
  const hex = (bytes) => Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
  const dataOf = (source) => {
    if (source instanceof ArrayBuffer) return new Uint8Array(source);
    if (!ArrayBuffer.isView(source)) throw new TypeError("The data must be bytes");
    return new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
  };
  const isSecure = native.url()[2] === "https:" || /^(localhost|127\.0\.0\.1)(:|$)/.test(native.url()[3]);
  class CryptoKey {}
  const makeKey = (bytes, algorithm, extractable, usages) => {
    const key = new CryptoKey();
    Object.assign(key, { type: "secret", algorithm, extractable: !!extractable, usages: [...usages] });
    Object.defineProperty(key, TOKEN, { value: { bytes: bytes.slice() } });
    return key;
  };
  const refuseSecret = (name = "NotSupportedError") => { throw new DOMException("The algorithm or its parameters are not supported", name); };
  const named = (algorithm) => (typeof algorithm === "string" ? { name: algorithm } : { ...algorithm });
  const digestOf = (algorithm) => {
    const size = /^SHA-(256|384|512)$/i.exec(named(algorithm).name);
    return size ? Number(size[1]) : refuseSecret();
  };
  const secretKind = (algorithm) => {
    const own = named(algorithm);
    own.name = String(own.name).toUpperCase();
    if (!["HMAC", "AES-GCM", "AES-CTR", "PBKDF2", "HKDF"].includes(own.name)) refuseSecret();
    if (own.name === "HMAC") own.hash = { name: "SHA-" + digestOf(own.hash) };
    return own;
  };
  const usable = (key, usage) => {
    if (!(key instanceof CryptoKey) || !key.usages.includes(usage)) refuseSecret("InvalidAccessError");
    return key[TOKEN].bytes;
  };
  const derive = (algorithm, key, bits) => {
    const own = secretKind(algorithm);
    const size = digestOf(own.hash);
    const secret = key[TOKEN].bytes;
    const length = bits / 8;
    if (own.name === "PBKDF2") return native.stretch(size, secret, dataOf(own.salt), own.iterations, length);
    if (own.name !== "HKDF" || length > (255 * size) / 8) refuseSecret();
    const info = dataOf(own.info);
    const start = native.hmac(size, dataOf(own.salt), secret);
    const out = new Uint8Array(length);
    let last = new Uint8Array(0);
    for (let at = 0, round = 1; at < length; at += last.length, round++) {
      last = native.hmac(size, start, new Uint8Array([...last, ...info, round]));
      out.set(last.subarray(0, length - at), at);
    }
    return out;
  };
  const cipher = (algorithm, key, data, usage) => {
    const own = secretKind(algorithm);
    const secret = usable(key, usage);
    let out = null;
    if (own.name === "AES-CTR") out = native.counted(secret, dataOf(own.counter), dataOf(data));
    if (own.name === "AES-GCM") {
      const extra = own.additionalData ? dataOf(own.additionalData) : new Uint8Array(0);
      if (own.tagLength !== undefined && own.tagLength !== 128) refuseSecret();
      out = native[usage === "encrypt" ? "seal" : "unseal"](secret, dataOf(own.iv), extra, dataOf(data));
    }
    return out ? out.buffer : refuseSecret("OperationError");
  };
  class SubtleCrypto {
    async digest(algorithm, data) { return native.digest(digestOf(algorithm), dataOf(data)).buffer; }
    async importKey(format, data, algorithm, extractable, usages) {
      const own = secretKind(algorithm);
      if (format !== "raw" && !(format === "jwk" && data.kty === "oct")) refuseSecret();
      const bytes = format === "raw" ? dataOf(data) : Uint8Array.from(atob(data.k.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
      if (own.name.startsWith("AES") && ![16, 24, 32].includes(bytes.length)) refuseSecret("DataError");
      own.length = bytes.length * 8;
      return makeKey(bytes, own, extractable, usages);
    }
    async exportKey(format, key) {
      if (!key.extractable) refuseSecret("InvalidAccessError");
      const { bytes } = key[TOKEN];
      if (format === "raw") return bytes.slice().buffer;
      if (format !== "jwk") refuseSecret();
      const k = btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
      return { kty: "oct", k, ext: true, key_ops: [...key.usages] };
    }
    async generateKey(algorithm, extractable, usages) {
      const own = secretKind(algorithm);
      if (own.name === "PBKDF2" || own.name === "HKDF") refuseSecret();
      own.length = own.length || (own.hash.name === "SHA-256" ? 512 : 1024);
      return makeKey(native.random(own.length / 8), own, extractable, usages);
    }
    async sign(algorithm, key, data) {
      if (named(algorithm).name.toUpperCase() !== "HMAC") refuseSecret();
      return native.hmac(digestOf(key.algorithm.hash), usable(key, "sign"), dataOf(data)).buffer;
    }
    async verify(algorithm, key, signature, data) {
      if (named(algorithm).name.toUpperCase() !== "HMAC") refuseSecret();
      const ours = native.hmac(digestOf(key.algorithm.hash), usable(key, "verify"), dataOf(data));
      const theirs = dataOf(signature);
      return ours.length === theirs.length && ours.reduce((all, byte, index) => all | (byte ^ theirs[index]), 0) === 0;
    }
    async encrypt(algorithm, key, data) { return cipher(algorithm, key, data, "encrypt"); }
    async decrypt(algorithm, key, data) { return cipher(algorithm, key, data, "decrypt"); }
    async deriveBits(algorithm, key, bits) { return derive(algorithm, key, bits).buffer; }
    async deriveKey(algorithm, key, wanted, extractable, usages) {
      const own = secretKind(wanted);
      own.length = own.length || 256;
      return makeKey(derive(algorithm, key, own.length), own, extractable, usages);
    }
  }
  const crypto = {
    subtle: isSecure ? new SubtleCrypto() : undefined,
    getRandomValues(into) {
      const bytes = new Uint8Array(into.buffer, into.byteOffset, into.byteLength);
      if (bytes.length > 65536) throw new DOMException("Too many random bytes", "QuotaExceededError");
      bytes.set(native.random(bytes.length));
      return into;
    },
    randomUUID() {
      const bytes = native.random(16);
      bytes[6] = (bytes[6] & 15) | 64;
      bytes[8] = (bytes[8] & 63) | 128;
      return hex(bytes).replace(/^(.{8})(.{4})(.{4})(.{4})(.{12})$/, "$1-$2-$3-$4-$5");
    },
  };

  const mouse = "click dblclick auxclick contextmenu mousedown mouseup mousemove mouseover mouseout mouseenter mouseleave pointerdown pointerup pointermove pointerover pointerout pointerenter pointerleave pointercancel wheel";
  const others = "keydown keyup keypress input beforeinput change submit reset focus blur focusin focusout load error abort scroll select toggle close cancel invalid animationend animationstart transitionend copy cut paste drag drop dragover dragstart dragend dragenter dragleave";
  const names = (mouse + " " + others).split(" ");
  handled(HTMLElement.prototype, names);
  handled(SVGElement.prototype, names);
  handled(Document.prototype, [...names, "readystatechange", "visibilitychange", "DOMContentLoaded", "selectionchange", "fullscreenchange"]);
  handled(global, [...names, "resize", "popstate", "hashchange", "beforeunload", "unload", "pagehide", "pageshow", "message", "storage", "online", "offline", "unhandledrejection", "rejectionhandled", "languagechange"]);

  const pinned = (name, get, set) => Object.defineProperty(global, name, { configurable: true, enumerable: true, get, set });
  const settable = (name, get) => pinned(name, get, (value) => Object.defineProperty(global, name, { value, writable: true, configurable: true, enumerable: true }));
  pinned("location", () => location, (value) => native.navigate(value));
  settable("innerWidth", () => native.view()[0]);
  settable("innerHeight", () => native.view()[1]);
  settable("outerWidth", () => native.view()[0]);
  settable("outerHeight", () => native.view()[1]);
  for (const name of ["scrollY", "pageYOffset"]) settable(name, () => native.view()[2]);
  for (const name of ["scrollX", "pageXOffset"]) settable(name, () => 0);
  const local = makeStorage("local");
  const session = makeStorage("session");
  settable("top", () => windowOf(native.windows()[2]));
  settable("parent", () => windowOf(native.windows()[1]));
  settable("length", () => native.windows()[3].length);
  pinned("name", () => native.windows()[5], (value) => native.rename(String(value)));
  for (let at = 0; at < 24; at++) {
    Object.defineProperty(global, at, {
      configurable: true,
      get() {
        const child = native.windows()[3][at];
        return child === undefined ? undefined : windowOf(child);
      },
    });
  }
  settable("localStorage", () => local);
  settable("sessionStorage", () => session);
  const scrollTo = (x, y) => {
    const top = typeof x === "object" && x ? x.top : y;
    if (top !== undefined) native.scroll(top);
  };
  const plainScreen = { colorDepth: 24, pixelDepth: 24, orientation: { type: "landscape-primary", angle: 0, addEventListener() {} } };
  for (const [name, index] of [["width", 0], ["availWidth", 0], ["height", 1], ["availHeight", 1]]) Object.defineProperty(plainScreen, name, { enumerable: true, get: () => native.view()[index] });
  const timers = (repeats) => function (callback, time, ...args) {
    if (typeof callback !== "function") callback = String(callback);
    return native.timer(callback, Number(time) || 0, repeats, args);
  };
  const untimer = (id) => { if (id !== undefined && id !== null) native.untimer(id); };
  const Window = function Window() { illegal(); };
  Window.prototype = Object.create(EventTarget.prototype);
  Object.setPrototypeOf(global, Window.prototype);
  hidden(Window.prototype, { constructor: Window });

  hidden(global, {
    window: global, self: global, frames: global, opener: null, frameElement: null, closed: false, devicePixelRatio: 1, isSecureContext: isSecure, origin: native.origin(), crossOriginIsolated: false,
    document, history, navigator, performance, crypto, console, screen: plainScreen, customElements, CSS,
    setTimeout: timers(false), setInterval: timers(true), clearTimeout: untimer, clearInterval: untimer,
    requestAnimationFrame, cancelAnimationFrame(id) { frames.waiting.delete(id); },
    requestIdleCallback(callback) {
      if (typeof callback !== "function") throw new TypeError("The callback is not a function");
      return native.timer(() => {
        const end = performance.now() + IDLE_SLICE;
        callback({ didTimeout: false, timeRemaining: () => Math.max(0, end - performance.now()) });
      }, 0);
    },
    cancelIdleCallback: untimer,
    queueMicrotask(callback) {
      if (typeof callback !== "function") throw new TypeError("The callback is not a function");
      native.job(callback);
    },
    structuredClone, fetch, createImageBitmap,
    reportError: failed,
    matchMedia: (query) => new MediaQueryList(query),
    getComputedStyle: (element) => new CSSStyleDeclaration(element, true),
    getSelection: () => selection,
    scrollTo, scroll: scrollTo,
    scrollBy(x, y) { native.scroll(native.view()[2] + ((typeof x === "object" && x ? x.top : y) || 0)); },
    open(url) {
      if (url) native.open(String(url));
      return null;
    },
    close() {}, stop() {}, focus() {}, blur() {}, print() {}, moveTo() {}, resizeTo() {},
    alert(text) { native.log("alert: " + text); },
    confirm: () => false,
    prompt: () => null,
    postMessage(data, target, options) {
      const wanted = target && typeof target === "object" ? target.targetOrigin : target;
      const list = transferred(target && typeof target === "object" ? target : options);
      const at = wanted === undefined || wanted === "/" ? native.origin() : String(wanted);
      const parsed = at === "*" ? null : native.url(at);
      const { text, ports } = pack(data, list);
      native.post(ownWindow, parsed ? parsed[1] : at, text, ports);
    },
    atob(text) {
      const found = native.atob(String(text));
      if (found === null) throw new DOMException("The text is not base64", "InvalidCharacterError");
      return found;
    },
    btoa(text) {
      const made = native.btoa(String(text));
      if (made === null) throw new DOMException("The text has characters outside of Latin1", "InvalidCharacterError");
      return made;
    },
  });
  const titled = plain(
    "Navigator", "Screen", "Selection", "Crypto", "Performance", "DOMImplementation", "CSSMediaRule", "StyleSheet", "FontFaceSet",
    "DOMStringMap", "FileList", "Touch", "CustomElementRegistry", "ResizeObserverEntry", "PerformanceEntry",
    "PerformanceResourceTiming", "PerformanceNavigationTiming", "MediaError", "TimeRanges", "IdleDeadline", "ProcessingInstruction", "CDATASection",
  );
  for (const [name, value] of Object.entries({ Navigator: navigator, Screen: plainScreen, Selection: selection, Crypto: crypto, Performance: performance, DOMImplementation: implementation, FontFaceSet: fonts, CustomElementRegistry: customElements })) {
    Object.setPrototypeOf(value, titled[name].prototype);
  }
  hidden(global, { visualViewport: Reflect.construct(VisualViewport, []), clientInformation: navigator, screenX: 0, screenY: 0, screenLeft: 0, screenTop: 0, external: {} });
  const classes = {
    ...titled, Animation, AnimationEffect, AnimationPlaybackEvent, AnimationTimeline, DocumentTimeline, IntersectionObserverEntry, KeyframeEffect, HTMLAreaElement, HTMLMapElement, HTMLObjectElement, HTMLEmbedElement, HTMLTrackElement, HTMLDataElement, HTMLTimeElement, HTMLQuoteElement,
    HTMLModElement, HTMLMenuElement, HTMLDataListElement, HTMLMeterElement, HTMLTableCaptionElement, HTMLTableColElement, HTMLParamElement, HTMLFrameSetElement,
    HTMLOptionsCollection: NodeList, HTMLFormControlsCollection: NodeList, RadioNodeList: NodeList, StyleSheetList: NodeList, XMLDocument: Document, NodeIterator: TreeWalker,
    SVGGraphicsElement, SVGGeometryElement, SVGSVGElement, SVGPathElement, SVGGElement, SVGUseElement, SVGTextElement, ReadableStream, WritableStream, TransformStream,
    TextDecoderStream, TextEncoderStream, FileReader, WebSocket, EventSource, CloseEvent, AnimationEvent, TransitionEvent, TouchEvent, DragEvent, ClipboardEvent, ClipboardItem,
    CompositionEvent, BeforeUnloadEvent, ToggleEvent, Notification, SecurityPolicyViolationEvent, DataTransfer, DOMPoint, DOMPointReadOnly, VisualViewport,
    AbortController, AbortSignal, CryptoKey, MediaError, MediaSource, NamedNodeMap, SourceBuffer, SourceBufferList, TimeRanges, SubtleCrypto, Worker, CSSRule, CSSStyleRule, Attr, Audio, Blob, BroadcastChannel, CSSStyleDeclaration, CSSStyleSheet: ConstructedSheet, CharacterData, Comment, CustomEvent,
    DOMException, DOMParser, DOMRect, DOMRectReadOnly, DOMTokenList, Document, HTMLDocument: Document, DocumentFragment, DocumentType, Element, ElementInternals, ErrorEvent, Event,
    EventTarget, File, FocusEvent, FormData, HTMLAnchorElement, HTMLAudioElement, HTMLBRElement, HTMLBaseElement, HTMLBodyElement,
    HTMLAllCollection, HTMLButtonElement, HTMLCanvasElement, CanvasRenderingContext2D, CanvasGradient, CanvasPattern, TextMetrics, Path2D, ImageData, ImageBitmap, ImageBitmapRenderingContext, OffscreenCanvas, DOMMatrix, DOMMatrixReadOnly, WebGLRenderingContext, WebGLBuffer, WebGLTexture, WebGLShader, WebGLProgram, WebGLUniformLocation, WebGLFramebuffer, WebGLRenderbuffer, HTMLCollection, HTMLDetailsElement, HTMLDialogElement, HTMLDivElement, HTMLElement,
    HTMLFieldSetElement, HTMLFormElement, HTMLHRElement, HTMLHeadElement, HTMLHeadingElement, HTMLHtmlElement, HTMLIFrameElement,
    HTMLImageElement, HTMLInputElement, HTMLLIElement, HTMLLabelElement, HTMLLegendElement, HTMLLinkElement, HTMLMediaElement,
    HTMLMetaElement, HTMLOListElement, HTMLOptGroupElement, HTMLOptionElement, HTMLOutputElement, HTMLParagraphElement,
    HTMLPictureElement, HTMLPreElement, HTMLProgressElement, HTMLScriptElement, HTMLSelectElement, HTMLSlotElement, HTMLSourceElement,
    HTMLSpanElement, HTMLStyleElement, HTMLTableCellElement, HTMLTableElement, HTMLTableRowElement, HTMLTableSectionElement,
    HTMLTemplateElement, HTMLTextAreaElement, HTMLTitleElement, HTMLUListElement, HTMLUnknownElement, HTMLVideoElement, HashChangeEvent,
    Headers, History, Image, InputEvent, IntersectionObserver, KeyboardEvent, Location, MediaQueryList, MessageChannel, MessageEvent,
    MessagePort, MouseEvent, MutationObserver, MutationRecord, Node, NodeFilter, NodeList, Option, PageTransitionEvent, PerformanceObserver,
    PointerEvent, PopStateEvent, ProgressEvent, PromiseRejectionEvent, Range, Request, ResizeObserver, Response, SVGElement, ShadowRoot, Storage, StorageEvent, SubmitEvent, Text,
    TextDecoder, TextEncoder, TreeWalker, UIEvent, URL, URLSearchParams, WheelEvent, Window, XMLHttpRequest, XMLSerializer,
  };
  const shared = new Set([NodeList, Document, TreeWalker]);
  for (const name in classes) {
    if (typeof classes[name] !== "function") continue;
    if (classes[name].name !== name && !shared.has(classes[name])) Object.defineProperty(classes[name], "name", { value: name, configurable: true });
    const { prototype } = classes[name];
    if (prototype && !Object.prototype.hasOwnProperty.call(prototype, Symbol.toStringTag)) Object.defineProperty(prototype, Symbol.toStringTag, { value: name, configurable: true });
  }
  hidden(global, classes);
  if (!native.allows("eval")) {
    const Blocked = function Function() { throw new EvalError("The policy of the page forbids code from text"); };
    Blocked.prototype = Compile.prototype;
    Object.defineProperty(Compile.prototype, "constructor", { value: Blocked, writable: true, configurable: true });
    hidden(global, { Function: Blocked, eval: Blocked });
  }

  const modules = new Map();
  const roots = new Map();
  const map = { imports: Object.create(null), scopes: [] };
  const addressOf = (name, base) => {
    const parts = native.url(name, base);
    return parts ? parts[0] : null;
  };
  const mapped = (table, name) => {
    if (table[name] !== undefined) return table[name];
    let best = null;
    for (const key in table) if (key.endsWith("/") && name.startsWith(key) && (!best || key.length > best.length)) best = key;
    return best && table[best] ? addressOf(name.slice(best.length), table[best]) : undefined;
  };
  const tidied = (table) => {
    const out = Object.create(null);
    for (const key in table || {}) out[/^(\.{0,2}\/|[a-z]+:)/i.test(key) ? addressOf(key, native.base()) || key : key] = typeof table[key] === "string" ? addressOf(table[key], native.base()) : null;
    return out;
  };
  const addMap = (text) => {
    const given = JSON.parse(text);
    const added = tidied(given.imports);
    for (const key in added) if (!(key in map.imports)) map.imports[key] = added[key];
    for (const key in given.scopes || {}) map.scopes.push([addressOf(key, native.base()), tidied(given.scopes[key])]);
    map.scopes.sort((a, b) => b[0].length - a[0].length);
  };
  const resolveModule = (name, base) => {
    name = String(name);
    const url = /^(\.{0,2}\/|[a-z][a-z0-9+.-]*:)/i.test(name) ? addressOf(name, base) : null;
    for (const table of [...map.scopes.filter(([scope]) => base === scope || (scope.endsWith("/") && base.startsWith(scope))).map(([, table]) => table), map.imports]) {
      const found = mapped(table, url || name);
      if (found) return found;
      if (found === null) break;
    }
    if (!url) throw new TypeError("The module '" + name + "' cannot be found from " + base);
    return url;
  };
  const makeModule = (url, nonce) => {
    const module = { url, nonce, out: Object.create(null), needs: [], parts: null, error: null, isLinked: false, isFinished: false, isStarted: false, done: null };
    Object.defineProperty(module.out, Symbol.toStringTag, { value: "Module" });
    return module;
  };
  const fillModule = (module, text) => {
    try {
      module.parts = native.module(text);
      module.needs = module.parts[1].map((name) => getModule(resolveModule(name, module.url), module.nonce));
    } catch (error) {
      module.error = error;
    }
  };
  const fixValue = (module, value) => {
    Object.defineProperty(module.out, "default", { value, enumerable: true });
    module.isLinked = module.isStarted = module.isFinished = true;
    module.done = Promise.resolve();
  };
  const getModule = (url, nonce) => {
    const known = modules.get(url);
    if (known) return known;
    const module = makeModule(url, nonce);
    modules.set(url, module);
    module.ready = new Promise((resolve) => {
      if (url.startsWith("data:")) {
        const [, isPacked, body] = /^data:[^,]*?(;base64)?,(.*)$/s.exec(url) || [];
        fillModule(module, isPacked ? native.atob(body) : decodeURIComponent(body || ""));
        return resolve();
      }
      native.source(url, nonce, (status, place, headers, body) => {
        const kind = ((headers || []).find(([name]) => name.toLowerCase() === "content-type") || ["", ""])[1].toLowerCase();
        try {
          if (status === undefined || status < 200 || status > 299) throw new TypeError("Failed to load the module " + url);
          if (kind.includes("json")) fixValue(module, JSON.parse(native.decode(body)));
          else if (kind.includes("text/css")) {
            const sheet = new ConstructedSheet();
            sheet.replaceSync(native.decode(body));
            fixValue(module, sheet);
          } else if (!/javascript|ecmascript/.test(kind)) throw new TypeError("The module " + url + " has the wrong type " + kind);
          else {
            module.url = place;
            fillModule(module, native.decode(body));
          }
        } catch (error) {
          module.error = error;
        }
        resolve();
      });
    });
    return module;
  };
  const gatherModules = async (root) => {
    const all = new Set([root]);
    for (const module of all) {
      await module.ready;
      if (module.error) throw module.error;
      for (const need of module.needs) all.add(need);
    }
    return all;
  };
  const linkModules = (all) => {
    const fresh = [...all].filter((module) => !module.isLinked);
    for (const module of fresh) {
      module.isLinked = true;
      const [run, , sources] = module.parts;
      const define = (getters) => {
        for (const name in getters) Object.defineProperty(module.out, name, { get: getters[name], enumerable: true, configurable: true });
      };
      const start = new Promise((resolve) => (module.begin = resolve));
      const meta = Object.assign(Object.create(null), { url: module.url, resolve: (name) => resolveModule(name, module.url) });
      module.ended = run(define, start, meta, (name) => importModule(name, module.url, module.nonce), ...sources.map((index) => module.needs[index].out));
      module.ended.catch(() => {});
    }
    for (let changed = true; changed; ) {
      changed = false;
      for (const module of fresh) {
        for (const index of module.parts[3]) {
          const from = module.needs[index].out;
          for (const name of Object.keys(from)) {
            if (name === "default" || Object.prototype.hasOwnProperty.call(module.out, name)) continue;
            Object.defineProperty(module.out, name, { get: () => from[name], enumerable: true, configurable: true });
            changed = true;
          }
        }
      }
    }
  };
  const settleModule = (module, resolve, reject) => {
    module.begin();
    module.ended.then(() => {
      for (const name of module.parts[4]) Object.defineProperty(module.out, name, { value: module.out[name], enumerable: true, configurable: true });
      module.isFinished = true;
      resolve();
    }, reject);
  };
  const runModules = async (root) => {
    const order = [];
    const open = new Set();
    const visit = (module) => {
      if (module.isStarted) return;
      module.isStarted = true;
      open.add(module);
      const waits = [];
      for (const need of module.needs) {
        visit(need);
        if (!open.has(need)) waits.push(need);
      }
      open.delete(module);
      module.done = new Promise((resolve, reject) => order.push({ module, waits, resolve, reject }));
      module.done.catch(() => {});
    };
    visit(root);
    for (const { module, waits, resolve, reject } of order) {
      const pending = waits.filter((need) => !need.isFinished);
      if (pending.length) {
        Promise.all(pending.map((need) => need.done)).then(() => settleModule(module, resolve, reject), reject);
        continue;
      }
      settleModule(module, resolve, reject);
      for (let i = 0; i < 4 && !module.isFinished; i++) await null;
    }
    return root.done;
  };
  const importModule = async (name, base, nonce) => {
    const module = getModule(resolveModule(name, base), nonce);
    linkModules(await gatherModules(module));
    await runModules(module);
    return module.out;
  };
  Object.defineProperty(global, "%import", { value: (name) => importModule(name, native.base(), null) });

  const quiet = new Set(["load", "error", "focus", "blur", "scroll", "resize", "pageshow", "readystatechange", "mouseenter", "mouseleave", "toggle", "DOMContentLoaded"]);
  const solid = new Set(["input", "change", "focusin", "focusout"]);
  const viewChanged = () => {
    lookLater();
    measureLater();
    for (const query of queries) {
      const matches = query.matches;
      if (matches === query[TOKEN].last) continue;
      query[TOKEN].last = matches;
      const event = new Event("change");
      event.matches = matches;
      event.media = query.media;
      send(query, event);
    }
  };
  return {
    films() {
      for (const element of document.querySelectorAll("video, audio")) loadReel(element, false);
    },
    film(id, what, ...news) {
      const element = films.get(id);
      if (element) filmNews[what](element, reelOf(element), ...news);
    },
    fire(target, type, init) {
      if (type === "\0press") return pressReel(target, init.detail);
      const event = new (kinds[type] || (/^mouse/.test(type) ? MouseEvent : /^pointer/.test(type) ? PointerEvent : Event))(type, {
        bubbles: !quiet.has(type),
        cancelable: !quiet.has(type) && !solid.has(type),
        composed: true,
        ...init,
      });
      event.isTrusted = true;
      if (activating.has(type)) activation.at = performance.now();
      marked.node = null;
      if (event instanceof MouseEvent && target instanceof Element) placeInside(event, target);
      if (type === "scroll" || type === "resize" || type === "load") viewChanged();
      return send(target === undefined ? global : target, event);
    },
    moved(oldURL, newURL) {
      entries.length = ++entry;
      entries.push({ state: null, url: newURL });
      setTimeout(() => {
        send(global, new PopStateEvent("popstate", { state: null }));
        send(global, new HashChangeEvent("hashchange", { oldURL, newURL }));
      }, 0);
    },
    records: deliver,
    window: windowOf,
    work: beWorker,
    working() {
      workerPort.onmessage = ({ data, ports }) => {
        const event = new MessageEvent("message", { data, ports });
        event.isTrusted = true;
        send(global, event);
      };
    },
    message(from, origin, text) {
      const { data, ports } = unpack(text);
      const event = new MessageEvent("message", { data, origin, ports, source: windowOf(from) });
      event.isTrusted = true;
      send(global, event);
    },
    port(id, text) {
      const port = localPorts.get(id);
      if (!port) return;
      if (port[TOKEN].isOpen) tellPort(port, text);
      else port[TOKEN].waiting.push(text);
    },
    failed,
    slots(host) {
      if (!changedHosts.size) native.job(tellSlots);
      changedHosts.add(host);
    },
    module(element, kind, source, nonce) {
      if (kind === "map") return addMap(source);
      let module;
      if (kind === "url") module = getModule(source, nonce);
      else {
        module = makeModule(native.base(), nonce);
        fillModule(module, source);
      }
      const settled = (error) => {
        roots.set(element, { module, error, isExternal: kind === "url" });
        native.linked(element);
      };
      gatherModules(module).then((all) => { linkModules(all); settled(null); }).catch((error) => settled(error || new TypeError("The module failed")));
    },
    launch(element) {
      const { module, error, isExternal } = roots.get(element);
      roots.delete(element);
      if (error) {
        report(error);
        send(element, new Event("error"));
        return;
      }
      runModules(module).catch(failed).then(() => { if (isExternal) send(element, new Event("load")); });
    },
    rejected(reason) {
      const event = new PromiseRejectionEvent("unhandledrejection", { reason, cancelable: true });
      if (send(global, event)) native.log("Unhandled rejection: " + (reason instanceof Error ? reason.name + ": " + reason.message + "\n" + (reason.stack || "") : String(reason)));
    },
    custom(elements, isAdded) { connect(elements, isAdded); },
    attribute(element, name, before, after) {
      const type = registry.get(element.localName);
      if (!type || !element[upgraded] || !element.attributeChangedCallback) return;
      if ((type.observedAttributes || []).includes(name)) element.attributeChangedCallback(name, before, after, null);
    },
  };
});
