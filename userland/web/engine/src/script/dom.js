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
  const PageTransitionEvent = class PageTransitionEvent extends eventType(Event, { persisted: false }) {};
  const ProgressEvent = class ProgressEvent extends eventType(Event, { lengthComputable: false, loaded: 0, total: 0 }) {};
  const ErrorEvent = class ErrorEvent extends eventType(Event, { message: "", filename: "", lineno: 0, colno: 0, error: null }) {};
  const SubmitEvent = class SubmitEvent extends eventType(Event, { submitter: null }) {};
  const StorageEvent = class StorageEvent extends eventType(Event, { key: null, oldValue: null, newValue: null, url: "" }) {};
  const PromiseRejectionEvent = class PromiseRejectionEvent extends eventType(Event, { promise: null, reason: undefined }) {};
  const kinds = {
    click: MouseEvent, dblclick: MouseEvent, auxclick: MouseEvent, contextmenu: MouseEvent, keydown: KeyboardEvent,
    keyup: KeyboardEvent, keypress: KeyboardEvent, focus: FocusEvent, blur: FocusEvent, focusin: FocusEvent, focusout: FocusEvent,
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
      if (!callback) return;
      const self = this === undefined || this === null ? global : this;
      const settings = typeof options === "object" && options ? options : { capture: !!options };
      if (settings.signal && settings.signal.aborted) return;
      type = String(type);
      if (!self[LISTENERS]) Object.defineProperty(self, LISTENERS, { value: Object.create(null) });
      const list = self[LISTENERS][type] || (self[LISTENERS][type] = []);
      const capture = !!settings.capture;
      if (list.some((item) => item.callback === callback && item.capture === capture)) return;
      list.push({ callback, capture, once: !!settings.once, passive: !!settings.passive, removed: false });
      native.listen(type);
      if (settings.signal) settings.signal.addEventListener("abort", () => self.removeEventListener(type, callback, capture));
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
    before(...values) { if (this.parentNode) this.parentNode.insertBefore(gather(values), this); },
    after(...values) { if (this.parentNode) this.parentNode.insertBefore(gather(values), this.nextSibling); },
    replaceWith(...values) { if (this.parentNode) this.parentNode.replaceChild(gather(values), this); },
  };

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
  }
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
    get styleSheets() { return this.querySelectorAll("style").map((node) => node.sheet); },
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
    elementFromPoint() { return null; }
    elementsFromPoint() { return []; }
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
  const boxes = { margin: 1, padding: 1 };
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
          const sides = ["top", "right", "bottom", "left"].map((side) => native.computed(own.element, name + "-" + side));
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
    }
    get value() { return this.ownerElement.getAttribute(this.name) || ""; }
    set value(value) { this.ownerElement.setAttribute(this.name, value); }
    get nodeValue() { return this.value; }
  }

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
    get attributes() {
      const list = this.getAttributeNames().map((name) => new Attr(this, name));
      for (const item of list) if (!(item.name in list)) list[item.name] = item;
      list.getNamedItem = (name) => list.find((item) => item.name === name) || null;
      list.item = (index) => list[index] || null;
      return list;
    }
    getAttributeNode(name) { return this.hasAttribute(name) ? new Attr(this, String(name).toLowerCase()) : null; }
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
      return new DOMRect(found[0], found[1] - native.view()[2], found[2], found[3]);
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
    get scrollHeight() { return this === document.documentElement || this === document.body ? native.extent()[1] : this.clientHeight; }
    get scrollTop() { return this === document.documentElement ? native.view()[2] : 0; }
    set scrollTop(value) { if (this === document.documentElement || this === document.body) native.scroll(value); }
    get scrollLeft() { return 0; }
    set scrollLeft(value) {}
    scrollIntoView(options) {
      const found = native.bounds(this);
      if (!found) return;
      const [, height, top] = native.view();
      const block = typeof options === "object" && options ? options.block : options === false ? "end" : "start";
      const above = found[1] < top, below = found[1] + found[3] > top + height;
      if (block === "nearest" && !above && !below) return;
      if (block === "center") native.scroll(found[1] - (height - found[3]) / 2);
      else if (block === "end" || (block === "nearest" && below)) native.scroll(found[1] + found[3] - height);
      else native.scroll(found[1]);
    }
    scrollTo() {}
    scrollBy() {}
    scroll() {}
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
    setPointerCapture() {}
    releasePointerCapture() {}
    hasPointerCapture() { return false; }
    focus() { native.focus(this); }
    blur() { if (document.activeElement === this) native.focus(null); }
    click() {
      if (this.disabled) return;
      const isChoice = this instanceof HTMLInputElement && (this.type === "checkbox" || this.type === "radio");
      const before = isChoice && this.checked;
      if (isChoice) this.checked = this.type === "radio" || !before;
      if (send(this, new MouseEvent("click", { bubbles: true, cancelable: true, composed: true }))) native.activate(this);
      else if (isChoice) this.checked = before;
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
    showPopover() {}
    hidePopover() {}
    togglePopover() {}
  }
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
  reflect(HTMLElement, "title lang dir accessKey role ariaLabel:aria-label ariaExpanded:aria-expanded ariaHidden:aria-hidden ariaPressed:aria-pressed ariaSelected:aria-selected ariaChecked:aria-checked ariaDisabled:aria-disabled ariaCurrent:aria-current ariaLive:aria-live ariaModal:aria-modal ariaHasPopup:aria-haspopup ariaValueNow:aria-valuenow ariaDescription:aria-description inputMode enterKeyHint autocapitalize popover nonce contentEditable", asText);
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
    show() { this.open = true; },
    showModal() { this.open = true; },
    close(value) {
      if (!this.open) return;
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
  HTMLScriptElement.supports = (kind) => ["classic", "module", "importmap"].includes(kind);
  const HTMLLinkElement = html("link");
  reflect(HTMLLinkElement, "rel type media as hreflang integrity crossOrigin sizes fetchPriority", asText);
  reflect(HTMLLinkElement, "disabled", asFlag);
  reflect(HTMLLinkElement, "href", asUrl);
  mix(HTMLLinkElement, {
    get relList() { return cached(this, "rel", () => new DOMTokenList(this, "rel")); },
    get sheet() { return null; },
  });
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
      this.cssRules.splice(index, 0, { cssText: String(rule) });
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
      else if (owner.childNodes[index]) owner.childNodes[index].remove();
    }
    replaceSync(text) {
      this.cssRules = [{ cssText: String(text) }];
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
      const list = document.querySelectorAll("input, select, textarea, button").filter((item) => item.form === this);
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
    checkValidity() { return true; },
    reportValidity() { return true; },
  });
  const control = {
    get form() { return native.formOf(this); },
    get labels() { return this.id ? document.querySelectorAll('label[for="' + CSS.escape(this.id) + '"]') : []; },
    get validity() { return { valid: true }; },
    get validationMessage() { return ""; },
    get willValidate() { return true; },
    checkValidity() { return true; },
    reportValidity() { return true; },
    setCustomValidity() {},
  };
  const typed = {
    get value() { return native.value(this); },
    set value(value) { native.value(this, value === null || value === undefined ? "" : value); },
    select() { this.focus(); },
    get selectionStart() { return this.value.length; },
    set selectionStart(value) {},
    get selectionEnd() { return this.value.length; },
    set selectionEnd(value) {},
    setSelectionRange() {},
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
    get files() { return this.type === "file" ? [] : null; },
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
    get contentWindow() { return null; },
    get contentDocument() { return null; },
  });
  const HTMLCanvasElement = html("canvas");
  reflect(HTMLCanvasElement, "width height", asNumber);
  mix(HTMLCanvasElement, {
    getContext() { return null; },
    toDataURL() { return "data:,"; },
  });
  const HTMLMediaElement = html("");
  reflect(HTMLMediaElement, "src poster", asUrl);
  reflect(HTMLMediaElement, "autoplay controls loop muted playsInline", asFlag);
  mix(HTMLMediaElement, {
    paused: true, duration: NaN, currentTime: 0, volume: 1, readyState: 0, networkState: 0, ended: false,
    canPlayType() { return ""; },
    load() {},
    pause() {},
    play() { return Promise.reject(new DOMException("Media is not supported", "NotSupportedError")); },
  });
  const HTMLVideoElement = html("video", HTMLMediaElement);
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
  class SVGGraphicsElement extends SVGElement {
    getCTM() { return null; }
    getScreenCTM() { return null; }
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
    createSVGPoint() { return { x: 0, y: 0, matrixTransform() { return this; } }; }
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
    get cookie() { return native.stored("cookie", "keys", "").map((key) => key + "=" + native.stored("cookie", "get", key)).join("; "); }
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
      if (isGone) native.stored("cookie", "remove", name);
      else native.stored("cookie", "set", name, pair.slice(at + 1).trim());
    }
    get referrer() { return ""; }
    get lastModified() { return "01/01/1970 00:00:00"; }
    get hidden() { return false; }
    get visibilityState() { return "visible"; }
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
      if (!/^[a-z][^\s\/>\0]*$/.test(tag)) throw new DOMException("The tag name is not valid", "InvalidCharacterError");
      const type = tag.includes("-") && registry.get(tag);
      return type ? new type() : native.create("element", tag);
    }
    createElementNS(space, tag) {
      return space === "http://www.w3.org/2000/svg" ? native.create("svg", tag) : this.createElement(tag);
    }
    createTextNode(text) { return native.create("text", text); }
    createComment(text) { return native.create("comment", text); }
    createDocumentFragment() { return native.create("fragment", ""); }
    createAttribute(name) { return { name, value: "" }; }
    createEvent(kind) {
      const type = { customevent: CustomEvent, mouseevent: MouseEvent, mouseevents: MouseEvent, keyboardevent: KeyboardEvent, uievent: UIEvent }[String(kind).toLowerCase()];
      return new (type || Event)("");
    }
    createRange() { return new Range(); }
    createTreeWalker(root, show = -1, filter = null) { return new TreeWalker(root, show, filter); }
    createNodeIterator(root, show = -1, filter = null) { return new TreeWalker(root, show, filter, true); }
    importNode(node, deep) { return node.cloneNode(deep); }
    adoptNode(node) {
      node.remove();
      return node;
    }
    hasFocus() { return true; }
    execCommand() { return false; }
    queryCommandSupported() { return false; }
    getSelection() { return selection; }
    elementFromPoint() { return null; }
    elementsFromPoint() { return []; }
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
        old.replaceWith(fresh);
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

  class Range {
    constructor() {
      this.startContainer = this.endContainer = this.commonAncestorContainer = document;
      this.startOffset = this.endOffset = 0;
    }
    get collapsed() { return this.startContainer === this.endContainer && this.startOffset === this.endOffset; }
    setStart(node, offset) { this.startContainer = this.commonAncestorContainer = node; this.startOffset = offset; }
    setEnd(node, offset) { this.endContainer = node; this.endOffset = offset; }
    selectNode(node) { this.selectNodeContents(node); }
    selectNodeContents(node) { this.setStart(node, 0); this.setEnd(node, node.childNodes.length); }
    setStartBefore(node) { this.setStart(node.parentNode, node.parentNode.childNodes.indexOf(node)); }
    setEndAfter(node) { this.setEnd(node.parentNode, node.parentNode.childNodes.indexOf(node) + 1); }
    collapse() { this.setEnd(this.startContainer, this.startOffset); }
    cloneRange() { return Object.assign(new Range(), this); }
    deleteContents() { if (this.startContainer.nodeType === 1) this.startContainer.textContent = ""; }
    detach() {}
    createContextualFragment(markup) { return native.parse(markup, "body"); }
    getBoundingClientRect() { return this.startContainer.nodeType === 1 ? this.startContainer.getBoundingClientRect() : new DOMRect(); }
    getClientRects() { return []; }
    toString() { return this.startContainer === this.endContainer ? this.startContainer.textContent : ""; }
  }
  const selection = {
    rangeCount: 0, isCollapsed: true, type: "None", anchorNode: null, focusNode: null, anchorOffset: 0, focusOffset: 0,
    addRange() {}, removeAllRanges() {}, removeRange() {}, empty() {}, collapse() {}, selectAllChildren() {},
    getRangeAt() { throw new DOMException("There is no selection", "IndexSizeError"); },
    toString() { return ""; },
  };
  class DOMParser {
    parseFromString(markup) {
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
        importNode: (node, deep) => node.cloneNode(deep),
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
    static createObjectURL() { return "blob:null"; }
    static revokeObjectURL() {}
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
      const all = [];
      for (const part of parts) {
        const bytes = bytesOf(part);
        for (let i = 0; i < bytes.length; i++) all.push(bytes[i]);
      }
      this.type = String(options.type || "").toLowerCase();
      Object.defineProperty(this, TOKEN, { value: new Uint8Array(all) });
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
  class FormData {
    constructor(form, button) {
      Object.defineProperty(this, TOKEN, { value: { list: form ? native.entries(form, button) : [] } });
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
  const AnimationEvent = class AnimationEvent extends eventType(Event, { animationName: "", elapsedTime: 0, pseudoElement: "" }) {};
  const TransitionEvent = class TransitionEvent extends eventType(Event, { propertyName: "", elapsedTime: 0, pseudoElement: "" }) {};
  const TouchEvent = class TouchEvent extends eventType(UIEvent, { ...modifiers, touches: [], targetTouches: [], changedTouches: [] }) {};
  const DragEvent = class DragEvent extends eventType(MouseEvent, { dataTransfer: null }) {};
  const ClipboardEvent = class ClipboardEvent extends eventType(Event, { clipboardData: null }) {};
  const CompositionEvent = class CompositionEvent extends eventType(UIEvent, { data: "" }) {};
  const BeforeUnloadEvent = class BeforeUnloadEvent extends Event {};
  const ToggleEvent = class ToggleEvent extends eventType(Event, { oldState: "", newState: "" }) {};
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
  const framesOf = (frames) => {
    if (!frames) return [];
    if (typeof frames[Symbol.iterator] === "function") return [...frames];
    const names = Object.keys(frames).filter((name) => name !== "easing" && name !== "offset" && name !== "composite");
    const count = Math.max(0, ...names.map((name) => [].concat(frames[name]).length));
    return Array.from({ length: count }, (_, at) => Object.fromEntries(names.map((name) => [name, [].concat(frames[name])[at]])));
  };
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
      this.pseudoElement = null;
      this.composite = "replace";
      const given = typeof options === "number" ? { duration: options } : options || {};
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
      this[STATE] = { play: "idle", start: null, held: null, rate: 1, timer: 0, kept: null };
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
    [SHOWN](keeps) {
      const { effect } = this;
      const state = this[STATE];
      if (state.kept && !keeps) {
        for (const [name, value] of state.kept) effect.target.style[name] = value;
        state.kept = null;
      }
      const frames = effect && effect[TOKEN];
      if (!keeps || !frames || !frames.length || !effect.target || state.kept) return;
      const last = frames[state.rate < 0 || effect[STATE].direction === "reverse" ? 0 : frames.length - 1];
      state.kept = [];
      for (const name of Object.keys(last)) {
        if (name === "easing" || name === "offset" || name === "composite") continue;
        state.kept.push([name, effect.target.style[name]]);
        effect.target.style[name] = last[name];
      }
    }
    play() {
      const state = this[STATE];
      if (state.play === "finished") this[RENEW]();
      if (state.play === "finished" || state.held === null) state.held = 0;
      native.untimer(state.timer);
      this[SHOWN](false);
      state.start = native.clock() - state.held / (state.rate || 1);
      state.play = "running";
      running.add(this);
      const end = this.effect ? this.effect.getComputedTiming().endTime : 0;
      if (end !== Infinity && state.rate) state.timer = native.timer(() => this.finish(), Math.max(0, (end - state.held) / Math.abs(state.rate)));
    }
    pause() {
      const state = this[STATE];
      state.held = this.currentTime || 0;
      native.untimer(state.timer);
      state.play = "paused";
    }
    reverse() {
      this[STATE].rate = -this[STATE].rate;
      this[STATE].held = 0;
      this.play();
    }
    updatePlaybackRate(rate) { this[STATE].rate = rate; }
    persist() { this.replaceState = "persisted"; }
    commitStyles() {
      this[SHOWN](true);
      this[STATE].kept = null;
    }
    finish() {
      const state = this[STATE];
      native.untimer(state.timer);
      const timing = this.effect ? this.effect.getComputedTiming() : { endTime: 0, fill: "none" };
      state.held = timing.endTime;
      state.play = "finished";
      running.delete(this);
      this[SHOWN](timing.fill === "forwards" || timing.fill === "both");
      state.resolve(this);
      send(this, new AnimationPlaybackEvent("finish", { currentTime: state.held, timelineTime: native.clock() }));
    }
    cancel() {
      const state = this[STATE];
      if (state.play === "idle") return;
      native.untimer(state.timer);
      this[SHOWN](false);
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
        start(controller) {
          own.isUsed = true;
          controller.enqueue(own.bytes.slice());
          controller.close();
        },
      }));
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
  class Response extends Body {
    constructor(body, init = {}) {
      super();
      const [packed, kind] = packBody(body);
      this.status = init.status === undefined ? 200 : init.status;
      this.statusText = init.statusText || "";
      this.ok = this.status >= 200 && this.status < 300;
      this.headers = new Headers(init.headers);
      if (kind && !this.headers.has("content-type")) this.headers.set("content-type", kind);
      this.url = "";
      this.type = "default";
      this.redirected = false;
      Object.defineProperty(this, TOKEN, { value: { bytes: packed === undefined ? new Uint8Array(0) : bytesOf(packed), isUsed: false } });
    }
    clone() {
      const copy = new Response(this[TOKEN].bytes, this);
      copy.url = this.url;
      return copy;
    }
    static error() { return Object.assign(new Response(null), { status: 0, ok: false, type: "error" }); }
    static json(data, init) { return new Response(JSON.stringify(data), { ...init, headers: { "content-type": "application/json" } }); }
  }
  class Request extends Body {
    constructor(input, init = {}) {
      super();
      const from = input instanceof Request ? input : null;
      const parts = from ? null : native.url(String(input), native.base());
      if (!from && !parts) throw new TypeError("Invalid URL: " + input);
      this.url = from ? from.url : parts[0];
      this.method = String(init.method || (from && from.method) || "GET").toUpperCase();
      this.headers = new Headers(init.headers || (from && from.headers));
      this.signal = init.signal || (from && from.signal) || null;
      this.mode = init.mode || "cors";
      this.credentials = init.credentials || "same-origin";
      this.cache = init.cache || "default";
      this.redirect = init.redirect || "follow";
      const [packed, kind] = packBody(init.body);
      if (packed !== undefined && (this.method === "GET" || this.method === "HEAD")) throw new TypeError("A GET request cannot have a body");
      if (kind && !this.headers.has("content-type")) this.headers.set("content-type", kind);
      const bytes = packed !== undefined ? bytesOf(packed) : from ? from[TOKEN].bytes : new Uint8Array(0);
      Object.defineProperty(this, TOKEN, { value: { bytes, isUsed: false } });
    }
    clone() { return new Request(this); }
  }
  const fetch = (input, init) =>
    new Promise((resolve, reject) => {
      const request = new Request(input, init);
      const { signal } = request;
      if (signal && signal.aborted) return reject(signal.reason);
      const done = (status, url, headers, body) => {
        if (status === undefined) return reject(new TypeError("Failed to fetch"));
        const isEmpty = status === 204 || status === 304 || request.method === "HEAD";
        const response = new Response(isEmpty ? null : new Uint8Array(body), { status, headers });
        response.url = url;
        response.type = "basic";
        response.redirected = url !== request.url;
        resolve(response);
      };
      const id = native.send(request.method, request.url, [...request.headers], request[TOKEN].bytes, done);
      if (signal && id !== null) {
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
      });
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
  const connect = (element, isAdded) => {
    const type = registry.get(element.localName);
    if (!type || (isAdded && !element.isConnected)) return;
    if (isAdded) upgrade(element, type);
    const callback = isAdded ? element.connectedCallback : element.disconnectedCallback;
    if (!callback || (!isAdded && !element[upgraded])) return;
    try {
      callback.call(element);
    } catch (error) {
      failed(error);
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
      for (const element of native.everywhere(name)) connect(element, true);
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
    upgrade(root) { for (const element of [root, ...root.querySelectorAll("*")]) if (registry.has(element.localName)) upgrade(element, registry.get(element.localName)); },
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
      frames.timer = native.timer(() => {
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
      }, 16);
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
  class MessagePort extends EventTarget {
    postMessage(data) {
      const other = this[TOKEN].other;
      const message = structuredClone(data);
      native.timer(() => send(other, new MessageEvent("message", { data: message })), 0);
    }
    start() {}
    close() {}
  }
  class MessageChannel {
    constructor() {
      this.port1 = new MessagePort();
      this.port2 = new MessagePort();
      Object.defineProperty(this.port1, TOKEN, { value: { other: this.port2 } });
      Object.defineProperty(this.port2, TOKEN, { value: { other: this.port1 } });
    }
  }
  handled(MessagePort.prototype, ["message"]);
  handled(BroadcastChannel.prototype, ["message"]);

  const agent = "Mozilla/5.0 (X11; HamixOS x86_64) NookBrowser/1.0";
  const navigator = {
    userAgent: agent, appVersion: agent.slice(8), appName: "Netscape", appCodeName: "Mozilla", product: "Gecko", platform: "HamixOS",
    vendor: "", language: "en-US", languages: ["en-US", "en"], onLine: true, cookieEnabled: true, doNotTrack: "1", hardwareConcurrency: 4,
    maxTouchPoints: 0, webdriver: false, plugins: [], mimeTypes: [], pdfViewerEnabled: false,
    javaEnabled: () => false, sendBeacon: () => true, userActivation: { hasBeenActive: false, isActive: false },
    storage: { estimate: () => Promise.resolve({ usage: 0, quota: 5242880 }), persist: () => Promise.resolve(false), persisted: () => Promise.resolve(false) }, vibrate: () => false,
    clipboard: { writeText: () => Promise.reject(new DOMException("The clipboard is not available", "NotAllowedError")) },
    permissions: { query: () => Promise.resolve({ state: "denied", addEventListener() {} }) },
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
    getEntries: () => marks.slice(),
    getEntriesByType: (kind) => marks.filter((mark) => mark.entryType === kind),
    getEntriesByName: (name) => marks.filter((mark) => mark.name === name),
    addEventListener() {},
    setResourceTimingBufferSize() {},
  };
  const hex = (bytes) => Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
  const crypto = {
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

  const mouse = "click dblclick auxclick contextmenu mousedown mouseup mousemove mouseover mouseout mouseenter mouseleave pointerdown pointerup pointermove pointerover pointerout pointerenter pointerleave pointercancel wheel touchstart touchend touchmove touchcancel";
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
    window: global, self: global, top: global, parent: global, frames: global, opener: null, frameElement: null, name: "", closed: false,
    length: 0, devicePixelRatio: 1, isSecureContext: native.url()[2] === "https:", origin: native.url()[1], crossOriginIsolated: false,
    document, history, navigator, performance, crypto, console, screen: plainScreen, customElements, CSS,
    setTimeout: timers(false), setInterval: timers(true), clearTimeout: untimer, clearInterval: untimer,
    requestAnimationFrame, cancelAnimationFrame(id) { frames.waiting.delete(id); },
    requestIdleCallback(callback) { return native.timer(() => callback({ didTimeout: false, timeRemaining: () => 20 }), 20); },
    cancelIdleCallback: untimer,
    queueMicrotask(callback) {
      if (typeof callback !== "function") throw new TypeError("The callback is not a function");
      native.job(callback);
    },
    structuredClone, fetch,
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
    postMessage(data) {
      const message = structuredClone(data);
      native.timer(() => send(global, new MessageEvent("message", { data: message, origin: native.url()[1], source: global })), 0);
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
    "Navigator", "Screen", "Selection", "Crypto", "Performance", "DOMImplementation", "CSSRule", "CSSStyleRule", "CSSMediaRule", "StyleSheet", "FontFaceSet",
    "NamedNodeMap", "DOMStringMap", "FileList", "Touch", "CustomElementRegistry", "ResizeObserverEntry", "PerformanceEntry",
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
    TextDecoderStream, TextEncoderStream, FileReader, WebSocket, EventSource, CloseEvent, AnimationEvent, TransitionEvent, TouchEvent, DragEvent, ClipboardEvent,
    CompositionEvent, BeforeUnloadEvent, ToggleEvent, SecurityPolicyViolationEvent, DataTransfer, DOMPoint, DOMPointReadOnly, VisualViewport,
    AbortController, AbortSignal, Attr, Audio, Blob, BroadcastChannel, CSSStyleDeclaration, CSSStyleSheet: ConstructedSheet, CharacterData, Comment, CustomEvent,
    DOMException, DOMParser, DOMRect, DOMRectReadOnly, DOMTokenList, Document, HTMLDocument: Document, DocumentFragment, DocumentType, Element, ElementInternals, ErrorEvent, Event,
    EventTarget, File, FocusEvent, FormData, HTMLAnchorElement, HTMLAudioElement, HTMLBRElement, HTMLBaseElement, HTMLBodyElement,
    HTMLAllCollection, HTMLButtonElement, HTMLCanvasElement, HTMLCollection, HTMLDetailsElement, HTMLDialogElement, HTMLDivElement, HTMLElement,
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
    fire(target, type, init) {
      const event = new (kinds[type] || (/^mouse/.test(type) ? MouseEvent : /^pointer/.test(type) ? PointerEvent : Event))(type, {
        bubbles: !quiet.has(type),
        cancelable: !quiet.has(type) && !solid.has(type),
        composed: true,
        ...init,
      });
      event.isTrusted = true;
      if (type === "scroll" || type === "resize" || type === "load") viewChanged();
      return send(target === undefined ? global : target, event);
    },
    moved(oldURL, newURL) {
      entries.length = ++entry;
      entries.push({ state: null, url: newURL });
      send(global, new PopStateEvent("popstate", { state: null }));
      send(global, new HashChangeEvent("hashchange", { oldURL, newURL }));
    },
    records: deliver,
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
    custom(elements, isAdded) { for (const element of elements) connect(element, isAdded); },
    attribute(element, name, before, after) {
      const type = registry.get(element.localName);
      if (!type || !element[upgraded] || !element.attributeChangedCallback) return;
      if ((type.observedAttributes || []).includes(name)) element.attributeChangedCallback(name, before, after, null);
    },
  };
});
