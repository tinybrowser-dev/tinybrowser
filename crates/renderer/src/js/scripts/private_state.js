(function() {
  'use strict';
  const WeakMapConstructor = WeakMap;
  const apply = Reflect.apply;
  const get = WeakMap.prototype.get;
  const set = WeakMap.prototype.set;
  const has = WeakMap.prototype.has;
  const remove = WeakMap.prototype.delete;
  const create = Object.create;
  const freeze = Object.freeze;
  const Uint8ArrayConstructor = Uint8Array;
  const named = create(null);
  function slots(name) {
    if (name !== undefined && named[name] !== undefined) return named[name];
    const map = new WeakMapConstructor();
    const table = create(null);
    table.get = key => apply(get, map, [key]);
    table.set = (key, value) => { apply(set, map, [key, value]); };
    table.has = key => apply(has, map, [key]);
    table.delete = key => apply(remove, map, [key]);
    table.add = key => { apply(set, map, [key, true]); };
    freeze(table);
    if (name !== undefined) named[name] = table;
    return table;
  }
  let events = null;
  // https://dom.spec.whatwg.org/#interface-event
  slots.event = (name, scriptValues) => {
    const known = named[name] !== undefined;
    const table = slots(name);
    if (!known) {
      const values = create(null);
      if (scriptValues !== undefined) values[scriptValues] = true;
      events = freeze({ __proto__: null, slots: table, scriptValues: freeze(values), next: events });
    }
    return table;
  };
  slots.events = () => events;
  slots.bytes = source => new Uint8ArrayConstructor(source);
  return freeze(slots);
})()
