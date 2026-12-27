use super::Methods;
use crate::heap::{HIDDEN, Key, Kind, PromiseState, Reaction, Table, Walk};
use crate::value::{Obj, Value};
use crate::vm::{Call, Host, Native, Outcome, Resume, Vm};

fn table<'a, H: Host>(vm: &'a mut Vm<H>, call: &Call) -> Outcome<&'a mut Table> {
    let target = call
        .this
        .object()
        .filter(|o| matches!(vm.heap.get(*o).kind, Kind::Map(_) | Kind::Set(_)));
    let Some(target) = target else {
        return vm.type_error("Method called on an incompatible receiver");
    };
    match &mut vm.heap.get_mut(target).kind {
        Kind::Map(table) | Kind::Set(table) => Ok(table),
        _ => Err(Value::Undefined),
    }
}

fn walker<H: Host>(vm: &mut Vm<H>, call: &Call, walk: Walk) -> Outcome {
    table(vm, call)?;
    let source = call.this.object().unwrap_or(call.callee);
    Ok(vm.heap.alloc(vm.protos.walker, Kind::TableWalk(source, 0, walk)).into())
}

fn make<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, default: Option<Obj>, is_map: bool) -> Outcome {
    if call.new_target.is_none() {
        return vm.type_error("Constructor requires 'new'");
    }
    let proto = vm.proto_from(host, call, default)?;
    let kind = if is_map {
        Kind::Map(Box::default())
    } else {
        Kind::Set(Box::default())
    };
    let made = vm.heap.alloc(proto, kind);
    let source = vm.arg(call, 0);
    if source.is_nullish() {
        return Ok(made.into());
    }
    let mut entries = Vec::new();
    vm.iterate(host, &source, |vm, host, item| {
        entries.push(match is_map {
            true => (vm.get(host, &item, Key::Index(0))?, vm.get(host, &item, Key::Index(1))?),
            false => (item.clone(), item),
        });
        Ok(())
    })?;
    if let Kind::Map(table) | Kind::Set(table) = &mut vm.heap.get_mut(made).kind {
        entries.into_iter().for_each(|(key, value)| table.set(key, value));
    }
    Ok(made.into())
}

fn install_tables<H: Host>(vm: &mut Vm<H>) {
    let shared: &Methods<H> = &[
        ("has", 1, |vm, _, call| {
            let key = vm.arg(&call, 0);
            Ok(table(vm, &call)?.has(&key).into())
        }),
        ("delete", 1, |vm, _, call| {
            let key = vm.arg(&call, 0);
            Ok(table(vm, &call)?.remove(&key).into())
        }),
    ];
    let walks: &Methods<H> = &[
        ("clear", 0, |vm, _, call| {
            table(vm, &call)?.clear();
            Ok(Value::Undefined)
        }),
        ("keys", 0, |vm, _, call| walker(vm, &call, Walk::Keys)),
        ("values", 0, |vm, _, call| walker(vm, &call, Walk::Values)),
        ("entries", 0, |vm, _, call| walker(vm, &call, Walk::Entries)),
    ];
    let maps: &Methods<H> = &[
        ("get", 1, |vm, _, call| {
            let key = vm.arg(&call, 0);
            Ok(table(vm, &call)?.get(&key).cloned().unwrap_or_default())
        }),
        ("set", 2, |vm, _, call| {
            let (key, value) = (vm.arg(&call, 0), vm.arg(&call, 1));
            table(vm, &call)?.set(key, value);
            Ok(call.this)
        }),
    ];
    let sets: &Methods<H> = &[("add", 1, |vm, _, call| {
        let key = vm.arg(&call, 0);
        let table = table(vm, &call)?;
        if !table.has(&key) {
            table.set(key.clone(), key);
        }
        Ok(call.this)
    })];
    let kinds: [(&str, Native<H>, bool, bool); 4] = [
        (
            "Map",
            |vm, host, call| make(vm, host, &call, vm.protos.map, true),
            true,
            true,
        ),
        (
            "Set",
            |vm, host, call| make(vm, host, &call, vm.protos.set, false),
            false,
            true,
        ),
        (
            "WeakMap",
            |vm, host, call| make(vm, host, &call, vm.protos.weak_map, true),
            true,
            false,
        ),
        (
            "WeakSet",
            |vm, host, call| make(vm, host, &call, vm.protos.weak_set, false),
            false,
            false,
        ),
    ];
    for (name, native, is_map, is_strong) in kinds {
        let proto = vm.plain_proto();
        vm.methods(proto, shared);
        vm.methods(proto, if is_map { maps } else { sets });
        if is_strong {
            vm.methods(proto, walks);
            vm.getter(proto, "size", |vm, _, call| Ok(table(vm, &call)?.len().into()), None);
            let walk = vm.heap.named(if is_map { "entries" } else { "values" });
            if let Some((walk, _)) = vm.get_own(proto, walk) {
                vm.heap.define(proto, Key::Symbol(vm.symbols.iterator), walk, HIDDEN);
            }
        }
        let tag = Key::Symbol(vm.symbols.to_string_tag);
        vm.heap.define(proto, tag, name.into(), HIDDEN);
        vm.class(name, 0, native, proto);
        match name {
            "Map" => vm.protos.map = Some(proto),
            "Set" => vm.protos.set = Some(proto),
            "WeakMap" => vm.protos.weak_map = Some(proto),
            _ => vm.protos.weak_set = Some(proto),
        }
    }
}

fn install_iterators<H: Host>(vm: &mut Vm<H>) {
    let base = vm.plain_proto();
    vm.symbol_method(base, vm.symbols.iterator, "[Symbol.iterator]", |_, _, call| {
        Ok(call.this)
    });
    vm.set_global("\0iterator", base.into());
    let walker = vm.heap.alloc(Some(base), Kind::Plain);
    vm.method(walker, "next", 0, |vm, host, call| {
        let Value::Object(this) = call.this else {
            return vm.type_error("next method called on an incompatible receiver");
        };
        let step = vm.step_walker(host, this)?;
        Ok(vm.step_result(step))
    });
    vm.protos.walker = Some(walker);
    let generator = vm.heap.alloc(Some(base), Kind::Plain);
    fn resume<H: Host>(vm: &mut Vm<H>, host: &mut H, call: &Call, with: fn(Value) -> Resume) -> Outcome {
        let value = vm.arg(call, 0);
        match call.this.object() {
            Some(generator) => vm.resume_generator(host, generator, with(value)),
            None => vm.type_error("next method called on an incompatible receiver"),
        }
    }
    let methods: &Methods<H> = &[
        ("next", 1, |vm, host, call| resume(vm, host, &call, Resume::Next)),
        ("throw", 1, |vm, host, call| resume(vm, host, &call, Resume::Throw)),
        ("return", 1, |vm, host, call| resume(vm, host, &call, Resume::Return)),
    ];
    vm.methods(generator, methods);
    let tag = Key::Symbol(vm.symbols.to_string_tag);
    vm.heap.define(generator, tag, "Generator".into(), HIDDEN);
    vm.protos.generator = Some(generator);
    let async_generator = vm.plain_proto();
    vm.heap.define(async_generator, tag, "AsyncGenerator".into(), HIDDEN);
    vm.set_global("\0asyncGenerators", async_generator.into());
    vm.protos.async_generator = Some(async_generator);
    let resume = vm.native("", 3, |vm, host, call| {
        let (value, mode) = (vm.arg(&call, 2), vm.arg(&call, 1));
        let Value::Object(inner) = vm.arg(&call, 0) else {
            return vm.type_error("next method called on an incompatible receiver");
        };
        let mode = vm.to_text(host, &mode)?;
        let with = match () {
            () if mode.is("throw") => Resume::Throw(value),
            () if mode.is("return") => Resume::Return(value),
            () => Resume::Next(value),
        };
        vm.resume_async_generator(host, inner, with)
    });
    vm.set_global("\0resume", resume.into());
}

fn install_promise<H: Host>(vm: &mut Vm<H>) {
    let proto = vm.plain_proto();
    vm.protos.promise = Some(proto);
    vm.method(proto, "then", 2, |vm, _, call| {
        let Some(this) = call
            .this
            .object()
            .filter(|o| matches!(vm.heap.get(*o).kind, Kind::Promise(_)))
        else {
            return vm.type_error("Promise.prototype.then called on an incompatible receiver");
        };
        let result = vm.promise();
        let own = vm.heap.get(this).proto;
        if own != vm.protos.promise {
            vm.heap.set_proto(result, own);
        }
        let reaction = Reaction {
            on_value: vm.arg(&call, 0),
            on_error: vm.arg(&call, 1),
            result: Some(result),
            waiting: None,
        };
        vm.subscribe(this, reaction);
        Ok(result.into())
    });
    let tag = Key::Symbol(vm.symbols.to_string_tag);
    vm.heap.define(proto, tag, "Promise".into(), HIDDEN);
    let class = vm.class(
        "Promise",
        1,
        |vm, host, call| {
            let executor = vm.arg(&call, 0);
            if call.new_target.is_none() || !vm.is_callable(&executor) {
                return vm.type_error("Promise resolver is not a function");
            }
            let promise = vm.promise();
            let proto = vm.proto_from(host, &call, vm.protos.promise)?;
            if proto != vm.protos.promise {
                vm.heap.set_proto(promise, proto);
            }
            let (resolve, reject) = vm.resolvers(promise);
            if let Err(error) = vm.call(host, &executor, Value::Undefined, &[resolve, reject]) {
                vm.settle(promise, error, true);
            }
            Ok(promise.into())
        },
        proto,
    );
    let methods: &Methods<H> = &[
        ("resolve", 1, |vm, host, call| {
            let value = vm.arg(&call, 0);
            Ok(vm.promise_of(host, value).into())
        }),
        ("reject", 1, |vm, _, call| {
            let promise = vm.promise();
            let error = vm.arg(&call, 0);
            vm.settle(promise, error, true);
            Ok(promise.into())
        }),
    ];
    vm.methods(class, methods);
    let queue = vm.native("queueMicrotask", 1, |vm, _, call| {
        let callback = vm.arg(&call, 0);
        if !vm.is_callable(&callback) {
            return vm.type_error("The callback is not a function");
        }
        vm.enqueue(callback);
        Ok(Value::Undefined)
    });
    vm.set_global("queueMicrotask", queue.into());
}

impl<H: Host> Vm<H> {
    pub fn settled(&self, promise: Obj) -> Option<Result<Value, Value>> {
        match &self.heap.get(promise).kind {
            Kind::Promise(state) => match &**state {
                PromiseState::Pending(_) => None,
                PromiseState::Fulfilled(value) => Some(Ok(value.clone())),
                PromiseState::Rejected(error) => Some(Err(error.clone())),
            },
            _ => None,
        }
    }
}

pub fn install<H: Host>(vm: &mut Vm<H>) {
    install_iterators(vm);
    install_tables(vm);
    install_promise(vm);
}
