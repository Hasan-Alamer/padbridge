//! Tells emulators like Cemu, Dolphin, Yuzu and RPCS3 how the controllers are turned. They ask
//! for it over the network of this computer, in the language of the program "Cemuhook".

use crate::report::{crc32, Battery, Button, Connection, State, ACCEL_PER_G, GYRO_PER_DEGREE};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

pub const PORT: u16 = 26760;
const SLOTS: usize = 4;
const VERSION: u16 = 1001;
const ASK_VERSION: u32 = 0x10_0000;
const ASK_PADS: u32 = 0x10_0001;
const ASK_DATA: u32 = 0x10_0002;
/// Emulators ask again all the time; one that does not is gone.
const FORGET: Duration = Duration::from_secs(5);

/// What the emulators know about a controller besides its input.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
struct Pad {
    connection: Option<Connection>,
    address: [u8; 6],
    battery: Option<Battery>,
    packets: u32,
    /// Microseconds of input.
    time: u64,
}

struct Running {
    socket: UdpSocket,
    /// Who asked for data, when, and for which controller; `None` is all of them.
    clients: Mutex<HashMap<(SocketAddr, Option<u8>), Instant>>,
    stop: AtomicBool,
}

/// Off until it is switched on.
#[derive(Default)]
pub struct Server {
    on: AtomicBool,
    running: Mutex<Option<Arc<Running>>>,
    pads: Mutex<[Pad; SLOTS]>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Server {
    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    pub fn switch(self: &Arc<Server>, on: bool) -> Result<(), String> {
        self.switch_at(on, PORT)
    }

    fn switch_at(self: &Arc<Server>, on: bool, port: u16) -> Result<(), String> {
        let mut running = lock(&self.running);
        if let Some(old) = running.take() {
            old.stop.store(true, Ordering::Relaxed);
        }
        self.on.store(false, Ordering::Relaxed);
        if on {
            // Only this computer can reach it.
            let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).map_err(|e| e.to_string())?;
            socket.set_read_timeout(Some(Duration::from_millis(500))).map_err(|e| e.to_string())?;
            let new = Arc::new(Running { socket, clients: Mutex::default(), stop: AtomicBool::new(false) });
            *running = Some(Arc::clone(&new));
            let server = Arc::clone(self);
            thread::spawn(move || server.listen(&new));
            self.on.store(true, Ordering::Relaxed);
        }
        Ok(())
    }

    fn listen(&self, running: &Running) {
        let mut buffer = [0; 256];
        while !running.stop.load(Ordering::Relaxed) {
            // An error may only mean that some client is gone.
            let Ok((len, from)) = running.socket.recv_from(&mut buffer) else {
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            let Some((kind, data)) = open(&buffer[..len]) else { continue };
            match kind {
                ASK_VERSION => {
                    let _ = running.socket.send_to(&packet(ASK_VERSION, &[VERSION as u8, (VERSION >> 8) as u8, 0, 0]), from);
                }
                ASK_PADS if data.len() >= 4 => {
                    let pads = *lock(&self.pads);
                    for &slot in data[4..].iter().take(usize::from(data[0])).filter(|s| usize::from(**s) < SLOTS) {
                        let mut about = head(slot, &pads[usize::from(slot)]);
                        about.push(0);
                        let _ = running.socket.send_to(&packet(ASK_PADS, &about), from);
                    }
                }
                ASK_DATA if data.len() >= 8 => {
                    let which = match data[0] {
                        by if by & 1 != 0 => Some(data[1]),
                        by if by & 2 != 0 => {
                            let address = &data[2..8];
                            let found = lock(&self.pads).iter().position(|p| p.connection.is_some() && p.address == address);
                            let Some(found) = found else { continue };
                            Some(found as u8)
                        }
                        _ => None,
                    };
                    lock(&running.clients).insert((from, which), Instant::now());
                }
                _ => {}
            }
        }
    }

    /// How many emulators are asking now.
    pub fn listeners(&self) -> usize {
        let Some(running) = lock(&self.running).clone() else { return 0 };
        let clients = lock(&running.clients);
        let mut all: Vec<SocketAddr> = clients.iter().filter(|(_, asked)| asked.elapsed() < FORGET).map(|((to, _), _)| *to).collect();
        all.sort();
        all.dedup();
        all.len()
    }

    /// Tells the emulators what a controller does. `slot` counts from 0.
    pub fn report(&self, slot: usize, id: &str, connection: Connection, state: &State, seconds: f32) {
        if !self.is_on() || slot >= SLOTS {
            return;
        }
        let Some(running) = lock(&self.running).clone() else { return };
        let pad = {
            let mut pads = lock(&self.pads);
            let pad = &mut pads[slot];
            pad.connection = Some(connection);
            pad.address = address(id, slot);
            pad.battery = state.battery.or(pad.battery);
            pad.packets = pad.packets.wrapping_add(1);
            pad.time += (f64::from(seconds) * 1e6) as u64;
            *pad
        };
        let mut clients = lock(&running.clients);
        clients.retain(|_, asked| asked.elapsed() < FORGET);
        if clients.is_empty() {
            return;
        }
        let packet = packet(ASK_DATA, &data(slot as u8, &pad, state));
        let mut told: Vec<SocketAddr> = Vec::new();
        for (to, which) in clients.keys() {
            if which.map_or(true, |w| usize::from(w) == slot) && !told.contains(to) {
                let _ = running.socket.send_to(&packet, to);
                told.push(*to);
            }
        }
    }

    pub fn gone(&self, slot: usize) {
        if let Some(pad) = lock(&self.pads).get_mut(slot) {
            *pad = Pad::default();
        }
    }
}

/// The Bluetooth address, or something else that is the same every time.
fn address(id: &str, slot: usize) -> [u8; 6] {
    let digit = |i: usize| id.get(2 * i..2 * i + 2).and_then(|d| u8::from_str_radix(d, 16).ok());
    let own: Option<Vec<u8>> = (0..6).map(digit).collect();
    own.and_then(|a| a.try_into().ok()).unwrap_or([2, 0, 0, 0, 0, slot as u8 + 1])
}

/// Checks a question and returns what it asks and the rest of it.
fn open(message: &[u8]) -> Option<(u32, &[u8])> {
    let len = usize::from(u16::from_le_bytes([*message.get(6)?, *message.get(7)?])) + 16;
    let message = message.get(..len)?;
    if message.len() < 20 || !message.starts_with(b"DSUC") {
        return None;
    }
    let mut blank = message.to_vec();
    blank[8..12].fill(0);
    let good = crc32(blank[0], &blank[1..]).to_le_bytes() == message[8..12];
    good.then(|| (u32::from_le_bytes([message[16], message[17], message[18], message[19]]), &message[20..]))
}

fn packet(kind: u32, data: &[u8]) -> Vec<u8> {
    let mut p = b"DSUS".to_vec();
    p.extend(VERSION.to_le_bytes());
    p.extend((data.len() as u16 + 4).to_le_bytes());
    // The checksum, and a number that stays the same while this program runs.
    p.extend([0; 4]);
    p.extend(std::process::id().to_le_bytes());
    p.extend(kind.to_le_bytes());
    p.extend(data);
    let crc = crc32(p[0], &p[1..]).to_le_bytes();
    p[8..12].copy_from_slice(&crc);
    p
}

/// What every answer about a controller begins with: 11 bytes.
fn head(slot: u8, pad: &Pad) -> Vec<u8> {
    let (state, model, connection) = match pad.connection {
        None => (0, 0, 0),
        // Connected, with full motion.
        Some(Connection::Usb) => (2, 2, 1),
        Some(Connection::Bluetooth) => (2, 2, 2),
    };
    let battery = match pad.battery {
        None => 0,
        Some(Battery { charging: true, .. }) => 0xEE,
        Some(Battery { percent, .. }) => 1 + (percent / 21).min(4),
    };
    let mut head = vec![slot, state, model, connection];
    head.extend(pad.address);
    head.push(battery);
    head
}

fn data(slot: u8, pad: &Pad, s: &State) -> Vec<u8> {
    let mut d = head(slot, pad);
    d.push(1);
    d.extend(pad.packets.to_le_bytes());
    let has = |b: Button| s.buttons.contains(b);
    let bits = |all: [Button; 8]| all.iter().fold(0, |sum, b| sum << 1 | u8::from(has(*b)));
    use Button::*;
    d.push(bits([Left, Down, Right, Up, Options, R3, L3, Share]));
    d.push(bits([Square, Cross, Circle, Triangle, R1, L1, R2, L2]));
    d.extend([u8::from(has(Ps)), u8::from(has(Touchpad))]);
    d.extend([s.left_x, 255 - s.left_y, s.right_x, 255 - s.right_y]);
    d.extend([Left, Down, Right, Up, Square, Cross, Circle, Triangle, R1, L1].map(|b| if has(b) { 255 } else { 0 }));
    d.extend([s.r2, s.l2]);
    for finger in s.touch.unwrap_or_default() {
        let (id, x, y) = finger.map_or((0, 0, 0), |f| (f.id, f.x, f.y));
        d.extend([u8::from(finger.is_some()), id]);
        d.extend(x.to_le_bytes());
        d.extend(y.to_le_bytes());
    }
    d.extend(pad.time.to_le_bytes());
    let [ax, ay, az] = s.accel.map(|v| f32::from(v) / ACCEL_PER_G);
    let [pitch, yaw, roll] = s.gyro.map(|v| f32::from(v) / GYRO_PER_DEGREE);
    for value in [-ax, -ay, -az, pitch, -yaw, -roll] {
        d.extend(value.to_le_bytes());
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(kind: u32, data: &[u8]) -> Vec<u8> {
        let mut p = packet(kind, data);
        p[..4].copy_from_slice(b"DSUC");
        p[8..12].fill(0);
        let crc = crc32(p[0], &p[1..]).to_le_bytes();
        p[8..12].copy_from_slice(&crc);
        p
    }

    fn float(p: &[u8], at: usize) -> f32 {
        f32::from_le_bytes(p[at..at + 4].try_into().unwrap())
    }

    /// Asks like an emulator does, over the real network of this computer.
    #[test]
    fn an_emulator_gets_answers() {
        let server = Arc::new(Server::default());
        // A free port, so that nothing else is disturbed.
        let port = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
        server.switch_at(true, port).unwrap();
        assert!(Arc::new(Server::default()).switch_at(true, port).is_err(), "the port is taken");
        let me = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        me.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let ask = |kind, data: &[u8]| _ = me.send_to(&question(kind, data), (Ipv4Addr::LOCALHOST, port)).unwrap();
        let answer = || {
            let mut buffer = [0; 200];
            let len = me.recv(&mut buffer).unwrap();
            let p = buffer[..len].to_vec();
            let mut blank = p.clone();
            blank[8..12].fill(0);
            assert_eq!((&p[..4], crc32(blank[0], &blank[1..]).to_le_bytes()), (&b"DSUS"[..], p[8..12].try_into().unwrap()));
            p
        };
        ask(ASK_VERSION, &[]);
        assert_eq!(answer()[16..], [0, 0, 0x10, 0, 0xE9, 3, 0, 0]);

        let mut state = State { accel: [0, 8192, 0], gyro: [164, 328, 0], left_y: 0, ..Default::default() };
        state.buttons.insert(Button::Cross);
        state.battery = Some(Battery { percent: 100, charging: false });
        let tell = || server.report(1, "0123456789ab", Connection::Bluetooth, &state, 0.004);
        tell();
        ask(ASK_PADS, &[2, 0, 0, 0, 0, 1]);
        assert_eq!(answer()[20..32], [0; 12]);
        assert_eq!(answer()[20..32], [1, 2, 2, 2, 0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 5, 0]);

        ask(ASK_DATA, &[1, 1, 0, 0, 0, 0, 0, 0]);
        let end = Instant::now() + Duration::from_secs(5);
        while lock(&lock(&server.running).as_ref().unwrap().clients).is_empty() {
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(2));
        }
        tell();
        assert_eq!(server.listeners(), 1);
        let p = answer();
        assert_eq!((p.len(), p[31], p[36], p[37], p[41]), (100, 1, 0, 0x40, 255));
        assert_eq!([80, 88].map(|at| float(&p, at)), [-1.0, 10.0]);
        assert_eq!(float(&p, 92), -20.0);
        server.switch_at(false, port).unwrap();
        assert!(!server.is_on() && server.listeners() == 0);
    }

    #[test]
    fn broken_questions_are_ignored() {
        let good = question(ASK_VERSION, &[]);
        assert!(open(&good).is_some());
        let mut wrong = good.clone();
        wrong[12] ^= 1;
        assert!(open(&wrong).is_none());
        for len in 0..good.len() {
            assert!(open(&good[..len]).is_none());
        }
        assert!(open(&packet(ASK_VERSION, &[])).is_none());
    }
}
