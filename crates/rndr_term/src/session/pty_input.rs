//! Ordered user input and terminal replies for a live PTY. Only the writer
//! thread holds the OS handle, so a blocking write never holds the emulator.
use std::io::Write;
use std::sync::{mpsc, Condvar, Mutex};

use super::lock;

/// Backpressure is checked between parser chunks, outside the emulator lock.
const HIGH_WATER: usize = 64 * 1024;

#[derive(Default)]
pub(super) struct PtyInput {
    queue: Mutex<Queue>,
    ready: Condvar,
    space: Condvar,
}

#[derive(Default)]
struct Queue {
    bytes: Vec<u8>,
    closed: bool,
    flush_waiters: Vec<mpsc::Sender<()>>,
}

impl PtyInput {
    pub(super) fn push(&self, bytes: &[u8]) {
        let mut queue = lock(&self.queue);
        if !queue.closed {
            queue.bytes.extend_from_slice(bytes);
            self.ready.notify_one();
        }
    }

    /// User writes return after the OS writer flushes, as on the synchronous
    /// PTY path. Parser replies can keep arriving while the caller waits.
    pub(super) fn write_and_flush(&self, bytes: &[u8]) {
        let (done, flushed) = mpsc::channel();
        {
            let mut queue = lock(&self.queue);
            if queue.closed {
                return;
            }
            queue.bytes.extend_from_slice(bytes);
            queue.flush_waiters.push(done);
            self.ready.notify_one();
        }
        let _ = flushed.recv();
    }

    pub(super) fn wait_for_space(&self) {
        let queue = lock(&self.queue);
        drop(
            self.space
                .wait_while(queue, |queue| queue.bytes.len() >= HIGH_WATER)
                .unwrap_or_else(|err| err.into_inner()),
        );
    }

    pub(super) fn take_offline(&self) -> Vec<u8> {
        std::mem::take(&mut lock(&self.queue).bytes)
    }

    pub(super) fn run(&self, mut writer: Box<dyn Write + Send>) {
        let mut bytes = Vec::new();
        loop {
            let queue = lock(&self.queue);
            let mut queue = self
                .ready
                .wait_while(queue, |queue| queue.bytes.is_empty() && !queue.closed)
                .unwrap_or_else(|err| err.into_inner());
            if queue.closed {
                return;
            }
            std::mem::swap(&mut bytes, &mut queue.bytes);
            let waiters = std::mem::take(&mut queue.flush_waiters);
            drop(queue);
            self.space.notify_all();
            if writer
                .write_all(&bytes)
                .and_then(|()| writer.flush())
                .is_err()
            {
                self.close();
                return;
            }
            for done in waiters {
                let _ = done.send(());
            }
            bytes.clear();
        }
    }

    pub(super) fn close(&self) {
        let mut queue = lock(&self.queue);
        queue.closed = true;
        queue.bytes.clear();
        queue.flush_waiters.clear();
        self.ready.notify_one();
        self.space.notify_all();
    }
}
