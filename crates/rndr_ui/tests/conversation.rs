//! Conversation threads.
use rndr_core::*;
use rndr_ui::*;

fn says(id: u64, own: bool, text: &str, at: i64) -> ConversationMessage {
    ConversationMessage {
        id,
        own,
        sender: if own { "You" } else { "Ana" }.into(),
        text: text.into(),
        at,
        day: if at < 10_000 { "Yesterday" } else { "Today" }.into(),
        time: format!("t{id}"),
    }
}
fn setup() -> (Sim, Entity) {
    let mut sim = Sim::new();
    sim.app.add_plugin(UiPlugin);
    sim.world().insert_resource(Viewport::new(600., 300.));
    let host = sim.world().spawn((Layout {
        width: Size::Fill,
        height: Size::Fill,
        ..Layout::column()
    },));
    (sim, host)
}
fn mount(sim: &mut Sim, host: Entity, m: &[ConversationMessage]) -> ConversationHandle {
    let props = ConversationProps::new("Ana");
    let h = Conversation::mount(sim.world(), host, UiId(1), props, m).unwrap();
    for _ in 0..3 {
        sim.update();
    }
    h
}
fn rect(sim: &Sim, e: Entity) -> Rect {
    *sim.app.world().get::<Rect>(e).unwrap()
}
fn bubble(sim: &Sim, h: ConversationHandle, id: u64) -> Rect {
    rect(sim, h.bubble(sim.app.world(), id).unwrap().unwrap())
}
fn shown(sim: &Sim, text: &str) -> usize {
    let w = sim.app.world();
    let hit = |e: &Entity| w.get::<Label>(*e).unwrap().text == text && !w.has::<Hidden>(*e);
    w.entities_with::<Label>().into_iter().filter(hit).count()
}
fn long(n: u64) -> Vec<ConversationMessage> {
    (1..=n)
        .map(|i| says(i, false, "Hello", 10_000 + i as i64))
        .collect()
}
fn scroll(sim: &mut Sim, h: ConversationHandle, y: f32) {
    sim.world().get_mut::<Scroll>(h.thread).unwrap().offset[1] = y;
    sim.update();
    sim.update();
}

#[test]
fn bubbles_fit_their_text_and_sit_on_their_side() {
    let (mut sim, host) = setup();
    let wordy = "word ".repeat(80);
    let m = [
        says(1, false, "Hi", 1),
        says(2, true, "Hello there", 2),
        says(3, false, &wordy, 3),
    ];
    let h = mount(&mut sim, host, &m);
    let (hi, hello, wordy) = (bubble(&sim, h, 1), bubble(&sim, h, 2), bubble(&sim, h, 3));
    let lane = rect(&sim, h.thread);
    assert!(hi.w < 80.0 && hi.x < lane.x + 20.0);
    assert!(hello.w > hi.w && (hello.x + hello.w) > lane.x + lane.w - 20.0);
    assert!(wordy.w < lane.w * 0.8 && wordy.h > 3.0 * hi.h, "{wordy:?}");
    assert!(hello.y >= hi.y + hi.h && wordy.y >= hello.y + hello.h);
}

#[test]
fn runs_share_a_time_and_days_get_one_heading() {
    let (mut sim, host) = setup();
    let m = [
        says(1, false, "a", 0),
        says(2, false, "b", 60),
        says(3, false, "c", 2000),
        says(4, false, "d", 10_000),
    ];
    mount(&mut sim, host, &m);
    assert_eq!((shown(&sim, "Yesterday"), shown(&sim, "Today")), (1, 1));
    assert_eq!((shown(&sim, "t1"), shown(&sim, "t2")), (0, 1));
    assert_eq!((shown(&sim, "t3"), shown(&sim, "t4")), (1, 1));
}

#[test]
fn it_stays_at_the_newest_message_until_the_reader_scrolls_up() {
    let (mut sim, host) = setup();
    let h = mount(&mut sim, host, &long(30));
    let port = rect(&sim, h.thread);
    let seen = |sim: &Sim, id| {
        let b = bubble(sim, h, id);
        b.y >= port.y && b.y + b.h <= port.y + port.h
    };
    assert!(seen(&sim, 30));
    mount(&mut sim, host, &long(31));
    assert!(seen(&sim, 31));
    scroll(&mut sim, h, -100.0);
    mount(&mut sim, host, &long(32));
    assert!(!seen(&sim, 32));
    assert_eq!(
        sim.world().get::<Scroll>(h.thread).unwrap().offset[1],
        -100.0
    );
    h.show_latest(sim.world()).unwrap();
    sim.update();
    sim.update();
    assert!(seen(&sim, 32));
    // Writing something shows it, wherever the reader was.
    scroll(&mut sim, h, -100.0);
    let mut m = long(32);
    m.push(says(40, true, "Mine", 10_100));
    mount(&mut sim, host, &m);
    assert!(seen(&sim, 40));
}

#[test]
fn remounting_keeps_messages_and_what_the_host_put_in_them() {
    let (mut sim, host) = setup();
    let h = mount(&mut sim, host, &long(2));
    let first = h.bubble(sim.app.world(), 1).unwrap().unwrap();
    let extras = h.extras(sim.app.world(), 1).unwrap().unwrap();
    let file = text(sim.world(), extras, "plan.pdf", Typography::Label).unwrap();
    let narrow = bubble(&sim, h, 2).w;
    mount(&mut sim, host, &long(3));
    assert_eq!(h.bubble(sim.app.world(), 1).unwrap(), Some(first));
    assert!(sim.app.world().is_alive(file));
    assert!(bubble(&sim, h, 1).w > 2.0 * narrow);
    assert_eq!(h.message_at(sim.app.world(), file), Some(1));
    assert_eq!(h.message_at(sim.app.world(), h.thread), None);
    mount(&mut sim, host, &long(3)[1..]);
    assert!(!sim.app.world().is_alive(first));
    h.destroy(sim.world()).unwrap();
    assert!(h.message_at(sim.app.world(), extras).is_none());
}

#[test]
fn it_refuses_repeated_ids_and_a_blank_name() {
    let (mut sim, host) = setup();
    let twice = [says(1, true, "a", 0), says(1, true, "b", 1)];
    let mut go = |label: &str, m: &[ConversationMessage]| {
        Conversation::mount(sim.world(), host, UiId(1), ConversationProps::new(label), m).err()
    };
    assert_eq!(go("Ana", &twice), Some(UiError::InvalidProps));
    assert_eq!(go(" ", &[]), Some(UiError::InvalidProps));
}
