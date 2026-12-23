use serde_json::json;

use crate::fixture::{evaluate, open_page};

// https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
#[test]
fn every_shared_worker_that_cannot_load_fires_an_error() {
    let (_fixture, mut client, session) = open_page("tinybrowser-shared-worker", "about:blank");
    assert_eq!(
        evaluate(
            &mut client,
            &session,
            "(async () => {
              let fired = 0;
              const failed = Array.from({ length: 160 }, (_, index) => new Promise(resolve => {
                const worker = new SharedWorker(`data:text/javascript,{%23${index}`);
                worker.onerror = () => { fired++; resolve(); };
              }));
              const late = new Promise(resolve => setTimeout(resolve, 5000));
              await Promise.race([Promise.all(failed), late]);
              return fired;
            })()",
        ),
        json!(160),
    );
}
