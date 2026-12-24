//! `Cx` work under the `tokio` feature: tokio's timers, `tokio::spawn` and
//! the app's own runtime, alongside the app clock and cancellation.
#![cfg(feature = "tokio")]

use std::time::Duration;

use rndr_kit::{view, Cx, Harness, UiConsumer, View};

#[derive(Default)]
struct Fetch {
    got: Vec<String>,
    done: bool,
}

#[derive(Clone)]
enum Act {
    Task,
    Stream,
    Workers,
    Slow,
    Fast,
    Got(String),
    Done,
}

impl UiConsumer for Fetch {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        let count = self.got.len();
        Column {
            task: Button("Task", on_press = Act::Task),
            stream: Button("Stream", on_press = Act::Stream),
            workers: Button("Workers", on_press = Act::Workers),
            slow: Button("Slow", on_press = Act::Slow),
            fast: Button("Fast", on_press = Act::Fast),
            count: Text("{count} got"),
        }
    }

    fn handle(&mut self, action: Act, cx: &mut Cx<Self>) {
        match action {
            Act::Task => {
                cx.spawn(async {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    let answer = tokio::spawn(async { 41 }).await.unwrap() + 1;
                    Act::Got(answer.to_string())
                });
            }
            Act::Stream => {
                cx.stream(|sink| async move {
                    for n in 0..200 {
                        if n % 50 == 0 {
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                        // The app clock still works beside tokio's.
                        if n == 100 {
                            rndr_core::sleep(Duration::from_millis(32)).await;
                        }
                        if sink.send(Act::Got(n.to_string())).await.is_err() {
                            return;
                        }
                    }
                    let _ = sink.send(Act::Done).await;
                });
            }
            Act::Workers => {
                cx.spawn(async {
                    let workers = tokio::runtime::Handle::current().metrics().num_workers();
                    Act::Got(workers.to_string())
                });
            }
            Act::Slow => {
                cx.spawn(async {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    Act::Got("slow".into())
                })
                .key("fetch");
            }
            Act::Fast => {
                cx.spawn(async { Act::Got("fast".into()) }).key("fetch");
            }
            Act::Got(text) => self.got.push(text),
            Act::Done => self.done = true,
        }
    }
}

#[test]
fn tokio_timers_and_spawn_work_in_a_task() {
    let mut ui = Harness::new(Fetch::default());
    ui.run("press task\nsettle\nexpect count 1 got").unwrap();
    assert_eq!(ui.screen().got, ["42"]);
}

#[test]
fn a_stream_mixes_tokio_timers_the_app_clock_and_backpressure() {
    let mut ui = Harness::new(Fetch::default());
    ui.run("press stream\nsettle").unwrap();
    let want: Vec<String> = (0..200).map(|n| n.to_string()).collect();
    assert_eq!(ui.screen().got, want);
    assert!(ui.screen().done);
}

#[test]
fn a_replaced_task_waiting_on_tokio_is_dropped() {
    let mut ui = Harness::new(Fetch::default());
    ui.run("press slow\npress fast\nsettle").unwrap();
    assert_eq!(ui.screen().got, ["fast"]);
    assert_eq!(ui.pending(), 0);
}

#[test]
fn the_apps_own_runtime_is_used_when_it_has_workers() {
    let app = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .enable_all()
        .build()
        .unwrap();
    let got = app.block_on(async {
        let mut ui = Harness::new(Fetch::default());
        ui.run("press workers\nsettle").unwrap();
        ui.screen().got.clone()
    });
    assert_eq!(got, ["3"]);
}

#[test]
fn a_current_thread_runtime_is_passed_over_for_the_kits_own() {
    // The app's thread runs the UI, so a current-thread runtime there would
    // never drive the task's timer.
    let app = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let got = app.block_on(async {
        let mut ui = Harness::new(Fetch::default());
        ui.run("press workers\npress task\nsettle").unwrap();
        ui.screen().got.clone()
    });
    assert_eq!(got, ["2", "42"]);
}
