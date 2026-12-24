import {
  __tbBrand, __tbDefineEnumerableMembers, __tbDefineInterface,
  __tbDefineReplaceableGlobalAttribute, __tbHasBrand, __tbIDLDictionary, __tbIDLEnum,
  __tbIDLSequence, __tbIDLUnsignedLongLong,
} from '../bindings.js';
import {
  Promise, Symbol, TypeError, __tbApply, __tbDefineProperty, __tbObjectCreate, __tbPrivateMap,
  __tbPrivateSet,
} from '../primordials.js';
import { __tbDOMException, __tbEventConstructor } from './constructors.js';
import { __tbSetTimeout } from './timers.js';

// https://wicg.github.io/scheduling-apis/
{
  const abort = host.__tbAbort;
  const schedulers = host.slots('tinybrowser.Scheduler');
  const taskSignals = host.slots('tinybrowser.TaskSignal');
  const changeEvents = host.slots('tinybrowser.TaskPriorityChangeEvent');

  // https://wicg.github.io/scheduling-apis/#enumdef-taskpriority
  const PRIORITIES = ['user-blocking', 'user-visible', 'background'];
  const toPriority = value => __tbIDLEnum(value, PRIORITIES);
  // https://wicg.github.io/scheduling-apis/#scheduler-task-queue-effective-priority
  const TASK_RANKS = { __proto__: null, background: 0, 'user-visible': 2, 'user-blocking': 4 };
  const rankOf = task => TASK_RANKS[task.source.priority] + (task.continuation ? 1 : 0);

  const prioritySource = (priority, dependent) => ({
    priority,
    dependent,
    changing: false,
    source: null,
    dependents: new __tbPrivateSet(),
    algorithms: new __tbPrivateSet(),
    onprioritychange: null,
  });
  // https://wicg.github.io/scheduling-apis/#tasksignal-has-fixed-priority
  const hasFixedPriority = source => source.dependent && source.source === null;
  // https://wicg.github.io/scheduling-apis/#create-a-fixed-priority-unabortable-task-signal — script never sees this signal, so its priority is enough.
  const FIXED_PRIORITIES = {
    __proto__: null,
    'user-blocking': prioritySource('user-blocking', true),
    'user-visible': prioritySource('user-visible', true),
    background: prioritySource('background', true),
  };

  class TaskPriorityChangeEvent extends __tbEventConstructor {
    constructor(type, init) {
      if (arguments.length < 2) {
        throw new TypeError('TaskPriorityChangeEvent: insufficient arguments');
      }
      const { previousPriority } = __tbIDLDictionary(init, [['previousPriority', toPriority, true]]);
      super(type, init);
      changeEvents.set(this, previousPriority);
    }
    get previousPriority() { return __tbBrand(this, changeEvents); }
  }

  // https://wicg.github.io/scheduling-apis/#tasksignal-signal-priority-change
  const signalPriorityChange = (signal, priority) => {
    const state = taskSignals.get(signal);
    if (state.changing) {
      throw new __tbDOMException('The priority is already changing', 'NotAllowedError');
    }
    if (state.priority === priority) return;
    state.changing = true;
    const previousPriority = state.priority;
    state.priority = priority;
    for (const algorithm of state.algorithms) algorithm();
    host.__tbDispatchTargetTrusted(
      signal, new TaskPriorityChangeEvent('prioritychange', { __proto__: null, previousPriority }),
    );
    for (const dependent of state.dependents) signalPriorityChange(dependent, priority);
    state.changing = false;
  };

  const toSignalPriority = value =>
    (__tbHasBrand(value, taskSignals) ? value : toPriority(value));

  class TaskSignal extends abort.AbortSignal {
    // https://wicg.github.io/scheduling-apis/#create-a-dependent-task-signal
    static any(signals, init) {
      const sources = __tbIDLSequence(signals, abort.toSignal);
      const { priority = 'user-visible' } = __tbIDLDictionary(init, [['priority', toSignalPriority]]);
      const result = abort.createDependent(TaskSignal, sources);
      if (typeof priority === 'string') {
        taskSignals.set(result, prioritySource(priority, true));
        return result;
      }
      const followed = taskSignals.get(priority);
      const state = prioritySource(followed.priority, true);
      taskSignals.set(result, state);
      if (!hasFixedPriority(followed)) {
        state.source = followed.dependent ? followed.source : priority;
        taskSignals.get(state.source).dependents.add(result);
      }
      return result;
    }
    get priority() { return __tbBrand(this, taskSignals).priority; }
    // https://wicg.github.io/scheduling-apis/#dom-tasksignal-onprioritychange
    get onprioritychange() { return __tbBrand(this, taskSignals).onprioritychange; }
    set onprioritychange(value) {
      __tbBrand(this, taskSignals).onprioritychange =
        typeof value === 'object' || typeof value === 'function' ? value : null;
    }
  }

  // https://wicg.github.io/scheduling-apis/#sec-task-controller
  class TaskController extends abort.AbortController {
    constructor(init) {
      const { priority = 'user-visible' } = __tbIDLDictionary(init, [['priority', toPriority]]);
      super();
      const signal = abort.create(TaskSignal);
      taskSignals.set(signal, prioritySource(priority, false));
      abort.setSignal(this, signal);
    }
    setPriority(priority) {
      const signal = abort.signalOf(this);
      if (!__tbHasBrand(signal, taskSignals)) throw new TypeError('Illegal invocation');
      if (arguments.length === 0) {
        throw new TypeError('TaskController.setPriority: insufficient arguments');
      }
      signalPriorityChange(signal, toPriority(priority));
    }
  }

  const tasks = new __tbPrivateMap();
  host.__tbRunSchedulerTask = id => {
    const run = tasks.get(id);
    tasks.delete(id);
    run();
  };

  // https://wicg.github.io/scheduling-apis/#create-a-task-handle
  const createTask = (source, continuation, signal, reject) => {
    const task = { id: null, source, continuation };
    const prioritize = () => host.__tbPrioritizeSchedulerTask(task.id, rankOf(task));
    const abortSteps = () => {
      reject(abort.stateOf(signal).reason);
      if (task.id === null) return;
      host.__tbRemoveSchedulerTask(task.id);
      tasks.delete(task.id);
      source.algorithms.delete(prioritize);
    };
    if (signal !== null) abort.addAlgorithm(signal, abortSteps);
    // https://wicg.github.io/scheduling-apis/#schedule-a-task-to-invoke-an-algorithm
    task.queue = steps => {
      task.id = host.__tbQueueSchedulerTask(rankOf(task));
      if (!hasFixedPriority(source)) source.algorithms.add(prioritize);
      tasks.set(task.id, () => {
        source.algorithms.delete(prioritize);
        steps();
        if (signal !== null) abort.removeAlgorithm(signal, abortSteps);
      });
    };
    return task;
  };

  const POST_TASK_OPTIONS = [
    ['delay', __tbIDLUnsignedLongLong],
    ['priority', toPriority],
    ['signal', abort.toSignal],
  ];
  const LONGEST_TIMEOUT = 2 ** 31 - 1;

  // https://github.com/web-platform-tests/wpt/blob/master/scheduler/tentative/yield/yield-then-detach.html — the spec leaves the scheduler of a detached window undefined; Chromium rejects.
  const requireActiveDocument = () => {
    if (host.__tbIsWorker !== true && !host.__tbFullyActive()) {
      throw new __tbDOMException('The window is detached', 'NotSupportedError');
    }
  };

  class Scheduler {
    constructor() {
      throw new TypeError('Illegal constructor');
    }
    // https://wicg.github.io/scheduling-apis/#schedule-a-posttask-task
    postTask(callback, options) {
      return new Promise((resolve, reject) => {
        __tbBrand(this, schedulers);
        requireActiveDocument();
        if (typeof callback !== 'function') throw new TypeError('The callback is not a function');
        const { delay = 0, priority, signal = null } = __tbIDLDictionary(options, POST_TASK_OPTIONS);
        if (signal !== null && abort.stateOf(signal).aborted) {
          reject(abort.stateOf(signal).reason);
          return;
        }
        let source;
        if (priority !== undefined) source = FIXED_PRIORITIES[priority];
        else if (signal !== null && taskSignals.has(signal)) source = taskSignals.get(signal);
        else source = FIXED_PRIORITIES['user-visible'];
        const state = { __proto__: null, scheduler: this, signal, source };
        const task = createTask(source, false, signal, reject);
        const queue = () => task.queue(() => {
          host.__tbSetJobState(state);
          try {
            resolve(__tbApply(callback, undefined, []));
          } catch (error) {
            reject(error);
          }
        });
        if (delay === 0) {
          queue();
          return;
        }
        __tbSetTimeout(() => {
          if (signal === null || !abort.stateOf(signal).aborted) queue();
        }, delay < LONGEST_TIMEOUT ? delay : LONGEST_TIMEOUT);
      });
    }
    // https://wicg.github.io/scheduling-apis/#schedule-a-yield-continuation
    yield() {
      return new Promise((resolve, reject) => {
        __tbBrand(this, schedulers);
        requireActiveDocument();
        const state = host.__tbJobState();
        const inherited = state !== undefined && state.scheduler === this ? state : null;
        const signal = inherited === null ? null : inherited.signal;
        if (signal !== null && abort.stateOf(signal).aborted) {
          reject(abort.stateOf(signal).reason);
          return;
        }
        const source = inherited === null ? FIXED_PRIORITIES['user-visible'] : inherited.source;
        createTask(source, true, signal, reject).queue(resolve);
      });
    }
  }

  const interfaces = [
    ['Scheduler', Scheduler], ['TaskPriorityChangeEvent', TaskPriorityChangeEvent],
    ['TaskSignal', TaskSignal], ['TaskController', TaskController],
  ];
  for (let index = 0; index < interfaces.length; index++) {
    const [name, constructor] = interfaces[index];
    __tbDefineEnumerableMembers(constructor.prototype);
    __tbDefineProperty(constructor.prototype, Symbol.toStringTag, {
      __proto__: null, value: name, configurable: true,
    });
  }
  __tbDefineProperty(TaskSignal, 'any', { __proto__: null, enumerable: true });
  __tbDefineInterface('Scheduler', Scheduler);
  __tbDefineInterface('TaskPriorityChangeEvent', TaskPriorityChangeEvent);
  __tbDefineInterface('TaskSignal', TaskSignal);
  __tbDefineInterface('TaskController', TaskController);

  const scheduler = __tbObjectCreate(Scheduler.prototype);
  schedulers.set(scheduler, true);
  // https://wicg.github.io/scheduling-apis/#dom-windoworworkerglobalscope-scheduler
  __tbDefineReplaceableGlobalAttribute('scheduler', () => scheduler);
}
