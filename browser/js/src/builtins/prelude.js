(function () {
  "use strict";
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
      if (compare !== undefined) check(compare);
      if (this == null) throw new TypeError("Array method called on null or undefined");
      if (this.length < 2) return this;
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
  const defineProperty = Object.defineProperty;
  const put = (target, key, value) => defineProperty(target, key, { value, writable: true, enumerable: true, configurable: true });
  const made = (self) => typeof self === "function" && self !== Array;
  hide(Array, {
    of(...items) {
      if (!made(this)) return items;
      const out = new this(items.length);
      for (let i = 0; i < items.length; i++) put(out, i, items[i]);
      out.length = items.length;
      return out;
    },
    from(source, map, self) {
      if (map !== undefined) check(map);
      if (source == null) throw new TypeError("Array.from requires an array-like object");
      const own = made(this);
      const iterable = source[Symbol.iterator] != null;
      let count = 0;
      let length = 0;
      if (!iterable) length = Math.min(Math.max(Math.trunc(source.length) || 0, 0), 4194304);
      const out = !own ? [] : iterable ? new this() : new this(length);
      const add = (item) => {
        const value = map === undefined ? item : map.call(self, item, count);
        if (own) put(out, count, value);
        else out.push(value);
        count++;
      };
      if (iterable) for (const item of source) add(item);
      else for (let i = 0; i < length; i++) add(source[i]);
      if (own) out.length = count;
      return out;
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
      const low = (at, little) => (little ? at : at + 4);
      const high = (at, little) => (little ? at + 4 : at);
      for (const [kind, wrap] of [["BigInt64", BigInt.asIntN], ["BigUint64", BigInt.asUintN]]) {
        hide(DataView.prototype, {
          ["get" + kind](at, little) {
            const top = BigInt(this.getUint32(high(at, little), little));
            return wrap(64, (top << 32n) | BigInt(this.getUint32(low(at, little), little)));
          },
          ["set" + kind](at, value, little) {
            const whole = BigInt.asUintN(64, value);
            this.setUint32(high(at, little), Number(whole >> 32n), little);
            this.setUint32(low(at, little), Number(whole & 0xffffffffn), little);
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
      if (Object(list) !== list) throw new TypeError("The argument list is not an object");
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
  const setLike = (other) => {
    if (Object(other) !== other) throw new TypeError("The argument is not set-like");
    const size = +other.size;
    if (size !== size) throw new TypeError("The size of a set-like object is not a number");
    if (size < 0) throw new RangeError("The size of a set-like object is negative");
    check(other.has);
    check(other.keys);
    return other;
  };
  const keysOf = (other) => {
    const walk = setLike(other).keys();
    return { [Symbol.iterator]: () => walk };
  };
  hide(Set.prototype, {
    union(other) {
      const out = new Set(this);
      for (const v of keysOf(other)) out.add(v);
      return out;
    },
    intersection(other) {
      setLike(other);
      return new Set([...this].filter((v) => other.has(v)));
    },
    difference(other) {
      setLike(other);
      return new Set([...this].filter((v) => !other.has(v)));
    },
    isSubsetOf(other) {
      setLike(other);
      return [...this].every((v) => other.has(v));
    },
    isSupersetOf(other) {
      for (const v of keysOf(other)) if (!this.has(v)) return false;
      return true;
    },
    isDisjointFrom(other) {
      setLike(other);
      return ![...this].some((v) => other.has(v));
    },
  });
  const close = (walk) => {
    if (Object(walk) === walk && typeof walk.return === "function") walk.return();
  };
  const walker = (walk, valid) => {
    if (Object(walk) !== walk) throw new TypeError("Iterator helpers need an object");
    try {
      valid();
    } catch (error) {
      close(walk);
      throw error;
    }
    const next = walk.next;
    const source = {
      next: () => next.call(walk),
      return: () => (close(walk), { done: true }),
      [Symbol.iterator]: () => source,
    };
    return source;
  };
  const counted = (n) => () => {
    const size = +n;
    if (size !== size || size < 0) throw new RangeError("Iterator helper count must be a non-negative number");
  };
  function* mapped(source, f) {
    let i = 0;
    for (const v of source) yield f(v, i++);
  }
  function* filtered(source, f) {
    let i = 0;
    for (const v of source) if (f(v, i++)) yield v;
  }
  function* taken(source, n) {
    if (n <= 0) return void source.return();
    for (const v of source) {
      yield v;
      if (--n <= 0) return;
    }
  }
  function* dropped(source, n) {
    for (const v of source) if (n-- <= 0) yield v;
  }
  function* flattened(source, f) {
    let i = 0;
    for (const v of source) yield* f(v, i++);
  }
  hide(iterators, {
    map(f) {
      return mapped(walker(this, () => check(f)), f);
    },
    filter(f) {
      return filtered(walker(this, () => check(f)), f);
    },
    flatMap(f) {
      return flattened(walker(this, () => check(f)), f);
    },
    take(n) {
      return taken(walker(this, counted(n)), Math.trunc(+n));
    },
    drop(n) {
      return dropped(walker(this, counted(n)), Math.trunc(+n));
    },
    toArray() {
      return [...walker(this, () => {})];
    },
    forEach(f) {
      let i = 0;
      for (const v of walker(this, () => check(f))) f(v, i++);
    },
    some(f) {
      let i = 0;
      for (const v of walker(this, () => check(f))) if (f(v, i++)) return true;
      return false;
    },
    every(f) {
      let i = 0;
      for (const v of walker(this, () => check(f))) if (!f(v, i++)) return false;
      return true;
    },
    find(f) {
      let i = 0;
      for (const v of walker(this, () => check(f))) if (f(v, i++)) return v;
    },
    reduce(f, ...rest) {
      let i = 0;
      let has = rest.length > 0;
      let total = rest[0];
      for (const v of walker(this, () => check(f))) {
        total = has ? f(total, v, i) : v;
        has = true;
        i++;
      }
      if (!has) throw new TypeError("Reduce of empty iterator with no initial value");
      return total;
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
  const resumeGenerator = globalThis["\0resume"];
  const generatorStates = new WeakMap();
  const advanceGenerator = (state, mode, value) => {
    const { resolve, reject } = state.queue[0];
    const finish = (settle, result) => {
      state.queue.shift();
      settle(result);
      if (state.queue.length) startGenerator(state);
      else state.isRunning = false;
    };
    let step, result;
    try {
      [step, result] = resumeGenerator(state.inner, mode, value);
    } catch (error) {
      return finish(reject, error);
    }
    if (step === "yield") return finish(resolve, { value: result, done: false });
    if (step === "return") return finish(resolve, { value: result, done: true });
    Promise.resolve(result).then(
      (value) => advanceGenerator(state, "next", value),
      (error) => advanceGenerator(state, "throw", error),
    );
  };
  const startGenerator = (state) => {
    state.isRunning = true;
    const { mode, value } = state.queue[0];
    if (mode !== "return") return advanceGenerator(state, mode, value);
    Promise.resolve(value).then(
      (value) => advanceGenerator(state, "return", value),
      (error) => advanceGenerator(state, "throw", error),
    );
  };
  const askGenerator = (generator, mode, value) =>
    new Promise((resolve, reject) => {
      const state = generatorStates.get(generator);
      if (!state) throw new TypeError(mode + " method called on an incompatible receiver");
      state.queue.push({ mode, value, resolve, reject });
      if (!state.isRunning) startGenerator(state);
    });
  globalThis["\0asyncGenerator"] = (inner, outer) => {
    generatorStates.set(outer, { inner, queue: [], isRunning: false });
  };
  hide(globalThis["\0asyncGenerators"], {
    next(value) {
      return askGenerator(this, "next", value);
    },
    throw(error) {
      return askGenerator(this, "throw", error);
    },
    return(value) {
      return askGenerator(this, "return", value);
    },
    [Symbol.asyncIterator]() {
      return this;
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
  const tag = (locale) => String([].concat(locale ?? [])[0] ?? "en-US");
  const isUkrainian = (locale) => /^uk\b/i.test(tag(locale));
  const localized = (options, locale) => (locale === undefined ? options || {} : { ...options, locale: tag(locale) });
  const ukMonths = "січень,лютий,березень,квітень,травень,червень,липень,серпень,вересень,жовтень,листопад,грудень".split(",");
  const ukOfMonths = "січня,лютого,березня,квітня,травня,червня,липня,серпня,вересня,жовтня,листопада,грудня".split(",");
  const ukShortMonths = "січ.,лют.,бер.,квіт.,трав.,черв.,лип.,серп.,вер.,жовт.,лист.,груд.".split(",");
  const ukDays = "неділя,понеділок,вівторок,середа,четвер,пʼятниця,субота".split(",");
  const ukShortDays = "нд,пн,вт,ср,чт,пт,сб".split(",");
  const showUkrainianDate = (date, o, wantsDate, wantsTime) => {
    const timed = o.hour || o.minute || o.second;
    let day = "";
    if (wantsDate) {
      const style = o.dateStyle;
      const all = !(o.weekday || o.year || o.month || o.day) && !style;
      const month = style ? { full: "long", long: "long", medium: "short", short: "2-digit" }[style] : o.month;
      const hasDay = all || style || o.day;
      const hasYear = all || style || o.year;
      const year = o.year === "2-digit" || style === "short" ? pad(date.getFullYear() % 100) : date.getFullYear();
      const at = date.getMonth();
      if (month === "long" || month === "short") {
        const name = month === "short" ? ukShortMonths[at] : hasDay ? ukOfMonths[at] : ukMonths[at];
        day = [hasDay ? date.getDate() : "", name, hasYear ? year + " р." : ""].filter((p) => p !== "").join(" ");
      } else {
        const parts = [hasDay ? pad(date.getDate()) : "", all || style || o.month ? pad(at + 1) : "", hasYear ? year : ""];
        day = parts.filter((p) => p !== "").join(".");
      }
      const weekday = o.weekday || (style === "full" ? "long" : "");
      if (weekday) {
        const name = (weekday === "long" ? ukDays : ukShortDays)[date.getDay()];
        day = day ? name + ", " + day : name;
      }
    }
    if (!wantsTime) return day;
    let time = String(o.hour === "2-digit" || !timed ? pad(date.getHours()) : date.getHours());
    if (!timed || o.minute) time += ":" + pad(date.getMinutes());
    if ((!timed && o.timeStyle !== "short") || o.second) time += ":" + pad(date.getSeconds());
    if (!day) return time;
    return day + (day.endsWith(" р.") ? " о " : ", ") + time;
  };
  const showDate = (date, options, parts) => {
    if (isNaN(date)) return "Invalid Date";
    const o = options || {};
    const named = o.weekday || o.year || o.month || o.day;
    const timed = o.hour || o.minute || o.second;
    let wantsDate = named || o.dateStyle || (!timed && !o.timeStyle && parts !== "time");
    let wantsTime = timed || o.timeStyle || (!named && !o.dateStyle && parts !== "date");
    if (isUkrainian(o.locale)) return showUkrainianDate(date, o, wantsDate, wantsTime);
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
      return showDate(this, localized(options, locale), "date");
    },
    toLocaleTimeString(locale, options) {
      return showDate(this, localized(options, locale), "time");
    },
    toLocaleString(locale, options) {
      return showDate(this, localized(options, locale), "both");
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
    const ukrainian = isUkrainian(o.locale);
    if (o.notation === "compact") {
      const sizes = ukrainian ? ["\u00a0трлн", "\u00a0млрд", "\u00a0млн", "\u00a0тис."] : ["T", "B", "M", "K"];
      for (const [size, name] of [1e12, 1e9, 1e6, 1e3].map((size, i) => [size, sizes[i]])) {
        if (Math.abs(value) >= size) {
          const short = value / size;
          const rounded = String(Math.abs(short) < 100 ? Math.round(short * 10) / 10 : Math.round(short));
          return (ukrainian ? rounded.replace(".", ",") : rounded) + name;
        }
      }
    }
    const least = o.minimumFractionDigits ?? (o.style === "currency" ? 2 : 0);
    const most = o.maximumFractionDigits ?? Math.max(least, o.style === "currency" ? 2 : o.style === "percent" ? 0 : 3);
    let [whole, part = ""] = Math.abs(value).toFixed(most).split(".");
    while (part.length > least && part.endsWith("0")) part = part.slice(0, -1);
    if (o.useGrouping !== false) whole = whole.replace(/\B(?=(\d{3})+$)/g, ukrainian ? "\u00a0" : ",");
    if (ukrainian) {
      const sign = { UAH: "₴", EUR: "€", USD: "USD", GBP: "GBP" }[o.currency] || o.currency;
      const unit = o.style === "currency" ? "\u00a0" + sign : suffix && "\u00a0" + suffix;
      return (value < 0 ? "-" : "") + whole + (part ? "," + part : "") + unit;
    }
    const symbol = o.style === "currency" ? { USD: "$", EUR: "€", GBP: "£", UAH: "₴", JPY: "¥" }[o.currency] || o.currency + " " : "";
    return (value < 0 ? "-" : "") + symbol + whole + (part ? "." + part : "") + suffix;
  };
  hide(Number.prototype, {
    toLocaleString(locale, options) {
      return showNumber(+this, localized(options, locale));
    },
  });
  const resolved = (options) => ({ locale: "en-US", timeZone: "UTC", numberingSystem: "latn", calendar: "gregory", ...options });
  const service = (name, methods) => {
    const type = {
      [name]: function (locale, options) {
        if (!(this instanceof type)) return new type(locale, options);
        const own = localized(options, locale);
        for (const key in methods) hide(this, { [key]: (...rest) => methods[key](own, ...rest) });
        hide(this, { resolvedOptions: () => resolved(own) });
      },
    }[name];
    hide(type, { supportedLocalesOf: (list) => [].concat(list || []) });
    return type;
  };
  const plural = (n) => {
    const whole = Math.abs(n);
    if (!Number.isInteger(whole)) return "other";
    if (whole % 10 === 1 && whole % 100 !== 11) return "one";
    if (whole % 10 >= 2 && whole % 10 <= 4 && (whole % 100 < 12 || whole % 100 > 14)) return "few";
    return "many";
  };
  const ukUnits = {
    second: "секунду,секунди,секунд,секунди", minute: "хвилину,хвилини,хвилин,хвилини",
    hour: "годину,години,годин,години", day: "день,дні,днів,дня", week: "тиждень,тижні,тижнів,тижня",
    month: "місяць,місяці,місяців,місяця", quarter: "квартал,квартали,кварталів,кварталу", year: "рік,роки,років,року",
  };
  const ukNear = {
    day: ["учора", "сьогодні", "завтра"], week: ["минулого тижня", "цього тижня", "наступного тижня"],
    month: ["минулого місяця", "цього місяця", "наступного місяця"], year: ["торік", "цього року", "наступного року"],
  };
  const showUkrainianRelative = (o, value, unit) => {
    if (o.numeric === "auto" && Math.abs(value) <= 1 && Number.isInteger(value)) {
      if (ukNear[unit]) return ukNear[unit][value + 1];
      if (value === 0) return unit === "second" ? "зараз" : "цієї " + ukUnits[unit].split(",")[1];
    }
    const n = Math.abs(value);
    const name = ukUnits[unit].split(",")[{ one: 0, few: 1, many: 2, other: 3 }[plural(n)]];
    const text = showNumber(n, o) + " " + name;
    return value < 0 || Object.is(value, -0) ? text + " тому" : "через " + text;
  };
  const likely = {
    ar: "Arab-EG", be: "Cyrl-BY", bg: "Cyrl-BG", bn: "Beng-BD", cs: "Latn-CZ", da: "Latn-DK", el: "Grek-GR", en: "Latn-US", et: "Latn-EE",
    fa: "Arab-IR", he: "Hebr-IL", hi: "Deva-IN", hy: "Armn-AM", ja: "Jpan-JP", ka: "Geor-GE", kk: "Cyrl-KZ", ko: "Kore-KR", mk: "Cyrl-MK",
    mr: "Deva-IN", nb: "Latn-NO", pt: "Latn-BR", ru: "Cyrl-RU", sl: "Latn-SI", sq: "Latn-AL", sr: "Cyrl-RS", sv: "Latn-SE", ta: "Taml-IN",
    te: "Telu-IN", th: "Thai-TH", uk: "Cyrl-UA", ur: "Arab-PK", vi: "Latn-VN", zh: "Hans-CN",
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
    PluralRules: service("PluralRules", {
      select: (o, n) => (isUkrainian(o.locale) && o.type !== "ordinal" ? plural(+n) : +n === 1 ? "one" : "other"),
    }),
    ListFormat: service("ListFormat", {
      format: (o, list) => {
        const items = [...list];
        if (items.length < 2) return items.join("");
        const words = isUkrainian(o.locale) ? ["або", "і"] : ["or", "and"];
        const word = words[o.type === "disjunction" ? 0 : 1];
        if (items.length === 2 || isUkrainian(o.locale)) return items.slice(0, -1).join(", ") + ` ${word} ` + items.at(-1);
        return items.slice(0, -1).join(", ") + `, ${word} ` + items.at(-1);
      },
    }),
    RelativeTimeFormat: service("RelativeTimeFormat", {
      format: (o, value, unit) => {
        unit = String(unit).replace(/s$/, "");
        if (isUkrainian(o.locale)) return showUkrainianRelative(o, +value, unit);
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
      constructor(tag, options) {
        const parts = String(tag).split("-u-")[0].split(/[-_]/);
        this.language = parts.shift().toLowerCase();
        if (!/^[a-z]{2,8}$/.test(this.language)) throw new RangeError("Incorrect locale information provided");
        for (const part of parts) {
          if (/^[a-z]{4}$/i.test(part)) this.script = part[0].toUpperCase() + part.slice(1).toLowerCase();
          else if (/^([a-z]{2}|\d{3})$/i.test(part)) this.region = part.toUpperCase();
        }
        Object.assign(this, options);
        this.baseName = [this.language, this.script, this.region].filter(Boolean).join("-");
      }
      maximize() {
        const [script, region] = (likely[this.language] || "Latn-" + this.language.toUpperCase()).split("-");
        return new Locale([this.language, this.script || script, this.region || region].join("-"));
      }
      minimize() {
        const full = this.maximize();
        const short = new Locale(this.language).maximize();
        const parts = [this.language, full.script !== short.script && full.script, full.region !== short.region && full.region];
        return new Locale(parts.filter(Boolean).join("-"));
      }
      getTextInfo() {
        return { direction: /^(ar|arc|ckb|dv|fa|he|ks|ps|sd|ug|ur|yi)$/.test(this.language) ? "rtl" : "ltr" };
      }
      get textInfo() {
        return this.getTextInfo();
      }
      getWeekInfo() {
        return { firstDay: /^(US|CA|JP|IL|BR|MX)$/.test(this.maximize().region) ? 7 : 1, weekend: [6, 7], minimalDays: 1 };
      }
      get weekInfo() {
        return this.getWeekInfo();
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
  const named = (names) => {
    for (const name of names) {
      if (!Symbol[name]) Object.defineProperty(Symbol, name, { value: Symbol("Symbol." + name) });
    }
  };
  named(["match", "matchAll", "replace", "search", "split", "dispose", "asyncDispose"]);
  function Iterator() {
    if (new.target === undefined || new.target === Iterator) throw new TypeError("Iterator is not a constructor");
  }
  Iterator.prototype = iterators;
  hide(Iterator, {
    from(source) {
      if (source instanceof Iterator) return source;
      const walk = typeof source[Symbol.iterator] === "function" ? source[Symbol.iterator]() : source;
      if (walk instanceof Iterator) return walk;
      return (function* () {
        for (let step = walk.next(); !step.done; step = walk.next()) yield step.value;
      })();
    },
  });
  hide(iterators, {
    constructor: Iterator,
    [Symbol.toStringTag]: "Iterator",
  });
  class DisposableStack {
    #tasks = [];
    disposed = false;
    use(value) {
      if (value) this.#tasks.push(() => value[Symbol.dispose]());
      return value;
    }
    adopt(value, f) {
      this.#tasks.push(() => f(value));
      return value;
    }
    defer(f) {
      this.#tasks.push(f);
    }
    dispose() {
      this.disposed = true;
      while (this.#tasks.length) this.#tasks.pop()();
    }
    [Symbol.dispose]() {
      this.dispose();
    }
  }
  hide(globalThis, { Iterator, DisposableStack });
  hide(Error, {
    isError(value) {
      if (Object(value) !== value) return false;
      const kind = Object.prototype.toString.call(value);
      return kind === "[object Error]" || kind === "[object DOMException]";
    },
  });
  hide(Proxy, {
    revocable(target, handler) {
      const own = {};
      let isRevoked = false;
      for (const name of Object.getOwnPropertyNames(Reflect)) {
        own[name] = (...args) => {
          if (isRevoked) throw new TypeError("The proxy has been revoked");
          return typeof handler[name] === "function" ? handler[name](...args) : Reflect[name](...args);
        };
      }
      return { proxy: new Proxy(target, own), revoke: () => void (isRevoked = true) };
    },
  });
  hide(Array, {
    async fromAsync(source, f = (v) => v) {
      const out = [];
      if (source[Symbol.asyncIterator] || source[Symbol.iterator]) for await (const v of source) out.push(await f(v, out.length));
      else for (let i = 0; i < source.length; i++) out.push(await f(await source[i], i));
      return out;
    },
  });
  hide(RegExp, {
    escape(text) {
      return text.replace(/[\^$\\.*+?()[\]{}|\/]/g, "\\$&").replace(/^[0-9a-zA-Z]|[-,=<>#&!%:;@~'`"\s]/g, (c) => "\\x" + c.charCodeAt(0).toString(16).padStart(2, "0"));
    },
  });
  hide(Set.prototype, {
    symmetricDifference(other) {
      const out = new Set(this);
      for (const v of keysOf(other)) {
        if (this.has(v)) out.delete(v);
        else out.add(v);
      }
      return out;
    },
  });
  hide(Map.prototype, {
    getOrInsert(key, value) {
      if (!this.has(key)) this.set(key, value);
      return this.get(key);
    },
    getOrInsertComputed(key, f) {
      if (!this.has(key)) this.set(key, f(key));
      return this.get(key);
    },
  });
  const lonely = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/;
  hide(String.prototype, {
    trimLeft: String.prototype.trimStart,
    trimRight: String.prototype.trimEnd,
    isWellFormed() {
      return !lonely.test(this);
    },
    toWellFormed() {
      if (this == null) throw new TypeError("String.prototype.toWellFormed called on null or undefined");
      return String(this).replace(new RegExp(lonely, "g"), "\ufffd");
    },
  });
  const accessor = (object, key, side) => {
    for (let at = object; at; at = Object.getPrototypeOf(at)) {
      const found = Object.getOwnPropertyDescriptor(at, key);
      if (found) return found[side];
    }
  };
  hide(Object.prototype, {
    __lookupGetter__(key) {
      if (this == null) throw new TypeError("Cannot convert undefined or null to object");
      return accessor(this, key, "get");
    },
    __lookupSetter__(key) {
      if (this == null) throw new TypeError("Cannot convert undefined or null to object");
      return accessor(this, key, "set");
    },
  });
  hide(typed, {
    toReversed() {
      return this.slice().reverse();
    },
    toSorted(compare) {
      return this.slice().sort(compare);
    },
    with(at, value) {
      const copy = this.slice();
      copy[at < 0 ? at + this.length : at] = value;
      return copy;
    },
  });
  hide(Uint8Array.prototype, {
    toHex() {
      return Array.from(this, (v) => v.toString(16).padStart(2, "0")).join("");
    },
  });
  hide(Uint8Array, {
    fromHex(text) {
      if (text.length % 2 || /[^0-9a-f]/i.test(text)) throw new SyntaxError("Invalid hex string");
      return Uint8Array.from(text.match(/../g) || [], (pair) => parseInt(pair, 16));
    },
  });
  const isTyped = ArrayBuffer.isView;
  hide(ArrayBuffer, {
    isView(value) {
      return isTyped(value) || value instanceof DataView;
    },
  });
  hide(ArrayBuffer.prototype, {
    transfer(length = this.byteLength) {
      const next = new Uint8Array(length);
      next.set(new Uint8Array(this, 0, Math.min(length, this.byteLength)));
      return next.buffer;
    },
  });
  delete globalThis["\0hide"];
  delete globalThis["\0iterator"];
  delete globalThis["\0typed"];
  return hide;
})();
