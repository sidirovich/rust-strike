//! Background network thread: connection handshake, cmd forwarding,
//! reliable messages, ping/RTT. Talks to Bevy via channels.

use std::net::UdpSocket;
use std::time::{Duration, Instant};

use rust_strike_core::PlayerCmd;
use rust_strike_net::{
    decode_server_packet, encode_client_packet, ClientPacket, ClientRelMsg,
    ReliableSender, ReliableReceiver, ServerPacket, ServerRelMsg, PROTOCOL_VERSION,
};

pub enum ToNet {
    Connect { name: String },
    Cmd(PlayerCmd),
    Reliable(ClientRelMsg),
    Disconnect,
}

pub enum FromNet {
    Welcome { player_id: u8, tick: u64, map_name: String, tick_rate: u16 },
    Snapshot(Box<rust_strike_net::Snapshot>),
    Chat { pid: u8, text: String, team_only: bool },
    Notice(String),
    Roster(Vec<(u8, u8, String)>),
    Connected,
    Disconnected(String),
    Rtt(u16),
}

#[derive(bevy::prelude::Resource)]
pub struct NetHandle {
    pub to_net: crossbeam_channel::Sender<ToNet>,
    pub from_net: crossbeam_channel::Receiver<FromNet>,
}

pub fn spawn(server: String, name: String) -> NetHandle {
    let (tx_in, rx_in) = crossbeam_channel::unbounded::<ToNet>();
    let (tx_out, rx_out) = crossbeam_channel::unbounded::<FromNet>();
    if !name.is_empty() {
        tx_in.send(ToNet::Connect { name }).ok();
    }
    std::thread::Builder::new()
        .name("net".into())
        .spawn(move || run(rx_in, tx_out, server))
        .expect("spawn net thread");
    NetHandle { to_net: tx_in, from_net: rx_out }
}

fn run(rx_in: crossbeam_channel::Receiver<ToNet>, tx_out: crossbeam_channel::Sender<FromNet>, server: String) {
    let socket = match UdpSocket::bind("0.0.0.0:0").and_then(|s| {
        s.set_nonblocking(true)?;
        Ok(s)
    }) {
        Ok(s) => s,
        Err(e) => {
            let _ = tx_out.send(FromNet::Disconnected(format!("socket: {e}")));
            return;
        }
    };
    let server_addr: std::net::SocketAddr = match server.parse() {
        Ok(a) => a,
        Err(_) => match server.as_str().to_socket_addrs_lossy(27015) {
            Some(a) => a,
            None => {
                let _ = tx_out.send(FromNet::Disconnected(format!("bad address: {server}")));
                return;
            }
        },
    };

    let mut connected = false;
    #[allow(unused_assignments)]
    let mut my_id: u8 = 255;
    let mut cmd_seq: u32 = 0;
    let mut client_time: u32 = 0;
    let mut rtt_ms: u16 = 0;
    let mut rel_send: ReliableSender<ClientRelMsg> = ReliableSender::new();
    let mut rel_recv: ReliableReceiver<ServerRelMsg> = ReliableReceiver::new();
    let mut last_ping = Instant::now();
    let mut ping_sent: Option<(u32, Instant)> = None;
    let mut connect_retry = Instant::now();
    let mut want_connect: Option<String> = None;
    let mut pending_cmds: Vec<PlayerCmd> = Vec::new();
    #[allow(unused_assignments)]
    let mut last_traffic = Instant::now();

    tx_out.send(FromNet::Notice(format!("подключение к {server_addr}…"))).ok();

    loop {
        let now = Instant::now();

        // Incoming from the app.
        while let Ok(msg) = rx_in.try_recv() {
            match msg {
                ToNet::Connect { name } => {
                    want_connect = Some(name);
                    connect_retry = now;
                }
                ToNet::Cmd(cmd) => pending_cmds.push(cmd),
                ToNet::Reliable(m) => {
                    rel_send.send(m, now);
                }
                ToNet::Disconnect => {
                    let pkt = encode_client_packet(&ClientPacket::Disconnect);
                    let _ = socket.send_to(&pkt, server_addr);
                    connected = false;
                    my_id = 255;
                    tx_out.send(FromNet::Disconnected("отключены".into())).ok();
                }
            }
        }

        // Handshake retries.
        if let Some(name) = &want_connect {
            if !connected && now.duration_since(connect_retry) >= Duration::from_millis(250) {
                connect_retry = now;
                let pkt = encode_client_packet(&ClientPacket::Connect { proto: PROTOCOL_VERSION, name: name.clone() });
                let _ = socket.send_to(&pkt, server_addr);
            }
        }

        // Bundle queued cmds (typically one per tick).
        if connected && !pending_cmds.is_empty() {
            let cmds: Vec<PlayerCmd> = std::mem::take(&mut pending_cmds);
            client_time = client_time.wrapping_add(now.duration_since(now).as_millis() as u32);
            cmd_seq = cmd_seq.wrapping_add(1);
            let pkt = ClientPacket::Cmd {
                seq: cmd_seq,
                cmds,
                client_time_ms: client_time,
                rtt_ms,
                acks: rel_recv.acks(),
            };
            let _ = socket.send_to(&encode_client_packet(&pkt), server_addr);
        }

        // Ping for RTT.
        if connected && now.duration_since(last_ping) >= Duration::from_millis(500) {
            last_ping = now;
            ping_sent = Some((client_time, now));
            let pkt = ClientPacket::Ping { client_time_ms: client_time };
            let _ = socket.send_to(&encode_client_packet(&pkt), server_addr);
        }
        if let Some((sent_at_ms, sent_at)) = ping_sent {
            if now.duration_since(sent_at) > Duration::from_secs(2) {
                ping_sent = None;
            } else {
                let _ = (sent_at_ms,);
            }
        }

        // Reliable (re)sends.
        if connected {
            let due = rel_send.due(now);
            if !due.is_empty() {
                let pkt = ClientPacket::Reliable { acks: rel_recv.acks(), msgs: due };
                let _ = socket.send_to(&encode_client_packet(&pkt), server_addr);
            }
        }

        // Incoming from the server.
        let mut buf = [0u8; 4096];
        loop {
            match socket.recv_from(&mut buf) {
                Ok((n, _from)) => {
                    last_traffic = now;
                    let packet = match decode_server_packet(&buf[..n]) {
                        Ok(p) => p,
                        Err(_) => continue,
                    };
                    match packet {
                        ServerPacket::Welcome { player_id, tick, map_name, tick_rate } => {
                            my_id = player_id;
                            connected = true;
                            want_connect = None;
                            tx_out.send(FromNet::Welcome { player_id, tick, map_name, tick_rate }).ok();
                            tx_out.send(FromNet::Connected).ok();
                        }
                        ServerPacket::Snapshot(mut s) => {
                            rel_send.on_acks(&s.acks);
                            // Ack server reliable messages arriving via snapshots
                            // is handled; reliable payload messages come via
                            // the Reliable packet only in our protocol.
                            let _ = &mut s;
                            tx_out.send(FromNet::Snapshot(s)).ok();
                        }
                        ServerPacket::Reliable { acks, msgs } => {
                            rel_send.on_acks(&acks);
                            for (seq, m) in msgs {
                                rel_recv.receive(seq, m);
                            }
                            for m in rel_recv.drain_delivered() {
                                match m {
                                    ServerRelMsg::Chat { pid, text, team_only } => {
                                        tx_out.send(FromNet::Chat { pid, text, team_only }).ok();
                                    }
                                    ServerRelMsg::Notice { text } => {
                                        tx_out.send(FromNet::Notice(text)).ok();
                                    }
                                    ServerRelMsg::Roster { players } => {
                                        tx_out.send(FromNet::Roster(players)).ok();
                                    }
                                }
                            }
                        }
                        ServerPacket::Pong { client_time_ms, .. } => {
                            if let Some((sent_ms, sent_at)) = ping_sent {
                                if sent_ms == client_time_ms {
                                    rtt_ms = now.duration_since(sent_at).as_millis().min(500) as u16;
                                    tx_out.send(FromNet::Rtt(rtt_ms)).ok();
                                    ping_sent = None;
                                }
                            }
                        }
                        ServerPacket::Kick { reason } => {
                            connected = false;
                            my_id = 255;
                            tx_out.send(FromNet::Disconnected(format!("сервер: {reason}"))).ok();
                        }
                    }
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }

        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Small helper: parse "host[:port]" with default port.
trait ToSocketAddrsLossy {
    fn to_socket_addrs_lossy(self, default_port: u16) -> Option<std::net::SocketAddr>;
}

impl ToSocketAddrsLossy for &str {
    fn to_socket_addrs_lossy(self, default_port: u16) -> Option<std::net::SocketAddr> {
        let host = self;
        let port = if host.contains(':') {
            host.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()).unwrap_or(default_port)
        } else {
            default_port
        };
        let host = if host.contains(':') { &host[..host.rfind(':').unwrap()] } else { host };
        use std::net::ToSocketAddrs;
        format!("{host}:{port}").to_socket_addrs().ok().and_then(|mut i| i.next())
    }
}
