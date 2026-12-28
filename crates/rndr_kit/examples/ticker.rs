//! Live prices over tokio. `main` starts a small price server on this
//! machine, then the screen reads it with `tokio::net`: Connect streams its
//! quotes into a table, Disconnect drops the stream, and Ping times a round
//! trip with `tokio::time::timeout`. While it connects a ring spins and
//! skeleton rows wait in the table; prices roll to each new figure.
//! Run with `--help` to drive it without a window.
//!
//! Needs the `tokio` feature: `cargo run -p rndr_kit --features tokio
//! --example ticker`.
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use rndr_kit::{view, Cx, Shell, Sink, UiConsumer, View};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

/// The latest price of one symbol, ready to show.
struct Quote {
    symbol: String,
    price: String,
    change: String,
    up: bool,
    cents: i64,
}

struct Ticker {
    server: SocketAddr,
    live: bool,
    status: String,
    quotes: Vec<Quote>,
    ping: String,
}

#[derive(Clone)]
enum Act {
    Connect,
    Disconnect,
    /// A symbol and its price in cents.
    Price(String, i64),
    Lost(String),
    Ping,
    Pinged(Result<Duration, String>),
}

impl UiConsumer for Ticker {
    type Action = Act;

    #[view]
    fn view(&self) -> View<Act> {
        Column {
            padding: 16,
            gap: 12,
            height: Fill,
            header: Row {
                gap: 8,
                align: Center,
                title: Text("Prices", role = Title),
                fill: Spacer,
                busy: if self.waiting() {
                    ProgressRing("Connecting", size = 16)
                },
                status: Text(&self.status, role = Secondary),
            },
            controls: Row {
                gap: 8,
                align: Center,
                connect: Button("Connect", enabled = !self.live, on_press = Act::Connect),
                disconnect: Button(
                    "Disconnect",
                    enabled = self.live,
                    on_press = Act::Disconnect,
                ),
                ping: Button("Ping", on_press = Act::Ping),
                latency: Text(&self.ping, role = Secondary),
            },
            table: Table {
                label: "Prices",
                empty: "Connect to see prices",
                height: 240,
                symbol: TableColumn("Symbol", width = 140),
                price: TableColumn("Price", width = 120, align = End),
                change: TableColumn("Change", width = 120, align = End),
                rows: for (key, quote) in self.lines() {
                    Row {
                        key: key,
                        symbol: if let Some(quote) = quote {
                            Text(&quote.symbol)
                        } else {
                            Skeleton(width = 72)
                        },
                        price: if let Some(quote) = quote {
                            RollingNumber(&quote.price)
                        } else {
                            Skeleton(width = 56)
                        },
                        change: if let Some(quote) = quote {
                            if quote.up {
                                Text(&quote.change, style = Style { color: SuccessText })
                            } else {
                                Text(&quote.change, style = Style { color: DangerText })
                            }
                        } else {
                            Skeleton(width = 48)
                        },
                    }
                },
            },
        }
    }

    fn handle(&mut self, action: Act, cx: &mut Cx<Self>) {
        match action {
            Act::Connect => {
                self.live = true;
                self.status = "Connecting…".into();
                let server = self.server;
                cx.stream(move |sink| feed(server, sink)).key("feed");
            }
            Act::Disconnect => {
                cx.cancel("feed");
                self.live = false;
                self.status = "Disconnected".into();
            }
            Act::Price(symbol, cents) => {
                self.status = "Live".into();
                self.price(symbol, cents);
            }
            Act::Lost(why) => {
                self.live = false;
                self.status = why;
            }
            Act::Ping => {
                self.ping = "…".into();
                let server = self.server;
                cx.spawn(async move {
                    let trip = tokio::time::timeout(Duration::from_secs(1), ping(server)).await;
                    Act::Pinged(match trip {
                        Ok(Ok(took)) => Ok(took),
                        Ok(Err(error)) => Err(error.to_string()),
                        Err(_) => Err("no answer in a second".into()),
                    })
                })
                .key("ping");
            }
            Act::Pinged(Ok(took)) => self.ping = format!("{:.1} ms", took.as_secs_f64() * 1000.0),
            Act::Pinged(Err(why)) => self.ping = why,
        }
    }
}

impl Ticker {
    /// Connected, or on the way, with no price yet.
    fn waiting(&self) -> bool {
        self.live && self.quotes.is_empty()
    }

    /// The table's rows by key: a quote each, or placeholders while the
    /// first prices are on their way.
    fn lines(&self) -> Vec<(String, Option<&Quote>)> {
        if self.waiting() {
            return (0..4).map(|row| (format!("waiting {row}"), None)).collect();
        }
        let quotes = self.quotes.iter();
        quotes
            .map(|quote| (quote.symbol.clone(), Some(quote)))
            .collect()
    }

    /// Show `symbol` at `cents`, with the change since its last price.
    fn price(&mut self, symbol: String, cents: i64) {
        let dollars = |cents: i64| format!("{}.{:02}", cents / 100, cents.rem_euclid(100));
        let at = match self.quotes.binary_search_by(|q| q.symbol.cmp(&symbol)) {
            Ok(at) => at,
            Err(at) => {
                self.quotes.insert(
                    at,
                    Quote {
                        symbol,
                        price: String::new(),
                        change: String::new(),
                        up: true,
                        cents,
                    },
                );
                at
            }
        };
        let quote = &mut self.quotes[at];
        let change = cents - quote.cents;
        quote.up = change >= 0;
        quote.change = format!(
            "{}{}",
            if quote.up { "+" } else { "−" },
            dollars(change.abs())
        );
        quote.price = dollars(cents);
        quote.cents = cents;
    }
}

/// Read the server's quotes, one action each, until it closes or the
/// stream is stopped.
async fn feed(server: SocketAddr, sink: Sink<Act>) {
    let read = async {
        let mut conn = TcpStream::connect(server).await?;
        conn.write_all(b"watch\n").await?;
        let mut lines = BufReader::new(conn).lines();
        while let Some(line) = lines.next_line().await? {
            let Some((symbol, cents)) = line.split_once(' ') else {
                continue;
            };
            let Ok(cents) = cents.parse() else {
                continue;
            };
            if sink.send(Act::Price(symbol.into(), cents)).await.is_err() {
                return Ok(None); // Disconnected.
            }
        }
        Ok::<_, std::io::Error>(Some("The server closed the feed".to_string()))
    };
    let why = match read.await {
        Ok(None) => return,
        Ok(Some(why)) => why,
        Err(error) => format!("Lost the server: {error}"),
    };
    let _ = sink.send(Act::Lost(why)).await;
}

/// How long the server takes to answer.
async fn ping(server: SocketAddr) -> std::io::Result<Duration> {
    let start = Instant::now();
    let mut conn = TcpStream::connect(server).await?;
    conn.write_all(b"ping\n").await?;
    let mut answer = String::new();
    BufReader::new(conn).read_line(&mut answer).await?;
    Ok(start.elapsed())
}

/// A price server: `ping` gets `pong`; `watch` gets a few symbols' prices,
/// in cents, a few times a second, each wandering from the last.
async fn serve(listener: TcpListener) {
    while let Ok((conn, _)) = listener.accept().await {
        tokio::spawn(async move {
            let (read, mut write) = conn.into_split();
            let mut ask = String::new();
            if BufReader::new(read).read_line(&mut ask).await.is_err() {
                return;
            }
            if ask.trim() == "ping" {
                let _ = write.write_all(b"pong\n").await;
                return;
            }
            let mut prices = [
                ("ACME", 12_050),
                ("GLOBEX", 8_725),
                ("INITECH", 3_310),
                ("UMBRELLA", 20_400),
            ];
            // Take a moment over the first prices, as a distant server would.
            tokio::time::sleep(Duration::from_millis(900)).await;
            let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
            let mut tick = tokio::time::interval(Duration::from_millis(250));
            loop {
                tick.tick().await;
                for (symbol, cents) in &mut prices {
                    // A small step either way, from a xorshift.
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    *cents = (*cents + (seed % 41) as i64 - 20).max(100);
                    let line = format!("{symbol} {cents}\n");
                    if write.write_all(line.as_bytes()).await.is_err() {
                        return; // The screen disconnected.
                    }
                }
            }
        });
    }
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let server = listener.local_addr()?;
    tokio::spawn(serve(listener));
    // `handle` runs inside this runtime, so the kit polls the screen's work
    // in it too.
    Shell::new(Ticker {
        server,
        live: false,
        status: "Disconnected".into(),
        quotes: Vec::new(),
        ping: String::new(),
    })
    .title("Prices")
    .size(460.0, 420.0)
    .run();
    Ok(())
}
