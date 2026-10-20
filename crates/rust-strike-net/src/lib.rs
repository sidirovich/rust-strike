//! rust-strike-net — UDP transport: compact codec, packet protocol and the
//! reliable-message channel used by both the server and the client.

pub mod codec;
pub mod proto;
pub mod reliable;

pub use codec::{Reader, Writer};
pub use proto::{
    buy_from_u8, decode_client_packet, decode_server_packet, encode_client_packet,
    encode_server_packet, phase_from_u8, team_from_u8, team_u8, ClientPacket, ClientRelMsg,
    NetGrenade, NetPlayer, NetSmoke, ReliableAcks, ServerPacket, ServerRelMsg, Snapshot,
    PROTOCOL_VERSION,
};
pub use reliable::{ReliableReceiver, ReliableSender};
