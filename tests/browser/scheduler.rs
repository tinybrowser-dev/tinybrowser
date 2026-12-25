// https://wicg.github.io/scheduling-apis/

use serde_json::json;

use crate::fixture::{evaluate, open_page};

// https://wicg.github.io/scheduling-apis/#sec-scheduler-alg-select-next-task
#[test]
fn tasks_run_by_priority_and_continuations_run_first() {
    let (_fixture, mut client, session) = open_page("tinybrowser-scheduler", "about:blank");
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => {
              const order = [];
              const post = (name, options) => scheduler.postTask(() => order.push(name), options);
              const controller = new TaskController({ priority: 'background' });
              await Promise.all([
                post('background', { priority: 'background' }),
                post('raised', { signal: controller.signal }),
                scheduler.postTask(async () => {
                  order.push('visible');
                  await scheduler.yield();
                  order.push('continuation');
                }),
                post('visible 2'),
                post('blocking', { priority: 'user-blocking' }),
                controller.setPriority('user-blocking'),
              ]);
              return order;
            })()",
        ),
        json!([
            "raised",
            "blocking",
            "visible",
            "continuation",
            "visible 2",
            "background"
        ]),
    );
}

// https://wicg.github.io/scheduling-apis/#dom-scheduler-posttask
#[test]
fn an_aborted_task_never_runs_and_rejects_with_the_reason() {
    let (_fixture, mut client, session) = open_page("tinybrowser-scheduler-abort", "about:blank");
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => {
              let ran = false;
              const controller = new TaskController();
              const task = scheduler.postTask(() => { ran = true; }, { signal: controller.signal, delay: 5 });
              controller.abort('stopped');
              const reason = await task.catch(reason => reason);
              await scheduler.postTask(() => {}, { delay: 20 });
              const frame = document.body.appendChild(document.createElement('iframe'));
              const detached = frame.contentWindow.scheduler;
              frame.remove();
              const refused = await detached.postTask(() => {}).catch(error => error.name);
              return [reason, ran, refused];
            })()",
        ),
        json!(["stopped", false, "NotSupportedError"]),
    );
}
