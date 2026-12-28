//! The relay's link against a stand-in bridge over two OS pipes, with clients on loopback sockets.

use std::{
    collections::{HashMap, VecDeque},
    io::{PipeReader, PipeWriter, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use super::*;
use crate::proto::{self, Kind};

#[derive(Clone)]
enum Behavior {
    /// Sends every stream's bytes back, as fast as the relay's credit allows.
    Echo,
    /// Turns every stream away with this message, as the bridge does when Quayside isn't running.
    Refuse(String),
    /// Says hello with another protocol version.
    Version(u16),
    /// Says hello, then stops.
    Quit,
}

#[derive(Default)]
struct EchoState {
    queue: VecDeque<Vec<u8>>,
    credit: u32,
    fin: bool,
    reset: bool,
}

#[derive(Default)]
struct EchoStream {
    state: Mutex<EchoState>,
    cv: Condvar,
}

struct Fake {
    out: Mutex<Option<PipeWriter>>,
    streams: Mutex<HashMap<u32, Arc<EchoStream>>>,
    opened: Mutex<Vec<u32>>,
}

impl Fake {
    fn send(&self, kind: Kind, stream: u32, payload: &[u8]) {
        if let Some(out) = self.out.lock().unwrap().as_mut() {
            let _ = proto::write_frame(out, kind, stream, payload);
        }
    }

    fn echo(self: &Arc<Self>, id: u32, stream: Arc<EchoStream>) {
        let fake = self.clone();
        thread::spawn(move || {
            loop {
                let mut state = stream.state.lock().unwrap();
                while !state.reset && !(state.fin && state.queue.is_empty()) && (state.queue.is_empty() || state.credit == 0) {
                    state = stream.cv.wait(state).unwrap();
                }
                if state.reset {
                    return;
                }
                let Some(mut chunk) = state.queue.pop_front() else {
                    drop(state);
                    fake.send(Kind::Fin, id, &[]);
                    return;
                };
                let n = chunk.len().min(state.credit as usize);
                let rest = chunk.split_off(n);
                if !rest.is_empty() {
                    state.queue.push_front(rest);
                }
                state.credit -= n as u32;
                drop(state);
                fake.send(Kind::Data, id, &chunk);
                fake.send(Kind::Window, id, &proto::window(n as u32));
            }
        });
    }
}

/// A stand-in bridge on the far end of two pipes, and the relay's link to it.
fn bridge(behavior: Behavior) -> (Arc<Link>, Arc<Fake>) {
    let (from_relay, to_fake) = std::io::pipe().unwrap();
    let (from_fake, to_relay) = std::io::pipe().unwrap();
    let fake = Arc::new(Fake { out: Mutex::new(Some(to_relay)), streams: Mutex::default(), opened: Mutex::default() });
    let version = if let Behavior::Version(v) = behavior { v } else { proto::VERSION };
    let mut hello = proto::hello("stand-in bridge");
    hello[4..6].copy_from_slice(&version.to_be_bytes());
    fake.send(Kind::Hello, 0, &hello);
    if let Behavior::Quit = behavior {
        fake.out.lock().unwrap().take();
    }
    let reading = fake.clone();
    thread::spawn(move || read_fake(reading, from_relay, behavior));
    let link = Link::start(to_fake, from_fake, "quayside-wsl-relay test").unwrap();
    (link, fake)
}

fn read_fake(fake: Arc<Fake>, mut from_relay: PipeReader, behavior: Behavior) {
    let mut payload = Vec::new();
    while let Ok(Some(header)) = proto::read_frame(&mut from_relay, &mut payload) {
        let stream = fake.streams.lock().unwrap().get(&header.stream).cloned();
        match header.kind {
            Kind::Open => {
                fake.opened.lock().unwrap().push(header.stream);
                match &behavior {
                    Behavior::Refuse(message) => fake.send(Kind::Reset, header.stream, message.as_bytes()),
                    _ => {
                        let stream = Arc::new(EchoStream::default());
                        stream.state.lock().unwrap().credit = proto::WINDOW;
                        fake.streams.lock().unwrap().insert(header.stream, stream.clone());
                        fake.echo(header.stream, stream);
                    }
                }
            }
            Kind::Data | Kind::Window | Kind::Fin | Kind::Reset => {
                let Some(stream) = stream else { continue };
                let mut state = stream.state.lock().unwrap();
                match header.kind {
                    Kind::Data => {
                        assert!(payload.len() <= proto::MAX_DATA);
                        state.queue.push_back(payload.clone());
                    }
                    Kind::Window => state.credit += proto::parse_window(&payload).unwrap(),
                    Kind::Fin => state.fin = true,
                    _ => state.reset = true,
                }
                stream.cv.notify_all();
            }
            Kind::Hello => assert_eq!(proto::parse_hello(&payload).unwrap().1, "quayside-wsl-relay test"),
        }
    }
}

/// A connected pair of loopback sockets: the client's end and the relay's.
fn pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (served, _) = listener.accept().unwrap();
    (client, served)
}

fn connect(link: &Arc<Link>) -> (TcpStream, thread::JoinHandle<()>) {
    let (client, served) = pair();
    client.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let link = link.clone();
    (client, thread::spawn(move || link.serve(served)))
}

fn pattern(seed: u8, len: usize) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

/// Writes `data` from another thread, then half-closes, while this one reads everything back.
fn round_trip(mut client: TcpStream, data: Vec<u8>) -> Vec<u8> {
    let mut writer = client.try_clone().unwrap();
    let send = thread::spawn(move || {
        writer.write_all(&data).unwrap();
        writer.shutdown(Shutdown::Write).unwrap();
    });
    let mut back = Vec::new();
    client.read_to_end(&mut back).unwrap();
    send.join().unwrap();
    back
}

#[test]
fn streams_share_one_bridge_without_holding_each_other_up() {
    let (link, _fake) = bridge(Behavior::Echo);
    // A client that sends more than its window and reads nothing back yet.
    let (mut stalled, stalled_serve) = connect(&link);
    let stalled_data = pattern(200, 3 * proto::WINDOW as usize);
    let mut stalled_writer = stalled.try_clone().unwrap();
    let to_send = stalled_data.clone();
    let stalled_send = thread::spawn(move || {
        let _ = stalled_writer.write_all(&to_send);
        let _ = stalled_writer.shutdown(Shutdown::Write);
    });
    thread::sleep(Duration::from_millis(100));
    // The others each push three windows' worth through and get every byte back, in order.
    let clients: Vec<_> = (0..4u8)
        .map(|seed| {
            let (client, serve) = connect(&link);
            let data = pattern(seed, 3 * proto::WINDOW as usize + 12_345);
            (thread::spawn(move || (round_trip(client, data.clone()), data)), serve)
        })
        .collect();
    for (trip, serve) in clients {
        let (back, sent) = trip.join().unwrap();
        assert!(back == sent, "a stream came back changed ({} of {} bytes)", back.len(), sent.len());
        serve.join().unwrap();
    }
    // The stalled client still gets all of its bytes once it reads.
    let mut back = Vec::new();
    stalled.read_to_end(&mut back).unwrap();
    stalled_send.join().unwrap();
    assert!(back == stalled_data);
    stalled_serve.join().unwrap();
    assert_eq!(link.streams(), 0);
}

#[test]
fn a_stream_quayside_turns_away_is_answered_with_the_reason() {
    let message = "Quayside isn't running, or its Docker API is off. Open Quayside to use Docker from this distro.";
    let (link, _fake) = bridge(Behavior::Refuse(message.into()));
    let (mut client, serve) = connect(&link);
    client.write_all(b"GET /_ping HTTP/1.1\r\nHost: docker\r\n\r\n").unwrap();
    let mut answer = Vec::new();
    client.read_to_end(&mut answer).unwrap();
    drop(client);
    let response = crate::http::parse(&answer).unwrap();
    assert_eq!(response.status, 502);
    assert_eq!(String::from_utf8(response.body).unwrap(), format!("{{\"message\":{}}}", crate::json::string(message)));
    serve.join().unwrap();
    assert!(link.alive(), "one refused stream doesn't end the link");
}

#[test]
fn a_bridge_that_stops_explains_itself_to_waiting_and_new_clients() {
    let (link, _fake) = bridge(Behavior::Quit);
    let (mut waiting, serve) = connect(&link);
    let _ = waiting.write_all(b"GET /version HTTP/1.1\r\n\r\n");
    let mut answer = Vec::new();
    waiting.read_to_end(&mut answer).unwrap();
    drop(waiting);
    assert!(String::from_utf8_lossy(&answer).contains("Quayside's bridge stopped"), "{}", String::from_utf8_lossy(&answer));
    serve.join().unwrap();
    assert!(!link.alive());
    let (mut late, serve) = connect(&link);
    let _ = late.write_all(b"GET /version HTTP/1.1\r\n\r\n");
    let mut answer = Vec::new();
    late.read_to_end(&mut answer).unwrap();
    drop(late);
    assert_eq!(crate::http::parse(&answer).unwrap().status, 502);
    serve.join().unwrap();
}

#[test]
fn a_bridge_on_another_protocol_version_is_refused() {
    let (link, _fake) = bridge(Behavior::Version(proto::VERSION + 1));
    let started = Instant::now();
    while link.alive() && started.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!link.alive());
    let (mut client, serve) = connect(&link);
    let _ = client.write_all(b"GET /_ping HTTP/1.1\r\n\r\n");
    let mut answer = Vec::new();
    client.read_to_end(&mut answer).unwrap();
    drop(client);
    let body = String::from_utf8(crate::http::parse(&answer).unwrap().body).unwrap();
    assert!(body.contains("speaks version 1") && body.contains("Open Quayside to update the relay"), "{body}");
    serve.join().unwrap();
}

#[test]
fn input_that_ends_still_gets_its_answer() {
    let (link, fake) = bridge(Behavior::Echo);
    let (client, serve) = connect(&link);
    let back = round_trip(client, b"one request, then the end of input".to_vec());
    assert_eq!(back, b"one request, then the end of input");
    serve.join().unwrap();
    assert_eq!(fake.opened.lock().unwrap().len(), 1);
    assert_eq!(link.peer().as_deref(), Some("stand-in bridge"));
}

#[test]
fn idle_comes_after_the_last_stream_and_never_once_the_link_dies() {
    let (link, _fake) = bridge(Behavior::Echo);
    let (client, serve) = connect(&link);
    while link.streams() == 0 {
        thread::sleep(Duration::from_millis(5));
    }
    let waiting = link.clone();
    // Timed from here, not from inside the thread: on a busy PC the thread can start late, which
    // would make the wait look shorter than it was.
    let started = Instant::now();
    let idle = thread::spawn(move || (waiting.wait_idle(Duration::from_millis(150)), started.elapsed()));
    thread::sleep(Duration::from_millis(300));
    assert!(!idle.is_finished(), "a connection is open, so the link isn't idle");
    assert_eq!(round_trip(client, b"x".to_vec()), b"x");
    serve.join().unwrap();
    let (was_idle, after) = idle.join().unwrap();
    assert!(was_idle && after >= Duration::from_millis(400), "{after:?}");
    link.close();
    assert!(!link.wait_idle(Duration::from_millis(10)), "a closed link never idles");
}
