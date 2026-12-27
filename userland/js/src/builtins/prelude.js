(function () {
  const hide = globalThis["\0hide"];
  const iterators = globalThis["\0iterator"];
  const typed = globalThis["\0typed"];
  const check = (f) => {
    if (typeof f !== "function") throw new TypeError(String(f) + " is not a function");
  };
  const merge = (list, compare) => {
    let from = list;
    let to = new Array(list.length);
    const length = list.length;
    for (let width = 1; width < length; width *= 2) {
      for (let start = 0; start < length; start += 2 * width) {
        const middle = Math.min(start + width, length);
        const end = Math.min(start + 2 * width, length);
        let a = start, b = middle, at = start;
        while (a < middle && b < end) to[at++] = compare(from[b], from[a]) < 0 ? from[b++] : from[a++];
        while (a < middle) to[at++] = from[a++];
        while (b < end) to[at++] = from[b++];
      }
      const spare = from;
      from = to;
      to = spare;
    }
    return from;
  };
  const sorted = (list, compare) => {
    if (compare === undefined) return Array.prototype["\0sort"](list);
    check(compare);
    const defined = [];
    let missing = 0;
    for (let i = 0; i < list.length; i++) {
      if (list[i] === undefined) missing++;
      else defined.push(list[i]);
    }
    const result = merge(defined, compare);
    while (missing-- > 0) result.push(undefined);
    return result;
  };
  const flatten = (list, depth, out) => {
    for (let i = 0; i < list.length; i++) {
      if (!(i in list)) continue;
      if (depth > 0 && Array.isArray(list[i])) flatten(list[i], depth - 1, out);
      else out.push(list[i]);
    }
    return out;
  };
  const walks = {
    forEach(f, self) {
      check(f);
      for (let i = 0, n = this.length; i < n; i++) if (i in this) f.call(self, this[i], i, this);
    },
    some(f, self) {
      check(f);
      for (let i = 0, n = this.length; i < n; i++) if (i in this && f.call(self, this[i], i, this)) return true;
      return false;
    },
    every(f, self) {
      check(f);
      for (let i = 0, n = this.length; i < n; i++) if (i in this && !f.call(self, this[i], i, this)) return false;
      return true;
    },
    find(f, self) {
      check(f);
      for (let i = 0, n = this.length; i < n; i++) if (f.call(self, this[i], i, this)) return this[i];
    },
    findIndex(f, self) {
      check(f);
      for (let i = 0, n = this.length; i < n; i++) if (f.call(self, this[i], i, this)) return i;
      return -1;
    },
    findLast(f, self) {
      check(f);
      for (let i = this.length - 1; i >= 0; i--) if (f.call(self, this[i], i, this)) return this[i];
    },
    findLastIndex(f, self) {
      check(f);
      for (let i = this.length - 1; i >= 0; i--) if (f.call(self, this[i], i, this)) return i;
      return -1;
    },
    reduce(f, start) {
      check(f);
      let i = 0;
      const n = this.length;
      if (arguments.length < 2) {
        while (i < n && !(i in this)) i++;
        if (i >= n) throw new TypeError("Reduce of empty array with no initial value");
        start = this[i++];
      }
      for (; i < n; i++) if (i in this) start = f(start, this[i], i, this);
      return start;
    },
    reduceRight(f, start) {
      check(f);
      let i = this.length - 1;
      if (arguments.length < 2) {
        while (i >= 0 && !(i in this)) i--;
        if (i < 0) throw new TypeError("Reduce of empty array with no initial value");
        start = this[i--];
      }
      for (; i >= 0; i--) if (i in this) start = f(start, this[i], i, this);
      return start;
    },
    at(i) {
      i = Math.trunc(i) || 0;
      return this[i < 0 ? i + this.length : i];
    },
    copyWithin(to, from, end) {
      const part = Array.prototype.slice.call(this, from, end);
      to = to < 0 ? Math.max(this.length + to, 0) : to;
      for (let i = 0; i < part.length && to + i < this.length; i++) this[to + i] = part[i];
      return this;
    },
  };
  hide(Array.prototype, walks);
  hide(Array.prototype, {
    map(f, self) {
      check(f);
      const n = this.length;
      const out = new Array(n);
      for (let i = 0; i < n; i++) if (i in this) out[i] = f.call(self, this[i], i, this);
      return out;
    },
    filter(f, self) {
      check(f);
      const out = [];
      for (let i = 0, n = this.length; i < n; i++) {
        if (i in this) {
          const value = this[i];
          if (f.call(self, value, i, this)) out.push(value);
        }
      }
      return out;
    },
    flat(depth) {
      return flatten(this, depth === undefined ? 1 : Math.min(+depth || 0, 200), []);
    },
    flatMap(f, self) {
      return flatten(this.map(f, self), 1, []);
    },
    sort(compare) {
      const result = sorted(Array.prototype.slice.call(this), compare);
      for (let i = 0; i < result.length; i++) this[i] = result[i];
      return this;
    },
    toSorted(compare) {
      return sorted(this.slice(), compare);
    },
    toReversed() {
      return this.slice().reverse();
    },
    toSpliced(...rest) {
      const copy = this.slice();
      copy.splice(...rest);
      return copy;
    },
    with(i, value) {
      const copy = this.slice();
      if (i < 0) i += copy.length;
      if (i < 0 || i >= copy.length) throw new RangeError("Invalid index");
      copy[i] = value;
      return copy;
    },
    toLocaleString() {
      return this.map((v) => (v == null ? "" : v.toLocaleString())).join(",");
    },
  });
  hide(Array, {
    of(...items) {
      return items;
    },
    from(source, map, self) {
      let list = [];
      if (source == null) throw new TypeError("Array.from requires an array-like object");
      if (source[Symbol.iterator] != null) {
        for (const item of source) list.push(item);
      } else {
        const n = Math.min(Math.max(Math.trunc(source.length) || 0, 0), 4194304);
        for (let i = 0; i < n; i++) list.push(source[i]);
      }
      if (map !== undefined) list = list.map((v, i) => map.call(self, v, i));
      return list;
    },
  });
  const plain = Array.prototype;
  hide(typed, walks);
  hide(typed, {
    map(f, self) {
      const out = new this.constructor(this.length);
      for (let i = 0; i < this.length; i++) out[i] = f.call(self, this[i], i, this);
      return out;
    },
    filter(f, self) {
      return new this.constructor(plain.filter.call(this, f, self));
    },
    fill(value, from, to) {
      return plain.fill.call(this, value, from, to);
    },
    sort(compare) {
      const result = merge(plain.slice.call(this), compare || ((a, b) => a - b));
      for (let i = 0; i < result.length; i++) this[i] = result[i];
      return this;
    },
    join(by) {
      return plain.join.call(this, by);
    },
    toString() {
      return plain.join.call(this, ",");
    },
    reverse() {
      return plain.reverse.call(this);
    },
    indexOf(...a) {
      return plain.indexOf.apply(this, a);
    },
    lastIndexOf(...a) {
      return plain.lastIndexOf.apply(this, a);
    },
    includes(...a) {
      return plain.includes.apply(this, a);
    },
    keys() {
      return plain.keys.call(this);
    },
    entries() {
      return plain.entries.call(this);
    },
  });
  for (const name of ["Int8", "Uint8", "Uint8Clamped", "Int16", "Uint16", "Int32", "Uint32", "Float32", "Float64"]) {
    const type = globalThis[name + "Array"];
    hide(type, {
      from(source, map) {
        return new type(Array.from(source, map));
      },
      of(...items) {
        return new type(items);
      },
    });
  }
  class DataView {
    #bytes;
    constructor(buffer, offset = 0, length = buffer.byteLength - offset) {
      this.#bytes = new Uint8Array(buffer, offset, length);
      this.buffer = buffer;
      this.byteOffset = offset;
      this.byteLength = length;
    }
    static {
      const kinds = { Int8: 1, Uint8: 1, Int16: 2, Uint16: 2, Int32: 4, Uint32: 4, Float32: 4, Float64: 8 };
      for (const kind in kinds) {
        const size = kinds[kind];
        const type = globalThis[kind + "Array"];
        hide(DataView.prototype, {
          ["get" + kind](at, little) {
            if (at < 0 || at + size > this.byteLength) throw new RangeError("Offset is outside the bounds of the DataView");
            const part = this.#bytes.slice(at, at + size);
            if (!little) part.reverse();
            return new type(part.buffer)[0];
          },
          ["set" + kind](at, value, little) {
            if (at < 0 || at + size > this.byteLength) throw new RangeError("Offset is outside the bounds of the DataView");
            const part = new Uint8Array(new type([value]).buffer);
            if (!little) part.reverse();
            this.#bytes.set(part, at);
          },
        });
      }
    }
  }
  hide(globalThis, { DataView });
  hide(Object, {
    defineProperties(target, all) {
      for (const key of Reflect.ownKeys(all)) {
        if (Object.prototype.propertyIsEnumerable.call(all, key)) Object.defineProperty(target, key, all[key]);
      }
      return target;
    },
    getOwnPropertyDescriptors(target) {
      const out = {};
      for (const key of Reflect.ownKeys(target)) out[key] = Object.getOwnPropertyDescriptor(target, key);
      return out;
    },
    fromEntries(list) {
      const out = {};
      for (const pair of list) out[pair[0]] = pair[1];
      return out;
    },
    groupBy(list, f) {
      const out = Object.create(null);
      let i = 0;
      for (const item of list) (out[f(item, i++)] ||= []).push(item);
      return out;
    },
  });
  hide(Map, {
    groupBy(list, f) {
      const out = new Map();
      let i = 0;
      for (const item of list) {
        const key = f(item, i++);
        if (out.has(key)) out.get(key).push(item);
        else out.set(key, [item]);
      }
      return out;
    },
  });
  hide(Object.prototype, {
    toLocaleString() {
      return this.toString();
    },
    __defineGetter__(name, get) {
      Object.defineProperty(this, name, { get, enumerable: true, configurable: true });
    },
    __defineSetter__(name, set) {
      Object.defineProperty(this, name, { set, enumerable: true, configurable: true });
    },
  });
  hide(Reflect, {
    apply(f, self, list) {
      return Function.prototype.apply.call(f, self, list);
    },
    getPrototypeOf: Object.getPrototypeOf,
    setPrototypeOf(target, proto) {
      Object.setPrototypeOf(target, proto);
      return true;
    },
    defineProperty(target, key, descriptor) {
      try {
        Object.defineProperty(target, key, descriptor);
        return true;
      } catch {
        return false;
      }
    },
    getOwnPropertyDescriptor: Object.getOwnPropertyDescriptor,
    isExtensible: Object.isExtensible,
    preventExtensions(target) {
      Object.preventExtensions(target);
      return true;
    },
  });
  const eachIn = {
    forEach(f, self) {
      check(f);
      for (const [key, value] of this.entries()) f.call(self, value, key, this);
    },
  };
  hide(Map.prototype, eachIn);
  hide(Set.prototype, eachIn);
  hide(Set.prototype, {
    union(other) {
      return new Set([...this, ...other.keys()]);
    },
    intersection(other) {
      return new Set([...this].filter((v) => other.has(v)));
    },
    difference(other) {
      return new Set([...this].filter((v) => !other.has(v)));
    },
    isSubsetOf(other) {
      return [...this].every((v) => other.has(v));
    },
    isSupersetOf(other) {
      return [...other.keys()].every((v) => this.has(v));
    },
    isDisjointFrom(other) {
      return ![...this].some((v) => other.has(v));
    },
  });
  hide(iterators, {
    map: function* (f) {
      let i = 0;
      for (const v of this) yield f(v, i++);
    },
    filter: function* (f) {
      let i = 0;
      for (const v of this) if (f(v, i++)) yield v;
    },
    take: function* (n) {
      if (n <= 0) return;
      for (const v of this) {
        yield v;
        if (--n <= 0) return;
      }
    },
    drop: function* (n) {
      for (const v of this) if (n-- <= 0) yield v;
    },
    toArray() {
      return [...this];
    },
    forEach(f) {
      for (const v of this) f(v);
    },
    some(f) {
      for (const v of this) if (f(v)) return true;
      return false;
    },
    every(f) {
      for (const v of this) if (!f(v)) return false;
      return true;
    },
    find(f) {
      for (const v of this) if (f(v)) return v;
    },
    reduce(f, ...rest) {
      return [...this].reduce(f, ...rest);
    },
  });
  hide(globalThis, {
    WeakRef: class WeakRef {
      #target;
      constructor(target) {
        this.#target = target;
      }
      deref() {
        return this.#target;
      }
    },
    FinalizationRegistry: class FinalizationRegistry {
      register() {}
      unregister() {
        return false;
      }
    },
  });
  hide(Promise.prototype, {
    catch(f) {
      return this.then(undefined, f);
    },
    finally(f) {
      if (typeof f !== "function") return this.then(f, f);
      return this.then(
        (value) => Promise.resolve(f()).then(() => value),
        (error) =>
          Promise.resolve(f()).then(() => {
            throw error;
          }),
      );
    },
  });
  const gather = (list, start) =>
    new Promise((resolve, reject) => {
      const out = [];
      let left = 1;
      const done = () => {
        if (--left === 0) resolve(out);
      };
      let at = 0;
      for (const item of list) {
        left++;
        start(Promise.resolve(item), at++, out, done, reject);
      }
      done();
    });
  hide(Promise, {
    all(list) {
      return gather(list, (p, i, out, done, reject) =>
        p.then((value) => {
          out[i] = value;
          done();
        }, reject),
      );
    },
    allSettled(list) {
      return gather(list, (p, i, out, done) =>
        p.then(
          (value) => {
            out[i] = { status: "fulfilled", value };
            done();
          },
          (reason) => {
            out[i] = { status: "rejected", reason };
            done();
          },
        ),
      );
    },
    any(list) {
      return new Promise((resolve, reject) => {
        gather(list, (p, i, out, done) =>
          p.then(resolve, (error) => {
            out[i] = error;
            done();
          }),
        ).then((errors) => reject(new AggregateError(errors, "All promises were rejected")));
      });
    },
    race(list) {
      return new Promise((resolve, reject) => {
        for (const item of list) Promise.resolve(item).then(resolve, reject);
      });
    },
    withResolvers() {
      let resolve, reject;
      const promise = new Promise((a, b) => {
        resolve = a;
        reject = b;
      });
      return { promise, resolve, reject };
    },
    try(f, ...rest) {
      return new Promise((resolve) => resolve(f(...rest)));
    },
  });
  globalThis["\0asyncFromSync"] = (source) => {
    const walker = source[Symbol.iterator]();
    return {
      next() {
        const { value, done } = walker.next();
        return Promise.resolve(value).then((value) => ({ value, done }));
      },
      return() {
        return Promise.resolve(walker.return ? walker.return() : {});
      },
    };
  };
  hide(String, {
    raw(parts, ...values) {
      let out = "";
      for (let i = 0; i < parts.raw.length; i++) out += parts.raw[i] + (i < parts.raw.length - 1 && i < values.length ? values[i] : "");
      return out;
    },
  });
  const months = "January,February,March,April,May,June,July,August,September,October,November,December".split(",");
  const days = "Sunday,Monday,Tuesday,Wednesday,Thursday,Friday,Saturday".split(",");
  const pad = (n) => String(n).padStart(2, "0");
  const showDate = (date, options, parts) => {
    if (isNaN(date)) return "Invalid Date";
    const o = options || {};
    const named = o.weekday || o.year || o.month || o.day;
    const timed = o.hour || o.minute || o.second;
    let wantsDate = named || o.dateStyle || (!timed && !o.timeStyle && parts !== "time");
    let wantsTime = timed || o.timeStyle || (!named && !o.dateStyle && parts !== "date");
    const out = [];
    if (wantsDate) {
      const style = o.dateStyle;
      const month = style ? { full: "long", long: "long", medium: "short" }[style] : o.month;
      const all = !named && !style;
      const day = all || style || o.day ? date.getDate() : "";
      const year = all || style || o.year ? (o.year === "2-digit" || style === "short" ? pad(date.getFullYear() % 100) : date.getFullYear()) : "";
      const number = o.month === "2-digit" ? pad(date.getMonth() + 1) : date.getMonth() + 1;
      const shownDay = o.day === "2-digit" ? pad(day) : day;
      const name = month === "long" || month === "short" ? months[date.getMonth()].slice(0, month === "long" ? 99 : 3) : "";
      const weekday = o.weekday || (style === "full" ? "long" : "");
      let text;
      if (name) {
        text = name + (day !== "" ? " " + shownDay : "");
        if (year !== "") text += (day !== "" ? ", " : " ") + year;
      } else {
        text = [all || style || o.month ? number : "", shownDay, year].filter((p) => p !== "").join("/");
      }
      if (weekday) text = days[date.getDay()].slice(0, weekday === "long" ? 99 : 3) + (text ? ", " + text : "");
      out.push(text);
    }
    if (wantsTime) {
      const hour = date.getHours();
      const half = !(o.hour12 === false || o.hourCycle === "h23" || o.hourCycle === "h24");
      const shown = half ? hour % 12 || 12 : pad(hour);
      const all = !timed && !o.timeStyle;
      let text = String(o.hour === "2-digit" ? pad(shown) : shown);
      if (all || o.timeStyle || o.minute) text += ":" + pad(date.getMinutes());
      if (all || o.second || (o.timeStyle && o.timeStyle !== "short")) text += ":" + pad(date.getSeconds());
      out.push(text + (half ? (hour < 12 ? " AM" : " PM") : ""));
    }
    return out.join(", ");
  };
  hide(Date.prototype, {
    getYear() {
      return this.getFullYear() - 1900;
    },
    toLocaleDateString(locale, options) {
      return showDate(this, options, "date");
    },
    toLocaleTimeString(locale, options) {
      return showDate(this, options, "time");
    },
    toLocaleString(locale, options) {
      return showDate(this, options, "both");
    },
    toGMTString: Date.prototype.toUTCString,
  });
  const showNumber = (value, options) => {
    const o = options || {};
    if (!isFinite(value)) return isNaN(value) ? "NaN" : value < 0 ? "-∞" : "∞";
    let suffix = "";
    if (o.style === "percent") {
      value *= 100;
      suffix = "%";
    }
    if (o.notation === "compact") {
      for (const [size, name] of [[1e12, "T"], [1e9, "B"], [1e6, "M"], [1e3, "K"]]) {
        if (Math.abs(value) >= size) {
          const short = value / size;
          return String(Math.abs(short) < 100 ? Math.round(short * 10) / 10 : Math.round(short)) + name;
        }
      }
    }
    const least = o.minimumFractionDigits ?? (o.style === "currency" ? 2 : 0);
    const most = o.maximumFractionDigits ?? Math.max(least, o.style === "currency" ? 2 : o.style === "percent" ? 0 : 3);
    let [whole, part = ""] = Math.abs(value).toFixed(most).split(".");
    while (part.length > least && part.endsWith("0")) part = part.slice(0, -1);
    if (o.useGrouping !== false) whole = whole.replace(/\B(?=(\d{3})+$)/g, ",");
    const symbol = o.style === "currency" ? { USD: "$", EUR: "€", GBP: "£", UAH: "₴", JPY: "¥" }[o.currency] || o.currency + " " : "";
    return (value < 0 ? "-" : "") + symbol + whole + (part ? "." + part : "") + suffix;
  };
  hide(Number.prototype, {
    toLocaleString(locale, options) {
      return showNumber(+this, options);
    },
  });
  const resolved = (options) => ({ locale: "en-US", timeZone: "UTC", numberingSystem: "latn", calendar: "gregory", ...options });
  const service = (name, methods) => {
    const type = {
      [name]: function (locale, options) {
        if (!(this instanceof type)) return new type(locale, options);
        const own = options || {};
        for (const key in methods) hide(this, { [key]: (...rest) => methods[key](own, ...rest) });
        hide(this, { resolvedOptions: () => resolved(own) });
      },
    }[name];
    hide(type, { supportedLocalesOf: (list) => [].concat(list || []) });
    return type;
  };
  const Intl = {};
  hide(Intl, {
    getCanonicalLocales: (list) => [].concat(list || []),
    DateTimeFormat: service("DateTimeFormat", {
      format: (o, date) => showDate(date === undefined ? new Date() : new Date(date), o, "date"),
      formatToParts: (o, date) => [{ type: "literal", value: showDate(new Date(date), o, "date") }],
    }),
    NumberFormat: service("NumberFormat", {
      format: (o, value) => showNumber(+value, o),
      formatToParts: (o, value) => [{ type: "integer", value: showNumber(+value, o) }],
    }),
    Collator: service("Collator", {
      compare: (o, a, b) => {
        if (o.numeric && !isNaN(a) && !isNaN(b)) return a - b;
        return String(a).localeCompare(String(b));
      },
    }),
    PluralRules: service("PluralRules", { select: (o, n) => (+n === 1 ? "one" : "other") }),
    ListFormat: service("ListFormat", {
      format: (o, list) => {
        const items = [...list];
        if (items.length < 2) return items.join("");
        const word = o.type === "disjunction" ? "or" : "and";
        return items.length === 2 ? items.join(` ${word} `) : items.slice(0, -1).join(", ") + `, ${word} ` + items.at(-1);
      },
    }),
    RelativeTimeFormat: service("RelativeTimeFormat", {
      format: (o, value, unit) => {
        unit = String(unit).replace(/s$/, "");
        const n = Math.abs(value);
        if (o.numeric === "auto" && value === 0) return unit === "day" ? "today" : `this ${unit}`;
        if (o.numeric === "auto" && n === 1) return unit === "day" ? (value < 0 ? "yesterday" : "tomorrow") : (value < 0 ? "last " : "next ") + unit;
        const text = `${showNumber(n)} ${unit}${n === 1 ? "" : "s"}`;
        return value < 0 || Object.is(value, -0) ? text + " ago" : "in " + text;
      },
    }),
    Segmenter: service("Segmenter", {
      segment: (o, text) => {
        const parts = o.granularity === "word" ? text.match(/[\p{L}\p{N}_']+|[^\p{L}\p{N}_']/gu) || [] : [...text];
        let index = 0;
        return parts.map((segment) => {
          const out = { segment, index, input: text, isWordLike: /[\p{L}\p{N}]/u.test(segment) };
          index += segment.length;
          return out;
        });
      },
    }),
    DisplayNames: service("DisplayNames", { of: (o, code) => code }),
    Locale: class Locale {
      constructor(tag) {
        this.baseName = String(tag);
        this.language = this.baseName.split("-")[0];
      }
      toString() {
        return this.baseName;
      }
    },
  });
  hide(globalThis, { Intl });
  const escapeHtml = { anchor: "a", big: "big", bold: "b", link: "a", small: "small", sub: "sub", sup: "sup" };
  for (const name in escapeHtml) {
    hide(String.prototype, {
      [name](value) {
        const attribute = name === "anchor" ? "name" : name === "link" ? "href" : "";
        const opening = attribute ? ` ${attribute}="${String(value).replaceAll('"', "&quot;")}"` : "";
        return `<${escapeHtml[name]}${opening}>${this}</${escapeHtml[name]}>`;
      },
    });
  }
  delete globalThis["\0hide"];
  delete globalThis["\0iterator"];
  delete globalThis["\0typed"];
  return hide;
})();
